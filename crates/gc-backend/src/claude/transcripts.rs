//! Claude Code sessions, read from their transcripts.
//!
//! Claude Code keeps each session as a JSON-lines transcript under its
//! config directory, in `projects/<project path, slashes as dashes>/`.
//! This connector follows the newest running session of each project
//! (one `claude agents --json` lists, and Ground Control doesn't hold)
//! and posts, in the project's room, what was said: the prompts typed,
//! and the agent's replies (tool calls, tool results and lines Claude Code
//! adds itself are left out). A session that ends leaves; an old
//! transcript never makes a member. It reads only the end of a
//! transcript, which can run to a hundred megabytes, and only when it has
//! grown. Parsing follows claude-mesh's `session.rs`.
//!
//! Nothing leaves the machine: the transcripts are read where they are.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::io::{Read as _, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use gc_domain::action::Context;
use gc_domain::event::DomainEvent;
use gc_domain::id::{HostId, MemberId, ProjectId};
use gc_domain::member::{Agent, AgentRole, Member, MemberKind, Presence, Provider};
use gc_domain::message::{About, Chat, Content};
use jiff::Timestamp;
use serde::Deserialize;

use crate::claude::Held;
use crate::claude::peers::{Listing, Session};
use crate::connector::{Connector, Emit, NoActions, NoPages, NoSignals, Outbox};
use crate::hooks;

/// How often transcripts are looked at.
const POLL: Duration = Duration::from_secs(5);
/// How much of a transcript's end is read each time it grows.
const TAIL: u64 = 1024 * 1024;
/// How far back the first read of a session may go to find [`FIRST`]
/// messages: transcripts carry large request blobs between them.
const FIRST_TAIL: u64 = 16 * 1024 * 1024;
/// The most messages posted when a session is first seen.
const FIRST: usize = 12;
/// The longest a posted message gets, in characters.
const LONGEST: usize = 400;

/// Claude Code's sessions, one per project, as a chat in each room.
#[derive(Debug, Clone)]
pub struct ClaudeSessions {
    config: PathBuf,
    projects: Vec<(ProjectId, PathBuf)>,
    me: MemberId,
    agent: Member,
    /// Sessions Ground Control holds: their transcripts are theirs to tell.
    held: Option<Held>,
    /// Which sessions are running, and their names.
    listing: Listing,
}

impl ClaudeSessions {
    /// Sessions under the Claude Code `config` directory, for `projects`
    /// (each with its path on disk), running as `claude agents` lists them
    /// with that directory. Prompts are posted as `me`, replies as
    /// `agent`, an agent on `host`; its name stands for a session's own
    /// while the session has none.
    pub fn new(
        config: impl Into<PathBuf>,
        projects: impl IntoIterator<Item = (ProjectId, PathBuf)>,
        me: MemberId,
        agent: (&str, &str, HostId),
    ) -> Self {
        let (id, name, host) = agent;
        let config = config.into();
        Self {
            listing: Listing::Claude(Some(config.clone())),
            config,
            projects: projects.into_iter().collect(),
            me,
            agent: Member {
                id: MemberId::new(id),
                name: name.into(),
                kind: MemberKind::Agent(Agent {
                    host,
                    role: AgentRole::HostAgent,
                    presence: Presence::Idle,
                    provider: Some(Provider::Claude),
                }),
            },
            held: None,
        }
    }

    /// The same, leaving out the sessions `held` holds: what they say is
    /// told by the held session itself.
    pub fn without(mut self, held: Held) -> Self {
        self.held = Some(held);
        self
    }

    /// The same, learning the running sessions from `listing` instead.
    pub fn with_listing(mut self, listing: Listing) -> Self {
        self.listing = listing;
        self
    }
}

/// The directory Claude Code keeps `project`'s transcripts in.
///
/// ```
/// use std::path::Path;
/// use gc_backend::claude::transcripts;
///
/// assert_eq!(
///     transcripts(Path::new("/c"), Path::new("/Users/p/src/ground-control")),
///     Path::new("/c/projects/-Users-p-src-ground-control"),
/// );
/// ```
pub fn transcripts(config: &Path, project: &Path) -> PathBuf {
    let slug: String = project
        .to_string_lossy()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    config.join("projects").join(slug)
}

