//! Agents' permission requests, decided in Ground Control.
//!
//! When Claude Code is about to ask whether a tool may run, its
//! `PermissionRequest` hook runs `ground-control hook claude`, which asks
//! the app over a Unix socket and waits. The app shows the request (a
//! card in the room, and a popup); your decision goes back down the
//! socket, and the hook hands it to Claude Code. The waiting is bounded
//! and safe: with the app closed, the hook says nothing and Claude Code
//! asks in its terminal as always; with no answer in time, the hook gives
//! up the same way and the request shows as answered elsewhere. Nothing
//! is ever allowed without your decision.
//!
//! The protocol is one JSON line each way: a [`Request`] from the hook,
//! a [`Reply`] from the app.

use std::collections::HashMap;
use std::future::Future;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gc_domain::action::Context;
use gc_domain::event::DomainEvent;
use gc_domain::id::{HostId, MemberId, PermissionId, ProjectId};
use gc_domain::message::{About, Content, Decision, PermissionRequest, PermissionState};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
use tokio::sync::oneshot;

use crate::connector::{Agents, Connector, Emit, NoActions, NoPages, NoSignals, Outbox};
use crate::hooks;

/// The socket the app listens on, next to the sessions the hook keeps.
pub fn default_socket() -> Option<PathBuf> {
    Some(hooks::default_dir()?.with_file_name("permissions.sock"))
}

/// What the hook asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    /// Which agent: `claude`.
    pub agent: String,
    /// The agent's session id.
    pub session: String,
    /// Where it works.
    pub cwd: PathBuf,
    /// The tool it wants, such as `Bash`.
    pub tool: String,
    /// What for, in a line, such as `cargo test`.
    pub summary: String,
}

/// What the app answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Reply {
    /// The tool may run.
    Allow,
    /// It may, and the agent shouldn't ask again (see [`always`]).
    Always,
    /// It may not.
    Deny,
}

/// The rules an agent keeps when allowed `tool` always: those Claude Code
/// `suggested` with its request, such as `Bash(cargo test:*)` for this
/// project; with none, the whole tool, for the rest of the session only.
///
/// ```
/// use gc_backend::permissions::always;
/// use serde_json::json;
///
/// let suggested = json!([{"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "cargo test:*"}], "behavior": "allow", "destination": "localSettings"}]);
/// assert_eq!(always("Bash", &suggested), suggested);
/// assert_eq!(
///     always("Write", &json!([])),
///     json!([{"type": "addRules", "rules": [{"toolName": "Write"}], "behavior": "allow", "destination": "session"}])
/// );
/// ```
pub fn always(tool: &str, suggested: &serde_json::Value) -> serde_json::Value {
    match suggested.as_array() {
        Some(rules) if !rules.is_empty() => suggested.clone(),
        _ => serde_json::json!([{
            "type": "addRules",
            "rules": [{"toolName": tool}],
            "behavior": "allow",
            "destination": "session",
        }]),
    }
}

/// What Claude Code's `PermissionRequest` hook input carries, as a
/// [`Request`]: the tool, and what it would do in a line (a command, a
/// file, or the input itself, cut short).
///
/// ```
/// use gc_backend::permissions::request_from_hook;
///
/// let input = r#"{"session_id":"s1","cwd":"/src/airshell","hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"cargo test"}}"#;
/// let request = request_from_hook("claude", input).unwrap();
/// assert_eq!((request.tool.as_str(), request.summary.as_str()), ("Bash", "cargo test"));
/// ```
pub fn request_from_hook(agent: &str, input: &str) -> Option<Request> {
    #[derive(Deserialize)]
    struct Input {
        session_id: String,
        cwd: PathBuf,
        tool_name: String,
        tool_input: Option<serde_json::Value>,
    }
    let input: Input = serde_json::from_str(input).ok()?;
    // Questions to you and plan approvals are conversations, not
    // permissions: they stay in the agent's own terminal for now.
    if CONVERSATIONS.contains(&input.tool_name.as_str()) {
        return None;
    }
    let tool_input = input.tool_input.unwrap_or_default();
    Some(Request {
        agent: agent.into(),
        session: input.session_id,
        cwd: input.cwd,
        tool: input.tool_name,
        summary: summary(&tool_input),
    })
}

/// What a tool's input would do, in a line: its command, file, URL,
/// pattern or description, else its fields.
///
/// ```
/// use gc_backend::permissions::summary;
///
/// assert_eq!(summary(&serde_json::json!({"command": "cargo test"})), "cargo test");
/// assert_eq!(summary(&serde_json::json!({"a": 1})), "a: 1");
/// ```
pub fn summary(tool_input: &serde_json::Value) -> String {
    input(tool_input).chars().take(200).collect()
}

