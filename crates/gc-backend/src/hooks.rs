//! Agents' state, straight from the agents' own hooks.
//!
//! Claude Code, Gemini CLI and pi can run a command on each step of a
//! session. Ground Control's hook (`ground-control hook <agent>`) reads
//! the step from its standard input and keeps one small JSON file per
//! session in `$XDG_STATE_HOME/ground-control/agents/` (by default
//! `~/.local/state`), written atomically. [`AgentHooks`] reads those
//! files: each live session is an agent member, in the project its
//! working directory belongs to, with its presence.
//!
//! What each agent's steps mean:
//!
//! | Agent | Working | Waiting for you | Done | Gone |
//! |---|---|---|---|---|
//! | claude | `UserPromptSubmit`, `PreToolUse`, `PostToolUse` | `Notification` | `Stop` | `SessionEnd` |
//! | gemini | `BeforeAgent`, `BeforeTool`, `AfterTool` | `Notification` | `AfterAgent` | `SessionEnd` |
//! | pi | `agent_start`, `input` | | `agent_settled` | `session_shutdown` |
//! | agy | `PreInvocation`, `PostInvocation`, `PostToolUse` | | `Stop` | |
//!
//! `SessionStart` (`session_start` for pi) only says the session is there.
//! Antigravity's CLI (`agy`) sends its fields in camelCase and has no
//! step for the end of a session; its process going away says it.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use gc_domain::action::Context;
use gc_domain::event::DomainEvent;
use gc_domain::id::{HostId, MemberId, ProjectId};
use gc_domain::member::{Agent, AgentRole, Member, MemberKind, Presence, Provider};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::connector::{Connector, Emit, NoActions, NoPages, NoSignals, Outbox};

/// How often the state files are looked at.
const POLL: Duration = Duration::from_secs(2);

/// Where the hook keeps sessions: `$XDG_STATE_HOME/ground-control/agents`,
/// or `~/.local/state/ground-control/agents`.
pub fn default_dir() -> Option<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(state.join("ground-control/agents"))
}

/// One session, as the hook keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    /// The agent's own session id.
    pub id: String,
    /// Which agent: `claude`, `gemini`, `pi`.
    pub agent: String,
    /// Where it works.
    pub cwd: PathBuf,
    /// Its transcript, when the agent says.
    pub transcript: Option<PathBuf>,
    /// What it is doing: `working`, `waiting`, `done`, or `idle`.
    pub status: String,
    /// What it waits for, when waiting, such as a permission prompt.
    pub waiting_for: Option<String>,
    /// The last tool it called.
    pub tool: Option<String>,
    /// The agent's process, to tell a live session from a dead one.
    pub pid: u32,
    /// When the status was set.
    pub at: Timestamp,
}

/// What the hook reads on its standard input; agents send more, this is
/// what's used. Claude and Gemini name the step in `hook_event_name`; pi
/// passes it as the hook's argument.
#[derive(Debug, Default, Deserialize)]
struct Input {
    #[serde(alias = "conversationId")]
    session_id: Option<String>,
    hook_event_name: Option<String>,
    cwd: Option<PathBuf>,
    #[serde(rename = "workspacePaths")]
    workspace_paths: Option<Vec<PathBuf>>,
    #[serde(alias = "transcriptPath")]
    transcript_path: Option<PathBuf>,
    tool_name: Option<String>,
    #[serde(rename = "toolCall")]
    tool_call: Option<ToolCall>,
    message: Option<String>,
}

/// The tool call in an `agy` hook's input.
#[derive(Debug, Default, Deserialize)]
struct ToolCall {
    name: Option<String>,
}

/// What a step does to a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Started,
    Working,
    Waiting,
    Done,
    Gone,
}

