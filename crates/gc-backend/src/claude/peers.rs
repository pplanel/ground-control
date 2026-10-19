//! Claude Code sessions running elsewhere on this machine, reached through
//! their own inboxes.
//!
//! Every Claude Code session, in a terminal or in the background, binds an
//! inbox socket (`/tmp/cc-socks/<pid>.sock`) where other sessions deliver
//! messages: Claude Code's cross-session messaging. `claude agents --json`
//! lists them. Ground Control writes to that inbox the same line a
//! stream-json session reads on its input, marked as from a peer; the
//! session reads it between tool calls, or starts a turn with it when
//! idle. Claude Code tells it the message came from another session, not
//! from its user, so it can't approve anything or change configuration.
//!
//! This is how the machines' own agents, which live in their terminals,
//! hear what is written to them in a room. Their presence comes from the
//! hooks ([`crate::hooks`]), under the same member id; this only gives the
//! member the session's own name, knows where its inbox is, and says when
//! the session is no longer listed.

use std::collections::HashMap;
use std::io::Write as _;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gc_domain::event::DomainEvent;
use gc_domain::id::{HostId, MemberId, ProjectId};
use gc_domain::member::{Agent, AgentRole, Member, MemberKind, Presence, Provider};
use gc_domain::message::About;
use serde::Deserialize;
use serde_json::json;

use crate::claude::Held;
use crate::connector::{Emit, Outbox};
use crate::hooks;

/// How often sessions are listed.
const LOOK: Duration = Duration::from_secs(10);

/// A Claude Code session as `claude agents --json` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Session {
    /// Its process.
    pub pid: u32,
    /// Where it works.
    pub cwd: PathBuf,
    /// `interactive` or `background`.
    pub kind: String,
    /// Its id.
    #[serde(rename = "sessionId")]
    pub session: String,
    /// The name other sessions address it by.
    pub name: Option<String>,
}

/// The live sessions in `claude agents --json`'s output.
///
/// ```
/// use gc_backend::claude::peers::sessions;
///
/// let json = r#"[{"pid":90442,"cwd":"/src/gc","kind":"interactive","startedAt":1,"sessionId":"ec6ba17c-311e","name":"ground-control-chat-lobby","status":"busy"}]"#;
/// let found = sessions(json);
/// assert_eq!(found[0].name.as_deref(), Some("ground-control-chat-lobby"));
///
/// // A session without a process (a background job not running) is
/// // skipped, not taken for a broken list.
/// let json = r#"[{"id":"6de7","cwd":"/src","kind":"background","sessionId":"6de7","name":"helper"},
///                {"pid":29226,"cwd":"/src/gc","kind":"background","sessionId":"b114","name":"liet"}]"#;
/// let found = sessions(json);
/// assert_eq!(found.len(), 1);
/// assert_eq!(found[0].name.as_deref(), Some("liet"));
/// ```
pub fn sessions(json: &str) -> Vec<Session> {
    let entries: Vec<serde_json::Value> = serde_json::from_str(json).unwrap_or_default();
    entries
        .into_iter()
        .filter_map(|entry| serde_json::from_value(entry).ok())
        .collect()
}

/// `claude agents --json`: the sessions Claude Code lists.
pub fn agents_command() -> tokio::process::Command {
    let mut command = tokio::process::Command::new("claude");
    command.args(["agents", "--json"]);
    command
}

/// Where a connector learns which Claude Code sessions are running.
#[derive(Debug, Clone)]
pub enum Listing {
    /// `claude agents --json`, with this config directory (Claude Code's
    /// default when none).
    Claude(Option<PathBuf>),
    /// These sessions, as they are at each look: for tests and demos.
    Given(Arc<Mutex<Vec<Session>>>),
}

impl Listing {
    /// The sessions running now; none when they couldn't be listed, which
    /// isn't the same as none running.
    pub async fn sessions(&self) -> Option<Vec<Session>> {
        match self {
            Self::Claude(config) => {
                let mut command = agents_command();
                if let Some(dir) = config {
                    command.env("CLAUDE_CONFIG_DIR", dir);
                }
                let out = command.output().await.ok()?;
                out.status
                    .success()
                    .then(|| sessions(&String::from_utf8_lossy(&out.stdout)))
            }
            Self::Given(sessions) => Some(sessions.lock().unwrap().clone()),
        }
    }
}