/// What a tool's input would do, whole: its command with all its lines,
/// its file, URL, pattern or description, else its fields.
///
/// ```
/// use gc_backend::permissions::input;
///
/// let long = "x".repeat(300);
/// assert_eq!(input(&serde_json::json!({"command": long})).len(), 300);
/// ```
pub fn input(tool_input: &serde_json::Value) -> String {
    let field = |name: &str| {
        tool_input
            .get(name)
            .and_then(|v| v.as_str())
            .map(str::to_string)
    };
    field("command")
        .or_else(|| field("file_path"))
        .or_else(|| field("url"))
        .or_else(|| field("pattern"))
        .or_else(|| field("description"))
        .unwrap_or_else(|| readable(tool_input))
}

/// Tools that ask you something rather than ask to do something; the
/// hook leaves them to the agent's terminal.
const CONVERSATIONS: &[&str] = &["AskUserQuestion", "ExitPlanMode"];

/// A tool's input in a line: `key: value` pairs, strings as they are.
fn readable(input: &serde_json::Value) -> String {
    match input {
        serde_json::Value::Object(fields) => fields
            .iter()
            .map(|(key, value)| match value {
                serde_json::Value::String(s) => format!("{key}: {s}"),
                other => format!("{key}: {other}"),
            })
            .collect::<Vec<_>>()
            .join(" · "),
        other => other.to_string(),
    }
}

/// Asks the app listening on `socket` about `request`, waiting up to
/// `wait`; `None` when the app isn't there or doesn't answer in time.
pub fn ask(socket: &Path, request: &Request, wait: Duration) -> Option<Reply> {
    let mut stream = UnixStream::connect(socket).ok()?;
    stream.set_read_timeout(Some(wait)).ok()?;
    let line = serde_json::to_string(request).ok()? + "\n";
    stream.write_all(line.as_bytes()).ok()?;
    let mut answer = String::new();
    BufReader::new(&stream).read_line(&mut answer).ok()?;
    serde_json::from_str(answer.trim()).ok()
}

/// What Claude Code reads from a `PermissionRequest` hook that decided;
/// `input` is what the hook was given, whose suggested rules an
/// [`Reply::Always`] keeps.
pub fn claude_output(reply: Reply, input: &str) -> String {
    let decision = match reply {
        Reply::Allow => serde_json::json!({ "behavior": "allow" }),
        Reply::Always => {
            let given: serde_json::Value = serde_json::from_str(input).unwrap_or_default();
            let tool = given["tool_name"].as_str().unwrap_or_default();
            serde_json::json!({
                "behavior": "allow",
                "updatedPermissions": always(tool, &given["permission_suggestions"]),
            })
        }
        Reply::Deny => {
            serde_json::json!({ "behavior": "deny", "message": "Denied in Ground Control" })
        }
    };
    serde_json::json!({
        "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": decision }
    })
    .to_string()
}

/// Requests waiting for a decision, by id: where to send it.
type Waiting = Arc<Mutex<HashMap<PermissionId, oneshot::Sender<Decision>>>>;

/// Agents' permission requests, received on a Unix socket.
#[derive(Debug, Clone)]
pub struct AgentPermissions {
    socket: PathBuf,
    host: HostId,
    projects: Vec<ProjectId>,
    waiting: Waiting,
}

impl AgentPermissions {
    /// Requests received on `socket`, from agents on `host`, posted in
    /// whichever of `projects` they work in (else as about the host).
    pub fn new(
        socket: impl Into<PathBuf>,
        host: HostId,
        projects: impl IntoIterator<Item = ProjectId>,
    ) -> Self {
        Self {
            socket: socket.into(),
            host,
            projects: projects.into_iter().collect(),
            waiting: Arc::default(),
        }
    }
}

/// Ids for requests from hooks, clear of any a script or snapshot uses.
static NEXT: AtomicU64 = AtomicU64::new(1 << 40);

impl Connector for AgentPermissions {
    type Action = NoActions;
    type Signal = NoSignals;
    type Page = NoPages;

    fn name(&self) -> &str {
        "permissions"
    }

    async fn invoke(&mut self, action: NoActions, _context: Context, _out: &Outbox) {
        match action {}
    }