/// What `event` from `agent` means.
fn step(agent: &str, event: &str) -> Option<Step> {
    Some(match (agent, event) {
        (_, "SessionStart" | "session_start") => Step::Started,
        ("claude", "UserPromptSubmit" | "PreToolUse" | "PostToolUse") => Step::Working,
        ("gemini", "BeforeAgent" | "BeforeTool" | "AfterTool") => Step::Working,
        ("pi", "agent_start" | "input") => Step::Working,
        ("agy", "PreInvocation" | "PostInvocation" | "PostToolUse") => Step::Working,
        ("claude" | "gemini", "Notification") | ("claude", "PermissionRequest") => Step::Waiting,
        ("claude" | "agy", "Stop") | ("gemini", "AfterAgent") | ("pi", "agent_settled") => {
            Step::Done
        }
        (_, "SessionEnd" | "session_shutdown") => Step::Gone,
        _ => return None,
    })
}

/// What the hook does with one step: the session as it stands after it
/// (`None` when it ended), and the file it lives in. `previous` is the
/// session as it was, `pid` the agent's process, `event` the step's name
/// when the agent passes it as an argument.
///
/// ```
/// use gc_backend::hooks::record;
///
/// let input = r#"{"session_id":"s1","hook_event_name":"Notification","cwd":"/src/airshell","message":"Claude needs your permission to use Bash"}"#;
/// let (session, _) = record("claude", None, input, None, 42, "2026-10-16T12:00:00Z".parse().unwrap()).unwrap();
/// let session = session.unwrap();
/// assert_eq!(session.status, "waiting");
/// assert_eq!(session.waiting_for.as_deref(), Some("Claude needs your permission to use Bash"));
/// ```
pub fn record(
    agent: &str,
    event: Option<&str>,
    input: &str,
    previous: Option<Session>,
    pid: u32,
    now: Timestamp,
) -> Option<(Option<Session>, String)> {
    let input: Input = serde_json::from_str(input).unwrap_or_default();
    let event = event.map(str::to_string).or(input.hook_event_name)?;
    let step = step(agent, &event)?;
    let id = input
        .session_id
        .or_else(|| previous.as_ref().map(|s| s.id.clone()))
        .unwrap_or_else(|| format!("{agent}-{pid}"));
    let file = format!("{agent}-{}.json", sanitize(&id));
    if step == Step::Gone {
        return Some((None, file));
    }
    let mut session = previous.unwrap_or(Session {
        id,
        agent: agent.into(),
        cwd: PathBuf::new(),
        transcript: None,
        status: "idle".into(),
        waiting_for: None,
        tool: None,
        pid,
        at: now,
    });
    let workspace = input
        .workspace_paths
        .and_then(|paths| paths.into_iter().next());
    if let Some(cwd) = input.cwd.or(workspace) {
        session.cwd = cwd;
    }
    session.transcript = input.transcript_path.or(session.transcript);
    let tool = input.tool_call.and_then(|call| call.name);
    session.tool = input.tool_name.or(tool).or(session.tool);
    session.pid = pid;
    session.at = now;
    session.waiting_for = None;
    session.status = match step {
        Step::Started => "idle".into(),
        Step::Working => "working".into(),
        Step::Waiting => {
            session.waiting_for = input.message;
            "waiting".into()
        }
        Step::Done => "done".into(),
        Step::Gone => unreachable!("handled above"),
    };
    Some((Some(session), file))
}

/// `id` safe as part of a file name.
fn sanitize(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Runs the hook for `agent`: reads the step from `stdin`, updates the
/// session's file in `dir`. Anything that goes wrong is swallowed: a hook
/// must never get in the agent's way.
pub fn run(dir: &Path, agent: &str, event: Option<&str>, stdin: &str, pid: u32) {
    let _ = std::fs::create_dir_all(dir);
    let input: Input = serde_json::from_str(stdin).unwrap_or_default();
    let probe = input
        .session_id
        .map(|id| dir.join(format!("{agent}-{}.json", sanitize(&id))));
    let previous = probe
        .as_ref()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str(&text).ok());
    let Some((session, file)) = record(agent, event, stdin, previous, pid, Timestamp::now()) else {
        return;
    };
    let path = dir.join(file);
    match session {
        None => {
            let _ = std::fs::remove_file(&path);
        }
        Some(session) => {
            let Ok(json) = serde_json::to_string(&session) else {
                return;
            };
            // Written next to it, then moved: readers never see half.
            let partial = path.with_extension(format!("json.{}", std::process::id()));
            if std::fs::write(&partial, json).is_ok() {
                let _ = std::fs::rename(&partial, &path);
            }
        }
    }
}