/// Where session `pid` takes messages: its inbox socket, in the shared
/// directory or the per-user one Claude Code falls back to.
pub fn inbox(pid: u32) -> Option<PathBuf> {
    let uid = nix::unistd::getuid();
    [
        PathBuf::from(format!("/tmp/cc-socks/{pid}.sock")),
        PathBuf::from(format!("/tmp/cc-socks-{uid}/{pid}.sock")),
    ]
    .into_iter()
    .find(|path| path.exists())
}

/// The line that delivers `text` to a session's inbox, as from a peer
/// called `from`.
pub fn peer_line(text: &str, from: &str) -> String {
    json!({
        "type": "user",
        "message": {"role": "user", "content": text},
        "origin": {"kind": "peer", "name": from},
    })
    .to_string()
        + "\n"
}

/// What a session hears of `text`, written by `author` in `project`'s
/// room: the inbox marks every line as from a peer, so the line says who
/// wrote it and where.
pub fn heard(author: &MemberId, project: &ProjectId, text: &str) -> String {
    format!("{author}, in the {project} room: {text}")
}

/// Writes `text` to the inbox at `socket`, as from `from`.
pub fn deliver(socket: &Path, text: &str, from: &str) -> std::io::Result<()> {
    let mut stream = UnixStream::connect(socket)?;
    stream.write_all(peer_line(text, from).as_bytes())?;
    stream.flush()
}

/// A session known here.
#[derive(Debug, Clone)]
struct Known {
    name: String,
    project: Option<ProjectId>,
    pid: u32,
}

/// The Claude Code sessions on this machine that Ground Control doesn't
/// hold.
#[derive(Debug, Clone)]
pub struct Peers {
    listing: Listing,
    host: HostId,
    projects: Vec<(ProjectId, PathBuf)>,
    /// Who messages come from, as the sessions see it.
    from: String,
    known: Arc<Mutex<HashMap<MemberId, Known>>>,
    /// Sessions Ground Control holds: listed too, but not peers.
    held: Option<Held>,
}

impl Peers {
    /// Sessions listed by `claude` with config directory `config` (its
    /// default when none), on `host`, in whichever of `projects` they work
    /// in; messages to them say they come from `from`.
    pub fn new(
        config: Option<PathBuf>,
        host: HostId,
        projects: impl IntoIterator<Item = (ProjectId, PathBuf)>,
        from: impl Into<String>,
    ) -> Self {
        Self {
            listing: Listing::Claude(config),
            host,
            projects: projects.into_iter().collect(),
            from: from.into(),
            known: Arc::default(),
            held: None,
        }
    }

    /// The project at `cwd`, or holding it.
    fn project_at(&self, cwd: &Path) -> Option<ProjectId> {
        self.projects
            .iter()
            .filter(|(_, path)| cwd.starts_with(path))
            .max_by_key(|(_, path)| path.as_os_str().len())
            .map(|(project, _)| project.clone())
    }

    /// The same, leaving out the sessions `held` holds: they hear what is
    /// written on their input, and are members as held sessions.
    pub fn without(mut self, held: Held) -> Self {
        self.held = Some(held);
        self
    }

    /// The same, learning the running sessions from `listing` instead.
    pub fn with_listing(mut self, listing: Listing) -> Self {
        self.listing = listing;
        self
    }

    /// Delivers `text`, written by `author` in `about`, to every session
    /// here it mentions (`@name`, or `@` and its member id). Whether any
    /// got it.
    pub fn post(&self, about: &About, text: &str, author: &MemberId) -> bool {
        let About::Project(project) = about else {
            return false;
        };
        let targets: Vec<Known> = self
            .known
            .lock()
            .unwrap()
            .iter()
            .filter(|(id, k)| {
                k.project.as_ref() == Some(project)
                    && (text.contains(&format!("@{}", k.name)) || text.contains(&format!("@{id}")))
            })
            .map(|(_, k)| k.clone())
            .collect();
        let heard = heard(author, project, text);
        let mut sent = false;
        for target in targets {
            match inbox(target.pid).map(|socket| deliver(&socket, &heard, &self.from)) {
                Some(Ok(())) => sent = true,
                other => {
                    tracing::warn!(name = %target.name, ?other, "couldn't reach a session's inbox")
                }
            }
        }
        sent
    }