    /// Listens for requests; each one is posted and waits, on a task of
    /// its own, for a decision or for the hook to give up.
    fn watch(&mut self, out: Outbox) -> impl Future<Output = ()> + Send + 'static {
        let socket = self.socket.clone();
        let host = self.host.clone();
        let projects = self.projects.clone();
        let waiting = self.waiting.clone();
        async move {
            // A socket left by an app that is gone would refuse binding.
            let _ = std::fs::remove_file(&socket);
            if let Some(dir) = socket.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let listener = match tokio::net::UnixListener::bind(&socket) {
                Ok(listener) => listener,
                Err(err) => {
                    tracing::warn!(socket = %socket.display(), %err, "permissions: can't listen");
                    return;
                }
            };
            while let Ok((stream, _)) = listener.accept().await {
                let out = out.clone();
                let host = host.clone();
                let projects = projects.clone();
                let waiting = waiting.clone();
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    let mut read = tokio::io::BufReader::new(read);
                    let mut line = String::new();
                    if read.read_line(&mut line).await.is_err() {
                        return;
                    }
                    let Ok(request) = serde_json::from_str::<Request>(line.trim()) else {
                        return;
                    };
                    let id = PermissionId::new(NEXT.fetch_add(1, Ordering::Relaxed));
                    let about = hooks::repository(&request.cwd)
                        .map(ProjectId::new)
                        .filter(|p| projects.contains(p))
                        .map_or(About::Host(host), About::Project);
                    let (tx, rx) = oneshot::channel();
                    if let Ok(mut waiting) = waiting.lock() {
                        waiting.insert(id.clone(), tx);
                    }
                    out.emit(Emit::Post {
                        about,
                        content: Content::Permission(PermissionRequest {
                            id: id.clone(),
                            from: MemberId::new(hooks::member_id(&request.agent, &request.session)),
                            tool: request.tool,
                            summary: request.summary,
                            state: PermissionState::Pending,
                        }),
                    })
                    .await;
                    let mut probe = [0u8; 1];
                    tokio::select! {
                        decision = rx => {
                            let Ok(decision) = decision else { return };
                            let reply = match decision {
                                Decision::Approve => Reply::Allow,
                                Decision::Always => Reply::Always,
                                Decision::Deny => Reply::Deny,
                            };
                            let line = serde_json::to_string(&reply).unwrap_or_default() + "\n";
                            let _ = write.write_all(line.as_bytes()).await;
                            out.emit(Emit::Event(DomainEvent::PermissionResolved {
                                permission: id,
                                decision,
                            }))
                            .await;
                        }
                        _ = read.read(&mut probe) => {
                            // The hook gave up: its agent asks elsewhere.
                            if let Ok(mut waiting) = waiting.lock() {
                                waiting.remove(&id);
                            }
                            out.emit(Emit::Event(DomainEvent::PermissionWithdrawn {
                                permission: id,
                            }))
                            .await;
                        }
                    }
                });
            }
        }
    }
}

impl Agents for AgentPermissions {
    /// Sends `decision` to the hook waiting on `permission`; a request it
    /// doesn't know (another connector's, or one given up) changes nothing.
    async fn resolve(&mut self, permission: PermissionId, decision: Decision, _out: &Outbox) {
        let waiting = self
            .waiting
            .lock()
            .ok()
            .and_then(|mut w| w.remove(&permission));
        if let Some(tx) = waiting {
            let _ = tx.send(decision);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_and_other_tools_read_in_a_line() {
        let edit = r#"{"session_id":"s","cwd":"/x","tool_name":"Edit","tool_input":{"file_path":"src/main.rs","old_string":"a"}}"#;
        assert_eq!(
            request_from_hook("claude", edit).unwrap().summary,
            "src/main.rs"
        );
        let other = r#"{"session_id":"s","cwd":"/x","tool_name":"Mystery","tool_input":{"n":1,"name":"x"}}"#;
        let question = r#"{"session_id":"s","cwd":"/x","tool_name":"AskUserQuestion","tool_input":{"questions":[]}}"#;
        assert!(
            request_from_hook("claude", question).is_none(),
            "left to the terminal"
        );
        assert_eq!(
            request_from_hook("claude", other).unwrap().summary,
            "n: 1 · name: x"
        );
        assert!(request_from_hook("claude", "nope").is_none());
    }

    #[test]
    fn claude_reads_allow_and_deny() {
        assert_eq!(
            claude_output(Reply::Allow, ""),
            r#"{"hookSpecificOutput":{"decision":{"behavior":"allow"},"hookEventName":"PermissionRequest"}}"#
        );
        assert!(claude_output(Reply::Deny, "").contains(r#""behavior":"deny""#));
    }

    #[test]
    fn always_keeps_the_rules_the_request_suggested() {
        let input = r#"{"tool_name":"Bash","permission_suggestions":[{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"cargo test:*"}],"behavior":"allow","destination":"localSettings"}]}"#;
        let output: serde_json::Value =
            serde_json::from_str(&claude_output(Reply::Always, input)).unwrap();
        let decision = &output["hookSpecificOutput"]["decision"];
        assert_eq!(decision["behavior"], "allow");
        assert_eq!(
            decision["updatedPermissions"][0]["rules"][0]["ruleContent"],
            "cargo test:*"
        );
    }

    #[test]
    fn with_no_app_listening_the_hook_gets_no_answer() {
        let socket = std::env::temp_dir().join("gc-no-such.sock");
        let request = request_from_hook(
            "claude",
            r#"{"session_id":"s","cwd":"/x","tool_name":"Bash","tool_input":{"command":"ls"}}"#,
        )
        .unwrap();
        assert_eq!(ask(&socket, &request, Duration::from_millis(50)), None);
    }
}