/// A status as presence.
fn presence(status: &str) -> Presence {
    match status {
        "working" => Presence::Working,
        "waiting" => Presence::Waiting,
        "done" => Presence::Done,
        _ => Presence::Idle,
    }
}

/// The repository `cwd` belongs to, by its main checkout's name: a
/// worktree counts as its repository.
pub(crate) fn repository(cwd: &Path) -> Option<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let common = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    let repo = if common.file_name().is_some_and(|n| n == ".git") {
        common.parent()?.to_path_buf()
    } else {
        common
    };
    Some(repo.file_name()?.to_string_lossy().into_owned())
}

/// Whether process `pid` is alive.
fn alive(pid: u32) -> bool {
    std::process::Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "pid="])
        .output()
        .is_ok_and(|o| o.status.success())
}

/// The member id of `agent`'s session `session`: `claude-1a2b3c4d`. The
/// session's agent and its permission requests share it.
pub(crate) fn member_id(agent: &str, session: &str) -> String {
    let short: String = session
        .chars()
        .filter(|c| c.is_alphanumeric())
        .take(8)
        .collect();
    format!("{agent}-{short}")
}

/// A session's member id: `claude-1a2b3c4d`.
fn id_of(session: &Session) -> MemberId {
    MemberId::new(member_id(&session.agent, &session.id))
}

/// A session as a member, `claude-1a2b3c4d`, as far as the hooks can
/// tell: shown by its Claude Code title (`claude --name liet`, `/rename`)
/// if its transcript has one, else as `claude · airshell`, its agent and
/// folder. A machine's own agent's name makes it that agent; otherwise it
/// is a worker. Other sources know a session better (see
/// [`crate::claude::peers`]), so the hooks only infer it.
fn member(session: &Session, host: &HostId) -> Member {
    let title = (session.agent == "claude")
        .then_some(session.transcript.as_deref())
        .flatten()
        .and_then(crate::claude::transcripts::last_title);
    let name = title.unwrap_or_else(|| {
        let place = session
            .cwd
            .file_name()
            .map_or_else(|| "?".into(), |n| n.to_string_lossy().into_owned());
        format!("{} · {place}", session.agent)
    });
    Member {
        id: id_of(session),
        kind: MemberKind::Agent(Agent {
            host: host.clone(),
            role: AgentRole::named(&name, AgentRole::Worker),
            presence: presence(&session.status),
            provider: Provider::from_agent(&session.agent),
        }),
        name,
    }
}

/// Agents as their own hooks report them, on this machine.
#[derive(Debug, Clone)]
pub struct AgentHooks {
    dir: PathBuf,
    host: HostId,
    projects: Vec<ProjectId>,
}

impl AgentHooks {
    /// The sessions the hook keeps in `dir`, on `host`, joined to
    /// whichever of `projects` they work in.
    pub fn new(
        dir: impl Into<PathBuf>,
        host: HostId,
        projects: impl IntoIterator<Item = ProjectId>,
    ) -> Self {
        Self {
            dir: dir.into(),
            host,
            projects: projects.into_iter().collect(),
        }
    }
}

impl Connector for AgentHooks {
    type Action = NoActions;
    type Signal = NoSignals;
    type Page = NoPages;

    fn name(&self) -> &str {
        "agents"
    }

    async fn invoke(&mut self, action: NoActions, _context: Context, _out: &Outbox) {
        match action {}
    }