    /// Keeps the sessions' names and inboxes as they come and go. A
    /// session listed without a name goes by its id, a guess another
    /// source's name wins over; one no longer listed (ended, or held now)
    /// leaves.
    pub fn watch(&self, out: Outbox) -> impl std::future::Future<Output = ()> + Send + 'static {
        let peers = self.clone();
        async move {
            loop {
                let Some(listed) = peers.listing.sessions().await else {
                    tokio::time::sleep(LOOK).await;
                    continue;
                };
                let mut now: HashMap<MemberId, Known> = HashMap::new();
                for session in listed {
                    // Background sessions Ground Control didn't start are
                    // someone's batch work; the terminals are the agents.
                    if session.kind != "interactive"
                        || inbox(session.pid).is_none()
                        || peers
                            .held
                            .as_ref()
                            .is_some_and(|h| h.holds(&session.session))
                    {
                        continue;
                    }
                    let id = MemberId::new(hooks::member_id("claude", &session.session));
                    let name = session.name.clone().unwrap_or_else(|| id.to_string());
                    let project = peers.project_at(&session.cwd);
                    let fresh = peers.known.lock().unwrap().get(&id).map(|k| k.name.clone())
                        != Some(name.clone());
                    if fresh {
                        let member = Member {
                            id: id.clone(),
                            name: name.clone(),
                            kind: MemberKind::Agent(Agent {
                                host: peers.host.clone(),
                                role: AgentRole::HostAgent,
                                presence: Presence::Idle,
                                provider: Some(Provider::Claude),
                            }),
                        };
                        let at = jiff::Timestamp::now();
                        let event = if session.name.is_some() {
                            DomainEvent::MemberUpserted { member, at }
                        } else {
                            DomainEvent::MemberInferred { member, at }
                        };
                        out.emit(Emit::Event(event)).await;
                        if let Some(project) = &project {
                            out.emit(Emit::Event(DomainEvent::Joined {
                                project: project.clone(),
                                member: id.clone(),
                            }))
                            .await;
                        }
                    }
                    now.insert(
                        id,
                        Known {
                            name,
                            project,
                            pid: session.pid,
                        },
                    );
                }
                let gone: Vec<MemberId> = {
                    let mut known = peers.known.lock().unwrap();
                    let gone = known.keys().filter(|id| !now.contains_key(id)).cloned();
                    let gone = gone.collect();
                    *known = now;
                    gone
                };
                for member in gone {
                    out.emit(Emit::Event(DomainEvent::PresenceChanged {
                        member,
                        presence: Presence::Gone,
                        at: jiff::Timestamp::now(),
                    }))
                    .await;
                }
                tokio::time::sleep(LOOK).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_peer_line_is_a_stream_json_prompt_marked_as_from_a_peer() {
        let line: serde_json::Value =
            serde_json::from_str(&peer_line("oi", "ground-control")).unwrap();
        assert_eq!(line["type"], "user");
        assert_eq!(line["message"]["content"], "oi");
        assert_eq!(
            line["origin"],
            json!({"kind": "peer", "name": "ground-control"})
        );
    }

    #[test]
    fn a_session_hears_who_wrote_and_where() {
        assert_eq!(
            heard(
                &MemberId::new("pedro"),
                &ProjectId::new("ground-control"),
                "@liet ta ai?"
            ),
            "pedro, in the ground-control room: @liet ta ai?"
        );
    }

    #[test]
    fn delivery_writes_one_line_to_the_inbox() {
        let dir = std::env::temp_dir().join(format!("gc-peers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("1.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        deliver(&socket, "@liet oi", "ground-control").unwrap();
        let (mut stream, _) = listener.accept().unwrap();
        let mut got = String::new();
        std::io::Read::read_to_string(&mut stream, &mut got).unwrap();
        assert!(got.ends_with('\n') && got.lines().count() == 1, "{got:?}");
        assert!(got.contains("\"content\":\"@liet oi\""));
    }
}