/// The session's name in `text`, a transcript's end: the last title
/// Claude Code recorded (`claude --name liet`, `/rename`), if any.
fn title(text: &str) -> Option<String> {
    text.lines().rev().find_map(|line| {
        let value: serde_json::Value = serde_json::from_str(line).ok()?;
        (value["type"] == "custom-title")
            .then(|| value["customTitle"].as_str().map(str::to_string))
            .flatten()
            .filter(|t| !t.is_empty())
    })
}

/// The session's name in the whole transcript at `path`: its last title,
/// however far back. A long session's title can be many megabytes before
/// its end, so this reads the whole file; only lines that mention a title
/// are parsed.
pub fn last_title(path: &Path) -> Option<String> {
    use std::io::BufRead as _;
    const MARK: &[u8] = b"custom-title";
    let reader = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    reader
        .split(b'\n')
        .map_while(Result::ok)
        .filter(|line| line.windows(MARK.len()).any(|w| w == MARK))
        .filter_map(|line| title(&String::from_utf8_lossy(&line)))
        .last()
}

/// How a session is shown: the name `claude agents` lists, else its
/// `title`, else `fallback`; and whether that is the session's own name
/// rather than a stand-in.
fn name_of(listed: Option<&str>, title: Option<&str>, fallback: &str) -> (String, bool) {
    match listed.or(title) {
        Some(name) => (name.to_string(), true),
        None => (fallback.to_string(), false),
    }
}

/// The newest transcript in `dir`, if any.
fn newest(dir: &Path, skip: impl Fn(&str) -> bool) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter(|e| {
            !e.path()
                .file_stem()
                .is_some_and(|stem| skip(&stem.to_string_lossy()))
        })
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
}

/// What the connector needs from a transcript line.
#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    uuid: Option<String>,
    timestamp: Option<Timestamp>,
    #[serde(rename = "isMeta")]
    is_meta: Option<bool>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    content: Option<serde_json::Value>,
}

/// A line worth posting: who said it, what, when, and its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    /// The line's id, to post it once.
    pub uuid: String,
    /// Whether the agent said it, rather than the person.
    pub agent: bool,
    /// What was said, cut to a readable length.
    pub text: String,
    /// When.
    pub at: Timestamp,
}

/// The text of a message's content: a string, or its text parts; none
/// for tool results, tool calls only, or text Claude Code adds (`<…>`).
fn text_of(content: &serde_json::Value) -> Option<String> {
    let text = match content {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(parts) => {
            if parts.iter().any(|p| p["type"] == "tool_result") {
                return None;
            }
            let texts: Vec<&str> = parts
                .iter()
                .filter(|p| p["type"] == "text")
                .filter_map(|p| p["text"].as_str())
                .collect();
            texts.join("\n")
        }
        _ => return None,
    };
    let text = text.trim();
    if text.is_empty() || text.starts_with('<') {
        return None;
    }
    let cut: String = text.chars().take(LONGEST).collect();
    Some(if cut.len() < text.len() {
        format!("{}…", cut.trim_end())
    } else {
        cut
    })
}

/// The lines worth posting in `lines` of a transcript, in order.
pub fn said(lines: &str) -> Vec<Said> {
    lines
        .lines()
        .filter_map(|line| serde_json::from_str::<Line>(line).ok())
        .filter(|l| l.is_meta != Some(true))
        .filter_map(|l| {
            let agent = match l.kind.as_deref() {
                Some("assistant") => true,
                Some("user") => false,
                _ => return None,
            };
            let text = text_of(l.message.as_ref()?.content.as_ref()?)?;
            Some(Said {
                uuid: l.uuid?,
                agent,
                text,
                at: l.timestamp?,
            })
        })
        .collect()
}

/// The end of the file at `path`: its last `bytes` from the first whole
/// line, and its length.
fn tail(path: &Path, bytes: u64) -> std::io::Result<(String, u64)> {
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let start = len.saturating_sub(bytes);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let whole = if start > 0 {
        text.split_once('\n')
            .map_or(String::new(), |(_, rest)| rest.to_string())
    } else {
        text
    };
    Ok((whole, len))
}