    /// Reports each live session's agent, then its presence as it changes.
    fn watch(&mut self, out: Outbox) -> impl Future<Output = ()> + Send + 'static {
        let dir = self.dir.clone();
        let host = self.host.clone();
        let projects = self.projects.clone();
        async move {
            // Each file's last change, and the agent introduced from it.
            let mut seen: HashMap<PathBuf, (SystemTime, Option<Live>)> = HashMap::new();
            loop {
                let files: Vec<PathBuf> = std::fs::read_dir(&dir)
                    .into_iter()
                    .flatten()
                    .filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|x| x == "json"))
                    .collect();
                for file in &files {
                    let Ok(modified) = file.metadata().and_then(|m| m.modified()) else {
                        continue;
                    };
                    let live = match seen.get(file) {
                        Some((when, _)) if *when == modified => continue,
                        Some((_, live)) => live.clone(),
                        None => None,
                    };
                    seen.insert(file.clone(), (modified, live.clone()));
                    let Some(session) = std::fs::read_to_string(file)
                        .ok()
                        .and_then(|text| serde_json::from_str::<Session>(&text).ok())
                    else {
                        continue;
                    };
                    if !alive(session.pid) {
                        continue;
                    }
                    let id = id_of(&session);
                    let now_live = Live {
                        member: id.clone(),
                        pid: session.pid,
                    };
                    seen.insert(file.clone(), (modified, Some(now_live)));
                    if live.is_none() {
                        let project = repository(&session.cwd)
                            .map(ProjectId::new)
                            .filter(|p| projects.contains(p));
                        // Named once, as it's introduced: a title can
                        // take reading a whole transcript.
                        let member = member(&session, &host);
                        let at = session.at;
                        out.emit(Emit::Event(DomainEvent::MemberInferred { member, at }))
                            .await;
                        if let Some(project) = project {
                            out.emit(Emit::Event(DomainEvent::Joined {
                                project,
                                member: id,
                            }))
                            .await;
                        }
                        continue;
                    }
                    out.emit(Emit::Event(DomainEvent::PresenceChanged {
                        member: id,
                        presence: presence(&session.status),
                        at: session.at,
                    }))
                    .await;
                }
                // Sessions that ended: their file is gone, or their agent's
                // process. Said once, then forgotten.
                let ended: Vec<PathBuf> = seen
                    .iter()
                    .filter(|(file, (_, live))| {
                        live.as_ref()
                            .is_some_and(|l| !files.contains(file) || !alive(l.pid))
                    })
                    .map(|(file, _)| file.clone())
                    .collect();
                for file in ended {
                    if let Some((_, Some(live))) = seen.remove(&file) {
                        out.emit(Emit::Event(DomainEvent::PresenceChanged {
                            member: live.member,
                            presence: Presence::Gone,
                            at: Timestamp::now(),
                        }))
                        .await;
                    }
                    // A file left behind is skipped from now on.
                    if let Ok(modified) = file.metadata().and_then(|m| m.modified()) {
                        seen.insert(file, (modified, None));
                    }
                }
                tokio::time::sleep(POLL).await;
            }
        }
    }
}

/// An agent introduced from a session file, while its process lives.
#[derive(Debug, Clone)]
struct Live {
    member: MemberId,
    pid: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at() -> Timestamp {
        "2026-10-16T12:00:00Z".parse().unwrap()
    }

    fn claude(event: &str, previous: Option<Session>) -> Option<Session> {
        let input = format!(
            r#"{{"session_id":"s1","hook_event_name":"{event}","cwd":"/src/airshell","transcript_path":"/t.jsonl","tool_name":"Bash"}}"#
        );
        record("claude", None, &input, previous, 7, at()).unwrap().0
    }