impl Connector for ClaudeSessions {
    type Action = NoActions;
    type Signal = NoSignals;
    type Page = NoPages;

    fn name(&self) -> &str {
        "claude"
    }

    async fn invoke(&mut self, action: NoActions, _context: Context, _out: &Outbox) {
        match action {}
    }

    /// Introduces each project's running session, then posts what is said
    /// as its transcript grows; the session leaves when it ends. While
    /// the sessions can't be listed, nothing changes.
    fn watch(&mut self, out: Outbox) -> impl Future<Output = ()> + Send + 'static {
        let sessions = self.clone();
        async move {
            let mut follow = Follow::new(sessions.projects.len());
            loop {
                if let Some(running) = sessions.listing.sessions().await {
                    sessions.look(&running, &mut follow, &out).await;
                }
                tokio::time::sleep(POLL).await;
            }
        }
    }
}

/// What the connector keeps between looks.
#[derive(Debug, Default)]
struct Follow {
    /// Lines posted already, by id.
    posted: HashSet<String>,
    /// How long each project's followed transcript was when last read.
    sizes: Vec<u64>,
    /// The session each project follows now: a newer one (a new session,
    /// `/clear`) takes its place, and the old one leaves.
    following: Vec<Option<MemberId>>,
    /// The projects each followed session has joined, by index.
    joined: HashSet<(usize, MemberId)>,
    /// How each followed session was introduced: its name, and whether
    /// that is its own.
    named: HashMap<MemberId, (String, bool)>,
    /// Each session's last title, by session id, once looked for.
    titles: HashMap<String, Option<String>>,
}

impl Follow {
    /// Nothing followed yet, in `projects` projects.
    fn new(projects: usize) -> Self {
        Self {
            sizes: vec![0; projects],
            following: vec![None; projects],
            ..Self::default()
        }
    }

    /// Project `i` stops following `old`, which leaves unless another
    /// project follows it. Coming back, it's introduced and joined again.
    async fn leave(&mut self, i: usize, old: MemberId, out: &Outbox) {
        self.sizes[i] = 0;
        self.joined.remove(&(i, old.clone()));
        if self.following.contains(&Some(old.clone())) {
            return;
        }
        self.named.remove(&old);
        out.emit(Emit::Event(DomainEvent::PresenceChanged {
            member: old,
            presence: Presence::Gone,
            at: Timestamp::now(),
        }))
        .await;
    }

    /// Session `session`'s last title, `text` being its transcript's new
    /// end: a title there is the latest; else the one known, looked for
    /// through the whole transcript at `file` the first time.
    fn title(&mut self, session: &str, file: &Path, text: &str) -> Option<String> {
        if let Some(found) = title(text) {
            self.titles.insert(session.to_string(), Some(found));
        }
        self.titles
            .entry(session.to_string())
            .or_insert_with(|| last_title(file))
            .clone()
    }
}

/// A project's newest running session's transcript.
#[derive(Debug)]
struct Pick {
    /// The transcript.
    file: PathBuf,
    /// The session's id.
    session: String,
    /// Its member's id, as the peers and hooks give it.
    id: MemberId,
    /// The name `claude agents` lists it by, if any.
    listed: Option<String>,
}

impl ClaudeSessions {
    /// The newest transcript of a session in `running` in the project at
    /// `path`, leaving out held ones.
    fn pick(&self, path: &Path, running: &[Session]) -> Option<Pick> {
        let listed = |session: &str| running.iter().find(|s| s.session == session);
        let skip = |session: &str| {
            listed(session).is_none() || self.held.as_ref().is_some_and(|h| h.holds(session))
        };
        let file = newest(&transcripts(&self.config, path), skip)?;
        let session = file.file_stem()?.to_string_lossy().into_owned();
        Some(Pick {
            id: MemberId::new(hooks::member_id("claude", &session)),
            listed: listed(&session).and_then(|s| s.name.clone()),
            file,
            session,
        })
    }