    #[test]
    fn a_claude_session_moves_through_its_steps() {
        let started = claude("SessionStart", None).unwrap();
        assert_eq!(started.status, "idle");
        assert_eq!(started.cwd, PathBuf::from("/src/airshell"));
        let working = claude("PreToolUse", Some(started)).unwrap();
        assert_eq!(
            (working.status.as_str(), working.tool.as_deref()),
            ("working", Some("Bash"))
        );
        let done = claude("Stop", Some(working)).unwrap();
        assert_eq!(done.status, "done");
        assert_eq!(done.transcript, Some(PathBuf::from("/t.jsonl")));
        assert!(claude("SessionEnd", Some(done)).is_none(), "gone");
    }

    #[test]
    fn pi_passes_its_step_as_an_argument_and_unknown_steps_change_nothing() {
        let (session, file) = record("pi", Some("agent_start"), "{}", None, 9, at()).unwrap();
        assert_eq!(session.unwrap().status, "working");
        assert_eq!(file, "pi-pi-9.json");
        assert!(
            record(
                "claude",
                None,
                r#"{"hook_event_name":"Frobnicate"}"#,
                None,
                1,
                at()
            )
            .is_none()
        );
    }

    #[test]
    fn agy_sends_camel_case_and_names_its_step_as_an_argument() {
        let input = r#"{"conversationId":"c1","workspacePaths":["/src/airshell"],"transcriptPath":"/t.jsonl","toolCall":{"name":"run_command"}}"#;
        let (session, file) = record("agy", Some("PostToolUse"), input, None, 3, at()).unwrap();
        let session = session.unwrap();
        assert_eq!(file, "agy-c1.json");
        assert_eq!(session.status, "working");
        assert_eq!(session.cwd, PathBuf::from("/src/airshell"));
        assert_eq!(session.tool.as_deref(), Some("run_command"));
        let (done, _) = record("agy", Some("Stop"), input, Some(session), 3, at()).unwrap();
        assert_eq!(done.unwrap().status, "done");
    }

    #[test]
    fn the_hook_writes_and_removes_the_session_file() {
        let dir = std::env::temp_dir().join(format!("gc-hooks-{}", std::process::id()));
        let start = r#"{"session_id":"abc/1","hook_event_name":"UserPromptSubmit","cwd":"/src/x"}"#;
        run(&dir, "claude", None, start, 5);
        let file = dir.join("claude-abc_1.json");
        let session: Session =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(session.status, "working");
        run(
            &dir,
            "claude",
            None,
            r#"{"session_id":"abc/1","hook_event_name":"SessionEnd"}"#,
            5,
        );
        assert!(!file.exists());
        run(&dir, "claude", None, "not json at all", 5);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_session_is_a_worker_named_for_its_agent_and_place() {
        let session = claude("UserPromptSubmit", None).unwrap();
        let m = member(&session, &HostId::new("arrakis"));
        assert_eq!(m.id, MemberId::new("claude-s1"));
        assert_eq!(m.name, "claude · airshell");
        assert_eq!(m.agent().map(|a| &a.presence), Some(&Presence::Working));
        assert_eq!(m.agent().map(|a| a.role), Some(AgentRole::Worker));
    }

    #[test]
    fn a_titled_session_goes_by_its_title_and_a_machines_agents_name_makes_it_that_agent() {
        let dir = std::env::temp_dir().join(format!("gc-hooks-title-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let transcript = dir.join("s1.jsonl");
        std::fs::write(
            &transcript,
            r#"{"type":"custom-title","customTitle":"liet","sessionId":"s1"}
{"type":"user","uuid":"a","message":{"content":"oi"}}
"#,
        )
        .unwrap();
        let mut session = claude("UserPromptSubmit", None).unwrap();
        session.transcript = Some(transcript);
        let m = member(&session, &HostId::new("arrakis"));
        assert_eq!(
            (m.id.to_string().as_str(), m.name.as_str()),
            ("claude-s1", "liet")
        );
        assert_eq!(m.agent().map(|a| a.role), Some(AgentRole::HostAgent));
        std::fs::remove_dir_all(&dir).ok();
    }
}