    /// One look at every project: follows its newest running session, or
    /// lets the one it followed leave when none runs.
    async fn look(&self, running: &[Session], follow: &mut Follow, out: &Outbox) {
        for (i, (_, path)) in self.projects.iter().enumerate() {
            let pick = self.pick(path, running);
            let now = pick.as_ref().map(|p| p.id.clone());
            if follow.following[i] != now
                && let Some(old) = std::mem::replace(&mut follow.following[i], now)
            {
                follow.leave(i, old, out).await;
            }
            if let Some(pick) = pick {
                self.read(i, &pick, follow, out).await;
            }
        }
    }

    /// Reads project `i`'s session in `pick` if its transcript grew:
    /// introduces it, joins it, and posts what is new.
    async fn read(&self, i: usize, pick: &Pick, follow: &mut Follow, out: &Outbox) {
        let first = follow.sizes[i] == 0;
        let Ok((mut text, len)) = tail(&pick.file, TAIL) else {
            return;
        };
        if len == follow.sizes[i] {
            return;
        }
        // The first time, go back until there's enough to show.
        let mut reach = TAIL;
        while first && said(&text).len() < FIRST && reach < len.min(FIRST_TAIL) {
            reach *= 4;
            match tail(&pick.file, reach) {
                Ok((more, _)) => text = more,
                Err(_) => break,
            }
        }
        follow.sizes[i] = len;
        let title = follow.title(&pick.session, &pick.file, &text);
        let named = name_of(pick.listed.as_deref(), title.as_deref(), &self.agent.name);
        self.introduce(&pick.id, named, follow, out).await;
        let project = &self.projects[i].0;
        if follow.joined.insert((i, pick.id.clone())) {
            out.emit(Emit::Event(DomainEvent::Joined {
                project: project.clone(),
                member: pick.id.clone(),
            }))
            .await;
        }
        let mut new: Vec<Said> = said(&text)
            .into_iter()
            .filter(|s| !follow.posted.contains(&s.uuid))
            .collect();
        if first {
            let skip = new.len().saturating_sub(FIRST);
            new.drain(..skip);
        }
        for line in new {
            follow.posted.insert(line.uuid.clone());
            let from = if line.agent {
                pick.id.clone()
            } else {
                self.me.clone()
            };
            out.emit(Emit::PostAt {
                about: About::Project(project.clone()),
                content: Content::Chat(Chat {
                    from,
                    mentions: Vec::new(),
                    text: line.text,
                }),
                at: line.at,
            })
            .await;
        }
    }

    /// Introduces session member `id` as `named` (see [`name_of`]) unless
    /// it already is: by its own name, upserted, or by the configured
    /// agent's, inferred, which a name another source knows wins over.
    async fn introduce(
        &self,
        id: &MemberId,
        named: (String, bool),
        follow: &mut Follow,
        out: &Outbox,
    ) {
        if follow.named.get(id) == Some(&named) {
            return;
        }
        follow.named.insert(id.clone(), named.clone());
        let (name, own) = named;
        let member = Member {
            id: id.clone(),
            name,
            kind: self.agent.kind.clone(),
        };
        let at = Timestamp::now();
        let event = if own {
            DomainEvent::MemberUpserted { member, at }
        } else {
            DomainEvent::MemberInferred { member, at }
        };
        out.emit(Emit::Event(event)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_and_replies_are_kept_and_the_rest_left_out() {
        let lines = [
            r#"{"type":"user","uuid":"a","timestamp":"2026-10-16T10:00:00Z","message":{"content":"segue com a parte 3"}}"#,
            r#"{"type":"assistant","uuid":"b","timestamp":"2026-10-16T10:00:05Z","message":{"content":[{"type":"text","text":"Vou nessa."},{"type":"tool_use","name":"Bash"}]}}"#,
            r#"{"type":"assistant","uuid":"c","timestamp":"2026-10-16T10:00:06Z","message":{"content":[{"type":"tool_use","name":"Bash"}]}}"#,
            r#"{"type":"user","uuid":"d","timestamp":"2026-10-16T10:00:07Z","message":{"content":[{"type":"tool_result","content":"ok"}]}}"#,
            r#"{"type":"user","uuid":"e","timestamp":"2026-10-16T10:00:08Z","isMeta":true,"message":{"content":"caveat"}}"#,
            r#"{"type":"user","uuid":"f","timestamp":"2026-10-16T10:00:09Z","message":{"content":"<command-name>/focus</command-name>"}}"#,
            r#"{"type":"system","uuid":"g","timestamp":"2026-10-16T10:00:10Z"}"#,
            "not json",
        ]
        .join("\n");
        let got: Vec<(String, bool, String)> = said(&lines)
            .into_iter()
            .map(|s| (s.uuid, s.agent, s.text))
            .collect();
        assert_eq!(
            got,
            [
                ("a".to_string(), false, "segue com a parte 3".to_string()),
                ("b".to_string(), true, "Vou nessa.".to_string()),
            ]
        );
    }

    #[test]
    fn long_replies_are_cut() {
        let long = "x".repeat(LONGEST + 50);
        let line = format!(
            r#"{{"type":"assistant","uuid":"a","timestamp":"2026-10-16T10:00:00Z","message":{{"content":"{long}"}}}}"#
        );
        let text = &said(&line)[0].text;
        assert_eq!(text.chars().count(), LONGEST + 1);
        assert!(text.ends_with('…'));
    }

    #[test]
    fn a_held_sessions_transcript_is_not_followed() {
        let dir = std::env::temp_dir().join(format!("gc-newest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("terminal.jsonl"), "").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("held.jsonl"), "").unwrap();
        assert_eq!(newest(&dir, |_| false), Some(dir.join("held.jsonl")));
        assert_eq!(
            newest(&dir, |session| session == "held"),
            Some(dir.join("terminal.jsonl")),
            "the newest one is held: the terminal's is followed"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_title_far_before_the_end_is_still_found_and_the_last_one_wins() {
        let dir = std::env::temp_dir().join(format!("gc-title-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("s.jsonl");
        let filler = format!(r#"{{"type":"assistant","blob":"{}"}}"#, "x".repeat(1024));
        let mut text = String::new();
        text.push_str(r#"{"type":"custom-title","customTitle":"first","sessionId":"s"}"#);
        text.push('\n');
        text.push_str(r#"{"type":"custom-title","customTitle":"liet","sessionId":"s"}"#);
        text.push('\n');
        for _ in 0..(2 * TAIL as usize / filler.len()) {
            text.push_str(&filler);
            text.push('\n');
        }
        std::fs::write(&file, &text).unwrap();
        let (end, _) = tail(&file, TAIL).unwrap();
        assert_eq!(title(&end), None, "not in the end");
        assert_eq!(last_title(&file).as_deref(), Some("liet"));
        std::fs::write(&file, &filler).unwrap();
        assert_eq!(last_title(&file), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_session_goes_by_its_listed_name_then_its_title_then_the_agents() {
        assert_eq!(
            name_of(Some("liet"), Some("old"), "Claude"),
            ("liet".into(), true)
        );
        assert_eq!(name_of(None, Some("liet"), "Claude"), ("liet".into(), true));
        assert_eq!(
            name_of(None, None, "Claude"),
            ("Claude".into(), false),
            "a stand-in, not its own"
        );
    }

    #[test]
    fn only_a_running_unheld_sessions_transcript_is_picked() {
        let root = std::env::temp_dir().join(format!("gc-pick-{}", std::process::id()));
        let project = root.join("src/gc");
        let dir = transcripts(&root, &project);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("aaaaaaaa-live.jsonl"), "").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("bbbbbbbb-dead.jsonl"), "").unwrap();
        let sessions = ClaudeSessions::new(
            &root,
            [(ProjectId::new("gc"), project.clone())],
            MemberId::new("pedro"),
            ("claude", "Claude", HostId::new("arrakis")),
        );
        let running = |id: &str, name: Option<&str>| Session {
            pid: 1,
            cwd: project.clone(),
            kind: "interactive".into(),
            session: id.into(),
            name: name.map(str::to_string),
        };
        let pick = sessions
            .pick(&project, &[running("aaaaaaaa-live", Some("liet"))])
            .expect("the live one, though older");
        assert_eq!(pick.session, "aaaaaaaa-live");
        assert_eq!(pick.id, MemberId::new("claude-aaaaaaaa"));
        assert_eq!(pick.listed.as_deref(), Some("liet"));
        assert!(sessions.pick(&project, &[]).is_none(), "none running");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
