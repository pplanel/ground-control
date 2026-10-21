//! Claude Code sessions Ground Control holds.
//!
//! Instead of Claude Code's own terminal interface, these run headless
//! (`claude -p`, stream-json in and out), each kept by a holder of its own
//! (`gc-term`), and the project's room is their interface: what Claude
//! says is posted there, what you write there goes to Claude, and its
//! permission requests arrive as cards, over the protocol itself
//! (`--permission-prompt-tool stdio`), decided in the room.
//!
//! The app is never their parent: it finds them by their holders' sockets,
//! so they outlive it, and whoever attaches gets everything said so far.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use claude_codes::io::{
    ClaudeInput, ClaudeOutput, ContentBlock, ControlRequestPayload, ControlResponse,
    ControlResponsePayload, SystemSubtype, ToolResultBlock, ToolResultContent,
};
use gc_domain::event::DomainEvent;
use gc_domain::form::Answers;
use gc_domain::id::{HostId, MemberId, PermissionId, ProjectId, ToolCallId};
use gc_domain::member::{Agent, AgentRole, Member, MemberKind, Presence, Provider, Tool};
use gc_domain::message::{
    About, Chat, Content, Decision, Event, Level, PermissionRequest, PermissionState, Source,
    ToolCall, ToolOutput,
};
use gc_term::client;
use gc_term::holder::{self, Spec};
use gc_term::protocol::{FromHolder, Kind, ToHolder};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::claude::peers::peer_line;
use crate::claude::runtime::{Tracker, launched};
use crate::connector::{Change, Emit, Outbox};
use crate::council;
use crate::permissions;
use crate::processes::Roots;

/// How often holders are looked for.
const LOOK: Duration = Duration::from_secs(2);
/// Tools that ask you something rather than ask to do something.
const QUESTIONS: &[&str] = &["AskUserQuestion"];

/// The first line a held session gets: turns on the permission protocol.
pub const GREETING: &str = r#"{"type":"control_request","request_id":"ground-control-init","request":{"subtype":"initialize"}}"#;

/// Permission ids held sessions hand out, apart from the hook's.
static NEXT: AtomicU64 = AtomicU64::new(1 << 41);

/// The permission modes a session can start in, the first by default.
/// `bypassPermissions` is never one: anything that can write in a room
/// could then turn approvals off.
pub const MODES: &[&str] = gc_domain::settings::CLAUDE_MODES;

/// The models to start a session with; `default` leaves it to the config.
pub const MODELS: &[&str] = gc_domain::settings::CLAUDE_MODELS;

/// The effort levels to start a session with; `default` leaves it to the
/// config.
pub const EFFORTS: &[&str] = gc_domain::settings::CLAUDE_EFFORTS;

/// The name `answers` give a session (`/claude new`'s `name`), if it is
/// one: lowercase letters, digits, `-` and `_`, at most 32. It is also its
/// holder's name and its Matrix user (`liet` is `@liet`).
///
/// ```
/// use gc_backend::claude::held::chosen_name;
///
/// let named = |n: &str| chosen_name(&[("name".to_string(), n.to_string())].into_iter().collect());
/// assert_eq!(named("liet"), Some("liet".into()));
/// assert_eq!(named(" Liet "), Some("liet".into()));
/// assert_eq!(named("liet (2)"), None);
/// assert_eq!(named(""), None);
/// ```
pub fn chosen_name(answers: &Answers) -> Option<String> {
    let name = answers.get("name")?.trim().to_lowercase();
    let fits = (1..=32).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    fits.then_some(name)
}

/// The command a held session runs, as `answers` (from `/claude new`'s
/// form: `mode`, `model`, `effort`, `name`) choose. Only listed values
/// pass: an unknown mode starts in `manual`, an unknown model or effort is
/// left to the config, a name that isn't one (see [`chosen_name`]) is left
/// out.
pub fn command(answers: &Answers) -> Vec<String> {
    let pick = |name: &str, allowed: &[&str]| {
        answers
            .get(name)
            .map(String::as_str)
            .filter(|value| allowed.contains(value) && *value != "default")
            .map(str::to_string)
    };
    let mut command = base_command();
    command.push("--permission-mode".into());
    command.push(pick("mode", MODES).unwrap_or_else(|| MODES[0].into()));
    if let Some(model) = pick("model", MODELS) {
        command.extend(["--model".into(), model]);
    }
    if let Some(effort) = pick("effort", EFFORTS) {
        command.extend(["--effort".into(), effort]);
    }
    if let Some(name) = chosen_name(answers) {
        command.extend(["--name".into(), name]);
    }
    command
}

/// What every held session runs with.
fn base_command() -> Vec<String> {
    [
        "claude",
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--replay-user-messages",
        "--include-partial-messages",
        "--permission-prompt-tool",
        "stdio",
    ]
    .map(str::to_string)
    .to_vec()
}

/// A new session id: a random UUID (version 4), from the standard
/// library's randomly keyed hasher, as Claude Code's `--session-id` takes.
fn new_session_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let half = |n: u64| {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(n ^ u64::from(std::process::id()));
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        );
        h.finish()
    };
    let bits = (u128::from(half(1)) << 64 | u128::from(half(2))) & !(0xf000 << 64) & !(0xc << 60);
    let bits = bits | (0x4000 << 64) | (0x8 << 60);
    let hex = format!("{bits:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// The sessions named `name` in a project's transcripts directory `dir`
/// (their last `customTitle`), newest first, by id.
fn named_sessions(dir: &Path, name: &str) -> Vec<String> {
    let title = format!(r#""customTitle":{}"#, serde_json::Value::from(name));
    let mut found: Vec<(std::time::SystemTime, String)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|path| {
            let text = std::fs::read_to_string(&path).ok()?;
            let last = text.rmatch_indices(r#""customTitle":"#).next()?.0;
            text[last..].starts_with(&title).then_some(())?;
            let at = path.metadata().and_then(|m| m.modified()).ok()?;
            Some((at, path.file_stem()?.to_string_lossy().into_owned()))
        })
        .collect();
    found.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    found.into_iter().map(|(_, id)| id).collect()
}

/// The session `wanted` resumes among `earlier` (newest first): `last`,
/// or one of their ids (or the start of one). None for anything else.
///
/// ```
/// use gc_backend::claude::held::resumed;
///
/// let earlier = ["b2206064-aaaa".to_string(), "24c8d94a-bbbb".to_string()];
/// assert_eq!(resumed("last", &earlier), Some("b2206064-aaaa".into()));
/// assert_eq!(resumed("24c8d94a", &earlier), Some("24c8d94a-bbbb".into()));
/// assert_eq!(resumed("9735fabf", &earlier), None);
/// assert_eq!(resumed("last", &[]), None);
/// ```
pub fn resumed(wanted: &str, earlier: &[String]) -> Option<String> {
    if wanted == "last" {
        return earlier.first().cloned();
    }
    let mut matching = earlier
        .iter()
        .filter(|id| id.starts_with(wanted) && wanted.len() >= 8);
    let id = matching.next()?;
    matching.next().is_none().then(|| id.clone())
}

/// The session id a held session's command gives it (`--session-id`, or
/// `--resume`), if any.
///
/// ```
/// use gc_backend::claude::held::session_id;
///
/// let command = |args: &[&str]| args.iter().map(|a| a.to_string()).collect::<Vec<_>>();
/// assert_eq!(session_id(&command(&["claude", "-p", "--session-id", "9735fabf"])), Some("9735fabf".into()));
/// assert_eq!(session_id(&command(&["claude", "--resume", "b2206064"])), Some("b2206064".into()));
/// assert_eq!(session_id(&command(&["claude", "-p"])), None);
/// ```
pub fn session_id(command: &[String]) -> Option<String> {
    command
        .windows(2)
        .find(|pair| pair[0] == "--session-id" || pair[0] == "--resume")
        .map(|pair| pair[1].clone())
}

/// The held session `name` on `host` as a member, `claude:<name>`: a
/// machine's own agent when it has one of their names (`liet`), else a
/// worker.
///
/// ```
/// use gc_backend::claude::held::held_member;
/// use gc_domain::id::HostId;
/// use gc_domain::member::AgentRole;
///
/// let liet = held_member("liet", &HostId::new("arrakis"));
/// assert_eq!(liet.id.to_string(), "claude:liet");
/// assert_eq!(liet.agent().map(|a| a.role), Some(AgentRole::HostAgent));
/// let fix = held_member("tail-fix", &HostId::new("arrakis"));
/// assert_eq!(fix.agent().map(|a| a.role), Some(AgentRole::Worker));
/// ```
pub fn held_member(name: &str, host: &HostId) -> Member {
    Member {
        id: MemberId::new(format!("claude:{name}")),
        name: name.into(),
        kind: MemberKind::Agent(Agent {
            host: host.clone(),
            role: AgentRole::named(name, AgentRole::Worker),
            presence: Presence::Idle,
            provider: Some(Provider::Claude),
        }),
    }
}

/// Whether a holder holds a Claude Code session of ours: `claude`, or a
/// wrapper named after it (`claude-personal`), run in stream-json.
fn is_session(info: &gc_term::protocol::Info) -> bool {
    info.kind == Kind::Lines
        && info.command.first().is_some_and(|program| {
            program
                .rsplit('/')
                .next()
                .is_some_and(|p| p.starts_with("claude"))
        })
        && info.command.iter().any(|arg| arg == "--input-format")
}

/// The line that sends `text` to Claude as yours.
pub fn user_line(text: &str) -> String {
    json!({"type": "user", "message": {"role": "user", "content": text}}).to_string() + "\n"
}

/// The line that interrupts a session's turn, as Esc does in Claude Code's
/// terminal: Claude stops and waits for you, the session goes on.
/// `request_id` must be one Claude Code hasn't seen in this session.
pub fn interrupt_line(request_id: &str) -> String {
    serde_json::to_string(&ClaudeInput::interrupt(request_id)).unwrap_or_default() + "\n"
}

/// What `claude mode` and `claude model` were asked for: the value (one
/// of `allowed`) and the session named, if any. The value is the first
/// word of `args` when it is listed, the rest naming the session; else
/// it is `answer` (from the form) when listed, and all of `args` names the
/// session. None when neither is listed.
pub fn choose(args: &str, answer: Option<&str>, allowed: &[&str]) -> Option<(String, String)> {
    let args = args.trim();
    let (first, rest) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
    if allowed.contains(&first) {
        return Some((first.to_string(), rest.trim().to_string()));
    }
    answer
        .filter(|answer| allowed.contains(answer))
        .map(|answer| (answer.to_string(), args.to_string()))
}

/// The line that switches a running session to permission mode `mode`.
/// Only [`MODES`] pass, so `bypassPermissions` never does: anything that
/// can write in a room could then turn approvals off. `request_id` must be
/// one Claude Code hasn't seen in this session.
pub fn mode_line(request_id: &str, mode: &str) -> Option<String> {
    MODES.contains(&mode).then(|| {
        json!({
            "type": "control_request",
            "request_id": request_id,
            "request": {"subtype": "set_permission_mode", "mode": mode},
        })
        .to_string()
            + "\n"
    })
}

/// The line that switches a running session to `model`; `default` hands
/// it back to the config. Only [`MODELS`] pass. `request_id` must be one
/// Claude Code hasn't seen in this session.
pub fn model_line(request_id: &str, model: &str) -> Option<String> {
    let mut request = json!({"subtype": "set_model"});
    if model != "default" {
        request["model"] = model.into();
    }
    MODELS.contains(&model).then(|| {
        json!({"type": "control_request", "request_id": request_id, "request": request}).to_string()
            + "\n"
    })
}

/// What a request of ours was for, by its id, when Claude Code's refusal
/// of it is worth telling the room.
fn asked_for(request_id: &str) -> Option<&'static str> {
    if request_id.starts_with("ground-control-mode-") {
        Some("the mode")
    } else if request_id.starts_with("ground-control-model-") {
        Some("the model")
    } else {
        None
    }
}

/// The line that answers permission request `request_id` with
/// `decision`, letting the tool run with `input` unchanged or refusing;
/// always, with the rules `kept` (see [`permissions::always`]).
pub fn decision_line(
    request_id: &str,
    decision: Decision,
    input: &Value,
    kept: &Value,
    why: &str,
) -> String {
    let response = match decision {
        Decision::Approve => json!({"behavior": "allow", "updatedInput": input}),
        Decision::Always => {
            json!({"behavior": "allow", "updatedInput": input, "updatedPermissions": kept})
        }
        Decision::Deny => json!({"behavior": "deny", "message": why}),
    };
    json!({
        "type": "control_response",
        "response": {"subtype": "success", "request_id": request_id, "response": response},
    })
    .to_string()
        + "\n"
}

/// What one line of a session means for the room.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Report this.
    Emit(Emit),
    /// A permission request now waits on a decision.
    Waiting {
        /// The card's id.
        permission: PermissionId,
        /// The request's id in the protocol.
        request_id: String,
        /// The tool's input, given back when allowed.
        input: Value,
        /// The rules the session keeps when allowed always.
        kept: Value,
    },
    /// Write this to the session.
    Write(String),
    /// Claude Code took back permission request `request_id` (its turn was
    /// interrupted): no decision is wanted anymore.
    Cancelled {
        /// The request's id in the protocol.
        request_id: String,
    },
}

/// One session, read line by line.
#[derive(Debug, Clone)]
pub struct Reader {
    /// Who Claude is in the room.
    pub agent: MemberId,
    /// Who you are.
    pub me: MemberId,
    /// Where it posts.
    pub about: About,
    /// Tool uses that have their result: their permission requests were
    /// answered before (see [`answered`]).
    pub answered: HashSet<String>,
    /// The reply streaming in, so far.
    pub draft: String,
    /// Your prompts, and other agents' lines heard, already in the room,
    /// waiting for their echo.
    pub posted: Posted,
    /// What Claude was last said to be doing, so only changes are told.
    pub presence: Option<Presence>,
}

/// Prompts posted in the room when written, before the session reads
/// them: a busy session reads its input only when its turn ends.
pub type Posted = Arc<Mutex<VecDeque<String>>>;

/// The tool uses in a session's `history` that have a result, allowed or
/// refused, so their permission requests need no answer.
pub fn answered(history: &str) -> HashSet<String> {
    history
        .lines()
        .filter_map(|line| ClaudeOutput::parse_json_tolerant(line.trim()).ok())
        .filter_map(|output| match output {
            ClaudeOutput::User(user) => Some(user.message.content),
            _ => None,
        })
        .flatten()
        .filter_map(|block| match block {
            ContentBlock::ToolResult(result) => Some(result.tool_use_id),
            _ => None,
        })
        .collect()
}

impl Reader {
    /// What `line` means for the room; `next` hands out permission ids.
    /// Claude's presence is told only when it changes.
    pub fn line(&mut self, line: &str, next: &mut impl FnMut() -> PermissionId) -> Vec<Effect> {
        let effects = self.read(line, next);
        effects
            .into_iter()
            .filter(|effect| match effect {
                Effect::Emit(Emit::Change(Change::Presence { presence, .. })) => {
                    let changed = self.presence.as_ref() != Some(presence);
                    self.presence = Some(presence.clone());
                    changed
                }
                _ => true,
            })
            .collect()
    }

    /// What `line` means for the room, presence told again or not.
    fn read(&mut self, line: &str, next: &mut impl FnMut() -> PermissionId) -> Vec<Effect> {
        let Ok(output) = ClaudeOutput::parse_json_tolerant(line.trim()) else {
            return cancelled(line).into_iter().collect();
        };
        if let ClaudeOutput::StreamEvent(stream) = &output {
            if stream.parent_tool_use_id.is_some() {
                return Vec::new();
            }
            return self.stream(&stream.event);
        }
        // The reply in full replaces what streamed in; so does the end of
        // a turn, finished or not.
        let done = match &output {
            ClaudeOutput::Assistant(assistant) => assistant.parent_tool_use_id.is_none(),
            ClaudeOutput::Result(_) => true,
            _ => false,
        };
        let mut effects = Vec::new();
        if done && !self.draft.is_empty() {
            self.draft.clear();
            effects.push(self.typing());
        }
        effects.extend(self.translate(output, next));
        effects
    }

    /// What an event of the reply streaming in means: the text so far,
    /// and that Claude is typing.
    fn stream(&mut self, event: &Value) -> Vec<Effect> {
        match event["type"].as_str() {
            Some("message_start") => {
                self.draft.clear();
                vec![Effect::Emit(Emit::Change(Change::Presence {
                    member: self.agent.clone(),
                    presence: Presence::Typing,
                }))]
            }
            Some("content_block_delta") if event["delta"]["type"] == "text_delta" => {
                self.draft
                    .push_str(event["delta"]["text"].as_str().unwrap_or_default());
                vec![self.typing()]
            }
            _ => Vec::new(),
        }
    }

    /// Tells the room what Claude has written so far.
    fn typing(&self) -> Effect {
        Effect::Emit(Emit::Event(DomainEvent::Typing {
            about: self.about.clone(),
            member: self.agent.clone(),
            text: self.draft.trim_start().to_string(),
            at: jiff::Timestamp::now(),
        }))
    }

    /// What a whole message means for the room.
    fn translate(
        &self,
        output: ClaudeOutput,
        next: &mut impl FnMut() -> PermissionId,
    ) -> Vec<Effect> {
        let post = |content| {
            Effect::Emit(Emit::Post {
                about: self.about.clone(),
                content,
            })
        };
        let chat = |from: &MemberId, text: String| {
            post(Content::Chat(Chat {
                from: from.clone(),
                text,
                mentions: Vec::new(),
            }))
        };
        let presence = |presence| {
            Effect::Emit(Emit::Change(Change::Presence {
                member: self.agent.clone(),
                presence,
            }))
        };
        match output {
            ClaudeOutput::User(user) => {
                // A subagent's prompt and its tools' results come under
                // the tool call that started it: Claude's, not yours, and
                // its calls aren't in the room.
                if user.parent_tool_use_id.is_some() {
                    return Vec::new();
                }
                // What Claude's tools gave back ends their calls.
                let mut effects: Vec<Effect> = user
                    .message
                    .content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::ToolResult(result) => Some(finished(result)),
                        _ => None,
                    })
                    .collect();
                // Your prompts, echoed back.
                let text = texts(&user.message.content);
                if text.is_empty() || user.is_meta == Some(true) {
                    return effects;
                }
                // Written from the room, it's there already; the rest is
                // the session's history.
                let mut posted = self.posted.lock().unwrap();
                // A peer's line may come back wrapped: it's the same line.
                let echo = |p: &String| {
                    let p = p.trim();
                    p == text.trim() || (!p.is_empty() && text.contains(p))
                };
                if let Some(at) = posted.iter().position(echo) {
                    posted.remove(at);
                    effects.push(presence(Presence::Working));
                    return effects;
                }
                effects.extend([chat(&self.me, text), presence(Presence::Working)]);
                effects
            }
            ClaudeOutput::Assistant(assistant) => {
                // Subagents' turns would drown the room; the tracker
                // (`super::runtime`) counts them instead.
                if assistant.parent_tool_use_id.is_some() {
                    return Vec::new();
                }
                let mut effects = Vec::new();
                for block in &assistant.message.content {
                    match block {
                        // Nothing to add, in a room where agents talk.
                        ContentBlock::Text(text) if council::passes(&text.text) => {}
                        ContentBlock::Text(text) if !text.text.trim().is_empty() => {
                            effects.push(chat(&self.agent, text.text.trim().to_string()));
                        }
                        ContentBlock::ToolUse(tool) => {
                            let input = permissions::input(&tool.input);
                            let running = Tool::new(tool.name.clone(), &input);
                            effects.push(post(Content::Tool(ToolCall {
                                id: ToolCallId::new(tool.id.clone()),
                                from: self.agent.clone(),
                                tool: tool.name.clone(),
                                input,
                                output: None,
                            })));
                            effects.push(presence(Presence::Running(running)));
                        }
                        _ => {}
                    }
                }
                effects
            }
            ClaudeOutput::Result(result) => {
                let mut effects = vec![presence(Presence::Idle)];
                if result.is_error {
                    effects.push(post(Content::Event(Event {
                        source: Source::Process,
                        text: result.result.unwrap_or_else(|| "the turn failed".into()),
                        level: Level::Alert,
                    })));
                }
                effects
            }
            // A request already answered earlier in the session's history:
            // its outcome is in the log, and asking again would be wrong.
            ClaudeOutput::ControlRequest(request)
                if matches!(&request.request, ControlRequestPayload::CanUseTool(ask)
                    if ask.tool_use_id.as_ref().is_some_and(|id| self.answered.contains(id))) =>
            {
                Vec::new()
            }
            ClaudeOutput::ControlRequest(request) => match request.request {
                ControlRequestPayload::CanUseTool(ask)
                    if QUESTIONS.contains(&ask.tool_name.as_str()) =>
                {
                    // Questions are answered in the chat, for now: show them,
                    // and tell Claude so.
                    let questions = ask.input["questions"]
                        .as_array()
                        .map(|qs| {
                            qs.iter()
                                .filter_map(|q| q["question"].as_str())
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .unwrap_or_default();
                    vec![
                        chat(&self.agent, questions),
                        presence(Presence::Waiting),
                        Effect::Write(decision_line(
                            &request.request_id,
                            Decision::Deny,
                            &ask.input,
                            &Value::Null,
                            "The user will answer in the chat; wait for their next message.",
                        )),
                    ]
                }
                ControlRequestPayload::CanUseTool(ask) => {
                    let permission = next();
                    let suggested =
                        serde_json::to_value(&ask.permission_suggestions).unwrap_or_default();
                    vec![
                        post(Content::Permission(PermissionRequest {
                            id: permission.clone(),
                            from: self.agent.clone(),
                            tool: ask.tool_name.clone(),
                            summary: permissions::summary(&ask.input),
                            state: PermissionState::Pending,
                        })),
                        presence(Presence::Waiting),
                        Effect::Waiting {
                            permission,
                            request_id: request.request_id,
                            kept: permissions::always(&ask.tool_name, &suggested),
                            input: ask.input,
                        },
                    ]
                }
                _ => Vec::new(),
            },
            // A mode or model change Claude Code refused; the rest of its
            // answers need nothing from the room.
            ClaudeOutput::ControlResponse(ControlResponse {
                response: ControlResponsePayload::Error { request_id, error },
            }) => match asked_for(&request_id) {
                Some(what) => vec![post(Content::Event(Event {
                    source: Source::Process,
                    text: format!("couldn't change {what}: {error}"),
                    level: Level::Alert,
                }))],
                None => Vec::new(),
            },
            ClaudeOutput::System(system) if matches!(system.subtype, SystemSubtype::Init) => {
                vec![presence(Presence::Idle)]
            }
            ClaudeOutput::System(system) if matches!(system.subtype, SystemSubtype::ApiRetry) => {
                let data = &system.data;
                let delay = data["retry_delay_ms"].as_u64().unwrap_or_default() / 1000;
                vec![post(Content::Event(Event {
                    source: Source::Process,
                    text: format!(
                        "API retry {}/{} in {delay}s ({})",
                        data["attempt"],
                        data["max_retries"],
                        data["error"].as_str().unwrap_or("unknown"),
                    ),
                    level: Level::Alert,
                }))]
            }
            _ => Vec::new(),
        }
    }
}

/// The request a `control_cancel_request` line takes back, a message
/// `claude_codes` doesn't know.
fn cancelled(line: &str) -> Option<Effect> {
    let value: Value = serde_json::from_str(line.trim()).ok()?;
    if value["type"] != "control_cancel_request" {
        return None;
    }
    Some(Effect::Cancelled {
        request_id: value["request_id"].as_str()?.to_string(),
    })
}

/// The end of the tool call `result` answers, with what it gave back:
/// its text, and a note in place of anything else, such as an image.
fn finished(result: &ToolResultBlock) -> Effect {
    let text = match &result.content {
        Some(ToolResultContent::Text(text)) => text.clone(),
        Some(ToolResultContent::Structured(parts)) => parts
            .iter()
            .map(|part| match part["text"].as_str() {
                Some(text) => text.to_string(),
                None => format!("[{}]", part["type"].as_str().unwrap_or("content")),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        None => String::new(),
    };
    Effect::Emit(Emit::Event(DomainEvent::ToolFinished {
        call: ToolCallId::new(result.tool_use_id.clone()),
        output: ToolOutput::new(&text, result.is_error == Some(true)),
    }))
}

/// The text parts of a message, joined; none for tool results or text
/// Claude Code adds itself (`<…>`, or its note that a turn was
/// interrupted).
fn texts(blocks: &[ContentBlock]) -> String {
    let text = blocks
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text(text) => Some(text.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    let text = text.trim();
    if text.starts_with('<') || text.starts_with("[Request interrupted") {
        String::new()
    } else {
        text.to_string()
    }
}

/// A session being followed.
struct Session {
    project: Option<ProjectId>,
    /// Claude Code's id for it, from its command.
    id: Option<String>,
    /// Lines for it.
    input: mpsc::UnboundedSender<String>,
    /// What you wrote to it that it hasn't echoed yet.
    posted: Posted,
}

/// A permission request waiting on a decision.
struct Waiting {
    holder: String,
    request_id: String,
    input: Value,
    /// The rules kept when allowed always.
    kept: Value,
}

#[derive(Default)]
struct Shared {
    sessions: HashMap<String, Session>,
    waiting: HashMap<PermissionId, Waiting>,
    /// The session spoken to last in each project, which gets what is
    /// written there without a mention.
    last: HashMap<ProjectId, String>,
}

/// The held Claude Code sessions on this machine.
#[derive(Clone)]
pub struct Held {
    dir: PathBuf,
    host: HostId,
    projects: Vec<(ProjectId, PathBuf)>,
    me: MemberId,
    /// Claude Code's config directory sessions run with, if not the default.
    config: Option<PathBuf>,
    /// The program sessions run: `claude`, or a wrapper that sets up the
    /// agent (`claude-personal`, with its identity).
    program: String,
    /// Where the sessions' processes are put, to be watched.
    roots: Option<Roots>,
    shared: Arc<Mutex<Shared>>,
}

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Held")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

impl Held {
    /// Sessions held in `dir` (the holders' sockets), on `host`, posted in
    /// whichever of `projects` (each with its path) they run in; your
    /// prompts are posted as `me`.
    pub fn new(
        dir: impl Into<PathBuf>,
        host: HostId,
        projects: impl IntoIterator<Item = (ProjectId, PathBuf)>,
        me: MemberId,
    ) -> Self {
        Self {
            dir: dir.into(),
            host,
            projects: projects.into_iter().collect(),
            me,
            config: None,
            program: "claude".into(),
            roots: None,
            shared: Arc::default(),
        }
    }

    /// The same sessions, run through `program` instead of `claude`.
    pub fn with_program(mut self, program: impl Into<String>) -> Self {
        self.program = program.into();
        self
    }

    /// The same sessions, run with Claude Code's config directory `dir`
    /// (`CLAUDE_CONFIG_DIR`), so they use that account and settings.
    pub fn with_config(mut self, dir: Option<PathBuf>) -> Self {
        self.config = dir;
        self
    }

    /// The same sessions, their processes put in `roots` while they run,
    /// so the processes under them are watched.
    pub fn with_roots(mut self, roots: Roots) -> Self {
        self.roots = Some(roots);
        self
    }

    /// The project at `cwd`, or holding it.
    fn project_at(&self, cwd: &Path) -> Option<ProjectId> {
        self.projects
            .iter()
            .filter(|(_, path)| cwd.starts_with(path))
            .max_by_key(|(_, path)| path.as_os_str().len())
            .map(|(project, _)| project.clone())
    }

    /// Starts a session in `project`, through `binary` (Ground Control's
    /// own), as `answers` choose (see [`command`]); its name.
    pub fn start(
        &self,
        binary: &Path,
        project: &ProjectId,
        answers: &Answers,
    ) -> Result<String, holder::Error> {
        let cwd = self
            .projects
            .iter()
            .find(|(p, _)| p == project)
            .map(|(_, path)| path.clone())
            .ok_or_else(|| holder::Error::Pty(format!("no path for {project}")))?;
        let taken: Vec<String> = self
            .shared
            .lock()
            .unwrap()
            .sessions
            .keys()
            .cloned()
            .collect();
        let free =
            |name: &String| !taken.contains(name) && !client::socket(&self.dir, name).exists();
        // A name chosen is the agent's, and there's one of each: never a
        // second, held here or in a terminal.
        let name = match chosen_name(answers) {
            Some(name) if !free(&name) => {
                return Err(holder::Error::Pty(format!("{name} is already held here")));
            }
            Some(name) => {
                if let Some(pid) = self.in_a_terminal(&name) {
                    return Err(holder::Error::Pty(format!(
                        "{name} is already running here, in a terminal (pid {pid})"
                    )));
                }
                name
            }
            None => (1..)
                .map(|n| format!("claude-{project}-{n}"))
                .find(free)
                .unwrap_or_default(),
        };
        let mut command = command(answers);
        command[0].clone_from(&self.program);
        // Its id: chosen here, so Ground Control knows the session's
        // transcript and listing as its own from the start; or, resumed,
        // the one asked for, if it is one of this name's here.
        let wanted = answers.get("resume").map(|r| r.trim()).unwrap_or_default();
        if wanted.is_empty() {
            command.extend(["--session-id".into(), new_session_id()]);
        } else {
            let config = self.config.clone().or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".claude"))
            });
            let earlier = config
                .map(|config| {
                    named_sessions(
                        &crate::claude::transcripts::transcripts(&config, &cwd),
                        &name,
                    )
                })
                .unwrap_or_default();
            let id = resumed(wanted, &earlier).ok_or_else(|| {
                holder::Error::Pty(format!(
                    "no earlier session of {name} here is {wanted:?} (earlier: {})",
                    earlier
                        .iter()
                        .take(5)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            })?;
            command.extend(["--resume".into(), id]);
        }
        let spec = Spec {
            name: name.clone(),
            command,
            cwd,
            cols: 80,
            rows: 24,
            kind: Kind::Lines,
            first: Some(GREETING.into()),
            // Which account: never left to whoever started the app (on a
            // machine where plain `claude` is another account).
            env: self
                .config
                .iter()
                .map(|dir| ("CLAUDE_CONFIG_DIR".to_string(), dir.display().to_string()))
                .collect(),
        };
        holder::launch(binary, &spec)?;
        Ok(name)
    }

    /// Sends `text`, written in `about`, to the session it is for: the one
    /// mentioned by name, else the one spoken to last there, else the only
    /// one there. Whether a session got it.
    pub fn post(&self, about: &About, text: &str) -> bool {
        let About::Project(project) = about else {
            return false;
        };
        let mut shared = self.shared.lock().unwrap();
        let here: Vec<&String> = shared
            .sessions
            .iter()
            .filter(|(_, s)| s.project.as_ref() == Some(project))
            .map(|(name, _)| name)
            .collect();
        // By name, or by member id, which is what completion inserts.
        let mentioned = here.iter().find(|name| {
            text.contains(&format!("@claude:{name}")) || text.contains(&format!("@{name}"))
        });
        // A message that mentions someone else is theirs, not the room's
        // default session's.
        let names_someone = text
            .split_whitespace()
            .any(|word| word.starts_with('@') && word.len() > 1);
        if mentioned.is_none() && names_someone {
            return false;
        }
        let to = mentioned
            .map(|name| (*name).clone())
            .or_else(|| {
                shared
                    .last
                    .get(project)
                    .filter(|name| here.contains(name))
                    .cloned()
            })
            .or_else(|| (here.len() == 1).then(|| here[0].clone()));
        let Some(to) = to else { return false };
        // Marked posted before it's sent, so its echo can't come first.
        let sent = shared.sessions.get(&to).is_some_and(|s| {
            s.posted.lock().unwrap().push_back(text.to_string());
            let sent = s.input.send(user_line(text)).is_ok();
            if !sent {
                s.posted.lock().unwrap().pop_back();
            }
            sent
        });
        if sent {
            shared.last.insert(project.clone(), to);
        }
        sent
    }

    /// Sends `text`, what another agent (`from`) said in `project`'s room,
    /// to every session held there, as from a peer, never as yours: it
    /// can't approve anything or change a session's settings. It is in the
    /// room already, so its echo isn't posted again. How many got it.
    pub fn hear(&self, project: &ProjectId, text: &str, from: &str) -> usize {
        let shared = self.shared.lock().unwrap();
        shared
            .sessions
            .values()
            .filter(|s| s.project.as_ref() == Some(project))
            .filter(|s| {
                s.posted.lock().unwrap().push_back(text.to_string());
                let sent = s.input.send(peer_line(text, from)).is_ok();
                if !sent {
                    s.posted.lock().unwrap().pop_back();
                }
                sent
            })
            .count()
    }

    /// Sends `text` to the held session `name`, as yours, wherever it
    /// works: how a direct message reaches it. Whether it got it.
    pub fn tell(&self, name: &str, text: &str) -> bool {
        let shared = self.shared.lock().unwrap();
        shared
            .sessions
            .get(name)
            .is_some_and(|s| s.input.send(user_line(text)).is_ok())
    }

    /// The process of the terminal session named `name`, if Claude Code
    /// lists one (`claude agents --json`, with this config directory).
    fn in_a_terminal(&self, name: &str) -> Option<u32> {
        let mut command = std::process::Command::new("claude");
        command.args(["agents", "--json"]);
        if let Some(dir) = &self.config {
            command.env("CLAUDE_CONFIG_DIR", dir);
        }
        let out = command.output().ok()?;
        crate::claude::peers::sessions(&String::from_utf8_lossy(&out.stdout))
            .into_iter()
            .find(|s| s.name.as_deref() == Some(name))
            .map(|s| s.pid)
    }

    /// The session `name` names in `project`, else the one spoken to last
    /// there, else the only one there.
    fn pick(&self, project: &ProjectId, name: &str) -> Option<String> {
        let shared = self.shared.lock().unwrap();
        let here: Vec<&String> = shared
            .sessions
            .iter()
            .filter(|(_, s)| s.project.as_ref() == Some(project))
            .map(|(n, _)| n)
            .collect();
        let name = name
            .trim()
            .trim_start_matches('@')
            .trim_start_matches("claude:");
        if !name.is_empty() {
            return here.into_iter().find(|n| n.as_str() == name).cloned();
        }
        shared
            .last
            .get(project)
            .filter(|n| here.contains(n))
            .cloned()
            .or_else(|| (here.len() == 1).then(|| here[0].clone()))
    }

    /// Ends the session of `member` (`claude:<name>`), if it is one of
    /// these: its holder closes its input, so Claude finishes and records
    /// the turn. Its name, if there was one to end.
    pub async fn end(&self, member: &MemberId) -> Option<String> {
        let name = member.to_string().strip_prefix("claude:")?.to_string();
        if !self.shared.lock().unwrap().sessions.contains_key(&name) {
            return None;
        }
        let (_, mut link) = client::connect(&self.dir, &name).await.ok()?;
        link.send(&ToHolder::Kill).await.ok()?;
        Some(name)
    }

    /// Interrupts the turn of a session in `project` (see `Held::pick`
    /// for which), as Esc does: Claude stops, the session goes on. Its
    /// name, if there was one to interrupt.
    pub fn stop(&self, project: &ProjectId, name: &str) -> Option<String> {
        let name = self.pick(project, name)?;
        // Unique per request; Claude Code acks with it, unread here.
        let request_id = format!(
            "ground-control-interrupt-{}",
            jiff::Timestamp::now().as_millisecond()
        );
        let shared = self.shared.lock().unwrap();
        let session = shared.sessions.get(&name)?;
        session.input.send(interrupt_line(&request_id)).ok()?;
        Some(name)
    }

    /// Switches a session in `project` (see `Held::pick` for which) to
    /// permission mode `mode`, one of [`MODES`]. Its name, if there was
    /// one and the mode is listed; a refusal comes later, in the room.
    pub fn set_mode(&self, project: &ProjectId, name: &str, mode: &str) -> Option<String> {
        self.control(project, name, "mode", |id| mode_line(id, mode))
    }

    /// Switches a session in `project` (see `Held::pick` for which) to
    /// `model`, one of [`MODELS`]. Its name, if there was one and the
    /// model is listed; a refusal comes later, in the room.
    pub fn set_model(&self, project: &ProjectId, name: &str, model: &str) -> Option<String> {
        self.control(project, name, "model", |id| model_line(id, model))
    }

    /// Sends a session the control request `line` makes from a fresh
    /// request id, marked `what` it is for (see [`asked_for`]).
    fn control(
        &self,
        project: &ProjectId,
        name: &str,
        what: &str,
        line: impl FnOnce(&str) -> Option<String>,
    ) -> Option<String> {
        let name = self.pick(project, name)?;
        let request_id = format!(
            "ground-control-{what}-{}",
            jiff::Timestamp::now().as_nanosecond()
        );
        let line = line(&request_id)?;
        let shared = self.shared.lock().unwrap();
        shared.sessions.get(&name)?.input.send(line).ok()?;
        Some(name)
    }

    /// Who your prompts are posted as.
    pub fn me(&self) -> &MemberId {
        &self.me
    }

    /// Whether the Claude Code session `id` is one of these: its terminal
    /// listing and its transcript are then this session's, not another's.
    pub fn holds(&self, id: &str) -> bool {
        self.shared
            .lock()
            .unwrap()
            .sessions
            .values()
            .any(|s| s.id.as_deref() == Some(id))
    }

    /// Whether `project` has a session here.
    pub fn has_session(&self, project: &ProjectId) -> bool {
        let shared = self.shared.lock().unwrap();
        shared
            .sessions
            .values()
            .any(|s| s.project.as_ref() == Some(project))
    }

    /// Passes `decision` on `permission` to the session that asked, if it
    /// is one of these. Whether it was.
    pub async fn resolve(
        &self,
        permission: &PermissionId,
        decision: Decision,
        out: &Outbox,
    ) -> bool {
        let sent = {
            let mut shared = self.shared.lock().unwrap();
            let Some(waiting) = shared.waiting.remove(permission) else {
                return false;
            };
            let line = decision_line(
                &waiting.request_id,
                decision,
                &waiting.input,
                &waiting.kept,
                "Denied in Ground Control.",
            );
            shared
                .sessions
                .get(&waiting.holder)
                .is_some_and(|s| s.input.send(line).is_ok())
        };
        if sent {
            out.emit(Emit::Event(DomainEvent::PermissionResolved {
                permission: permission.clone(),
                decision,
            }))
            .await;
        }
        true
    }

    /// Finds sessions as their holders appear and follows each.
    pub fn watch(&self, out: Outbox) -> impl std::future::Future<Output = ()> + Send + 'static {
        let held = self.clone();
        async move {
            loop {
                for info in client::list(&held.dir).await {
                    if !is_session(&info)
                        || held
                            .shared
                            .lock()
                            .unwrap()
                            .sessions
                            .contains_key(&info.name)
                    {
                        continue;
                    }
                    held.follow(info, out.clone()).await;
                }
                tokio::time::sleep(LOOK).await;
            }
        }
    }

    /// Introduces the session's agent and follows its holder until it ends.
    async fn follow(&self, info: gc_term::protocol::Info, out: Outbox) {
        let Ok((_, mut link)) = client::connect(&self.dir, &info.name).await else {
            return;
        };
        let project = self.project_at(&info.cwd);
        let member = MemberId::new(format!("claude:{}", info.name));
        let (input, mut lines) = mpsc::unbounded_channel::<String>();
        let posted = Posted::default();
        self.shared.lock().unwrap().sessions.insert(
            info.name.clone(),
            Session {
                project: project.clone(),
                id: session_id(&info.command),
                input,
                posted: posted.clone(),
            },
        );
        out.emit(Emit::Event(DomainEvent::MemberUpserted {
            member: held_member(&info.name, &self.host),
            at: jiff::Timestamp::now(),
        }))
        .await;
        if let Some(project) = &project {
            out.emit(Emit::Event(DomainEvent::Joined {
                project: project.clone(),
                member: member.clone(),
            }))
            .await;
        }
        // What the session runs, its subagents and background work: from
        // the same lines, kept apart from the room.
        let mut tracker = Tracker::new(launched(
            member.clone(),
            &info.command,
            Some(info.cwd.clone()),
            info.pid,
            info.holder,
            Some(info.started),
        ));
        for event in tracker.first(jiff::Timestamp::now()) {
            out.emit(Emit::Event(event)).await;
        }
        if let (Some(roots), Some(pid)) = (&self.roots, info.pid) {
            roots.watch(member.clone(), pid);
        }
        let mut reader = Reader {
            agent: member.clone(),
            me: self.me.clone(),
            about: project.map_or_else(|| About::Host(self.host.clone()), About::Project),
            answered: HashSet::new(),
            draft: String::new(),
            posted,
            // As it was introduced.
            presence: Some(Presence::Idle),
        };
        let held = self.clone();
        let name = info.name.clone();
        tokio::spawn(async move {
            if link
                .send(&ToHolder::Attach { cols: 80, rows: 24 })
                .await
                .is_err()
            {
                return;
            }
            let mut partial = String::new();
            loop {
                tokio::select! {
                    message = link.recv() => match message {
                        Ok(Some(FromHolder::Screen(bytes) | FromHolder::Output(bytes))) => {
                            partial.push_str(&String::from_utf8_lossy(&bytes));
                            if reader.answered.is_empty() {
                                reader.answered = answered(&partial);
                            }
                            while let Some(end) = partial.find('\n') {
                                let line: String = partial.drain(..=end).collect();
                                held.apply(&name, reader.line(&line, &mut || {
                                    PermissionId::new(NEXT.fetch_add(1, Ordering::Relaxed))
                                }), &out).await;
                                for event in tracker.line(&line, jiff::Timestamp::now()) {
                                    out.emit(Emit::Event(event)).await;
                                }
                            }
                        }
                        Ok(Some(FromHolder::Hello(_))) => {}
                        _ => break,
                    },
                    Some(line) = lines.recv() => {
                        if link.send(&ToHolder::Input(line.into_bytes())).await.is_err() {
                            break;
                        }
                    }
                }
            }
            for event in tracker.ended(jiff::Timestamp::now()) {
                out.emit(Emit::Event(event)).await;
            }
            held.gone(&name, &member, &out).await;
        });
    }

    /// Carries out what a line meant.
    async fn apply(&self, holder: &str, effects: Vec<Effect>, out: &Outbox) {
        for effect in effects {
            match effect {
                Effect::Emit(emit) => out.emit(emit).await,
                Effect::Waiting {
                    permission,
                    request_id,
                    input,
                    kept,
                } => {
                    self.shared.lock().unwrap().waiting.insert(
                        permission,
                        Waiting {
                            holder: holder.to_string(),
                            request_id,
                            input,
                            kept,
                        },
                    );
                }
                Effect::Write(line) => {
                    let shared = self.shared.lock().unwrap();
                    if let Some(session) = shared.sessions.get(holder) {
                        let _ = session.input.send(line);
                    }
                }
                Effect::Cancelled { request_id } => {
                    let withdrawn = {
                        let mut shared = self.shared.lock().unwrap();
                        let id = shared
                            .waiting
                            .iter()
                            .find(|(_, w)| w.holder == holder && w.request_id == request_id)
                            .map(|(id, _)| id.clone());
                        if let Some(id) = &id {
                            shared.waiting.remove(id);
                        }
                        id
                    };
                    if let Some(permission) = withdrawn {
                        out.emit(Emit::Event(DomainEvent::PermissionWithdrawn { permission }))
                            .await;
                    }
                }
            }
        }
    }

    /// The session ended: its agent leaves and its requests are withdrawn.
    async fn gone(&self, holder: &str, member: &MemberId, out: &Outbox) {
        if let Some(roots) = &self.roots {
            roots.forget(member);
        }
        let withdrawn: Vec<PermissionId> = {
            let mut shared = self.shared.lock().unwrap();
            shared.sessions.remove(holder);
            let ids: Vec<PermissionId> = shared
                .waiting
                .iter()
                .filter(|(_, w)| w.holder == holder)
                .map(|(id, _)| id.clone())
                .collect();
            for id in &ids {
                shared.waiting.remove(id);
            }
            ids
        };
        for permission in withdrawn {
            out.emit(Emit::Event(DomainEvent::PermissionWithdrawn { permission }))
                .await;
        }
        out.emit(Emit::Change(Change::Presence {
            member: member.clone(),
            presence: Presence::Gone,
        }))
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn reader() -> Reader {
        Reader {
            agent: MemberId::new("claude:c1"),
            me: MemberId::new("pedro"),
            about: About::Project(ProjectId::new("ground-control")),
            answered: HashSet::new(),
            draft: String::new(),
            posted: Posted::default(),
            presence: None,
        }
    }

    fn effects(line: &str) -> Vec<Effect> {
        reader().line(line, &mut || PermissionId::new(7u64))
    }

    fn said(effects: &[Effect]) -> Vec<(String, String)> {
        effects
            .iter()
            .filter_map(|e| match e {
                Effect::Emit(Emit::Post {
                    content: Content::Chat(chat),
                    ..
                }) => Some((chat.from.to_string(), chat.text.clone())),
                Effect::Emit(Emit::Post {
                    content: Content::Event(event),
                    ..
                }) => Some(("event".into(), event.text.clone())),
                Effect::Emit(Emit::Post {
                    content: Content::Tool(call),
                    ..
                }) => Some((
                    format!("tool {}", call.id),
                    format!("{} · {}", call.tool, call.input),
                )),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn prompts_replies_and_tool_calls_are_posted() {
        let prompt = r#"{"type":"user","message":{"role":"user","content":"roda os testes"},"session_id":"37e6a786-43a7-487e-a7e4-eabed91ecf56"}"#;
        assert_eq!(
            said(&effects(prompt)),
            [("pedro".into(), "roda os testes".into())]
        );
        let reply = r#"{"type":"assistant","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"text","text":"Vou rodar."},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cargo test"}}]},"session_id":"s"}"#;
        assert_eq!(
            said(&effects(reply)),
            [
                ("claude:c1".into(), "Vou rodar.".into()),
                ("tool t1".into(), "Bash · cargo test".into())
            ]
        );
        let result = r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]},"session_id":"37e6a786-43a7-487e-a7e4-eabed91ecf56"}"#;
        let ended = effects(result);
        assert!(said(&ended).is_empty(), "a result is no message");
        assert!(
            matches!(&ended[..], [Effect::Emit(Emit::Event(DomainEvent::ToolFinished { call, output }))]
            if call.to_string() == "t1" && output.text == "ok" && !output.error)
        );
    }

    #[test]
    fn a_tool_call_keeps_its_whole_input_and_a_failure_says_so() {
        let command = format!("cargo test \\\n  {}", "--workspace ".repeat(30));
        let call = json!({"type":"assistant","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command": command}}]},"session_id":"s"});
        let posted = effects(&call.to_string());
        assert!(posted.iter().any(|e| matches!(e,
            Effect::Emit(Emit::Post { content: Content::Tool(call), .. }) if call.input == command)));
        let result = json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t2","is_error":true,"content":[{"type":"text","text":"error[E0425]"},{"type":"image"}]}]},"session_id":"37e6a786-43a7-487e-a7e4-eabed91ecf56"});
        let ended = effects(&result.to_string());
        assert!(
            matches!(&ended[..], [Effect::Emit(Emit::Event(DomainEvent::ToolFinished { output, .. }))]
            if output.text == "error[E0425]\n[image]" && output.error)
        );
    }

    #[test]
    fn a_permission_request_becomes_a_card_waiting_on_you() {
        let line = r#"{"type":"control_request","request_id":"a52be34e","request":{"subtype":"can_use_tool","tool_name":"Write","display_name":"Write","input":{"file_path":"/tmp/probe.txt","content":"hi\n"},"description":"probe.txt","permission_suggestions":[],"tool_use_id":"toolu_01"}}"#;
        let effects = effects(line);
        assert!(effects.iter().any(|e| matches!(e,
            Effect::Emit(Emit::Post { content: Content::Permission(p), .. })
                if p.tool == "Write" && p.summary == "/tmp/probe.txt" && p.state == PermissionState::Pending)));
        assert!(effects.iter().any(|e| matches!(e,
            Effect::Waiting { request_id, .. } if request_id == "a52be34e")));
    }

    #[test]
    fn decisions_answer_in_the_protocol() {
        let input = json!({"file_path": "/tmp/probe.txt"});
        let kept = permissions::always("Write", &json!([]));
        let allow: Value =
            serde_json::from_str(&decision_line("r1", Decision::Approve, &input, &kept, ""))
                .unwrap();
        assert_eq!(allow["response"]["request_id"], "r1");
        assert_eq!(allow["response"]["response"]["behavior"], "allow");
        assert_eq!(allow["response"]["response"]["updatedInput"], input);
        assert!(allow["response"]["response"]["updatedPermissions"].is_null());
        let always: Value =
            serde_json::from_str(&decision_line("r1", Decision::Always, &input, &kept, ""))
                .unwrap();
        assert_eq!(always["response"]["response"]["behavior"], "allow");
        assert_eq!(always["response"]["response"]["updatedPermissions"], kept);
        let deny: Value =
            serde_json::from_str(&decision_line("r1", Decision::Deny, &input, &kept, "no"))
                .unwrap();
        assert_eq!(
            deny["response"]["response"],
            json!({"behavior": "deny", "message": "no"})
        );
    }

    #[test]
    fn questions_go_to_the_chat() {
        let line = r#"{"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"Qual crate?","header":"Crate","options":[],"multiSelect":false}]},"permission_suggestions":[]}}"#;
        let effects = effects(line);
        assert_eq!(said(&effects), [("claude:c1".into(), "Qual crate?".into())]);
        assert!(
            effects
                .iter()
                .any(|e| matches!(e, Effect::Write(line) if line.contains("\"deny\"")))
        );
    }

    #[test]
    fn requests_answered_in_the_history_are_not_asked_again() {
        let request = r#"{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"},"permission_suggestions":[],"tool_use_id":"toolu_9"}}"#;
        let result = r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_9","content":"ok"}]},"session_id":"37e6a786-43a7-487e-a7e4-eabed91ecf56"}"#;
        let mut replaying = reader();
        replaying.answered = answered(&format!("{request}\n{result}\n"));
        assert!(
            replaying
                .line(request, &mut || PermissionId::new(1u64))
                .is_empty()
        );
        assert!(
            !reader()
                .line(request, &mut || PermissionId::new(1u64))
                .is_empty()
        );
    }

    #[test]
    fn a_reply_streams_in_then_lands_as_a_message() {
        let mut reader = reader();
        let mut next = || PermissionId::new(1u64);
        let delta = |text: &str| {
            format!(
                r#"{{"type":"stream_event","event":{{"type":"content_block_delta","index":0,"delta":{{"type":"text_delta","text":"{text}"}}}},"uuid":"u","session_id":"s"}}"#
            )
        };
        let typed = |effects: Vec<Effect>| -> Vec<String> {
            effects
                .into_iter()
                .filter_map(|e| match e {
                    Effect::Emit(Emit::Event(DomainEvent::Typing { text, .. })) => Some(text),
                    _ => None,
                })
                .collect()
        };
        reader.line(r#"{"type":"stream_event","event":{"type":"message_start","message":{}},"uuid":"u","session_id":"s"}"#, &mut next);
        assert_eq!(
            typed(reader.line(&delta("O crate "), &mut next)),
            ["O crate "]
        );
        assert_eq!(
            typed(reader.line(&delta("é gc-term."), &mut next)),
            ["O crate é gc-term."]
        );
        let reply = r#"{"type":"assistant","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"text","text":"O crate é gc-term."}]},"session_id":"s"}"#;
        let effects = reader.line(reply, &mut next);
        assert_eq!(
            said(&effects),
            [("claude:c1".into(), "O crate é gc-term.".into())]
        );
        assert_eq!(typed(effects), [""], "the draft goes as the message lands");
    }

    #[test]
    fn a_message_for_someone_else_is_not_the_default_sessions() {
        let held = Held::new(
            "/nonexistent",
            HostId::new("arrakis"),
            [],
            MemberId::new("pedro"),
        );
        let (input, mut lines) = mpsc::unbounded_channel();
        let project = ProjectId::new("ground-control");
        held.shared.lock().unwrap().sessions.insert(
            "claude-ground-control-1".into(),
            Session {
                project: Some(project.clone()),
                id: None,
                input,
                posted: Posted::default(),
            },
        );
        let room = About::Project(project);
        assert!(
            !held.post(&room, "@liet ta ai?"),
            "liet isn't a held session"
        );
        assert!(lines.try_recv().is_err());
        assert!(
            held.post(&room, "roda os testes"),
            "no mention: the only session takes it"
        );
        assert!(held.post(&room, "@claude:claude-ground-control-1 e agora?"));
        assert!(lines.try_recv().is_ok() && lines.try_recv().is_ok());
    }

    /// The flags after the ones every session has.
    fn chosen(answers: &[(&str, &str)]) -> Vec<String> {
        let answers: Answers = answers
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        command(&answers)[base_command().len()..].to_vec()
    }

    #[test]
    fn a_session_starts_as_its_form_chose() {
        assert_eq!(chosen(&[]), ["--permission-mode", "manual"]);
        assert_eq!(
            chosen(&[
                ("mode", "acceptEdits"),
                ("model", "sonnet"),
                ("effort", "high")
            ]),
            [
                "--permission-mode",
                "acceptEdits",
                "--model",
                "sonnet",
                "--effort",
                "high"
            ]
        );
        assert_eq!(
            chosen(&[
                ("mode", "plan"),
                ("model", "default"),
                ("effort", "default")
            ]),
            ["--permission-mode", "plan"],
            "default leaves it to the config"
        );
    }

    #[test]
    fn only_listed_choices_reach_the_command() {
        assert_eq!(
            chosen(&[
                ("mode", "bypassPermissions"),
                ("model", "--dangerously-skip-permissions"),
                ("effort", "ultra")
            ]),
            ["--permission-mode", "manual"]
        );
    }

    #[test]
    fn what_no_held_session_takes_stays_in_the_room() {
        use crate::claude::Claude;
        use crate::connector::Chat as _;

        let held = Held::new(
            "/nonexistent",
            HostId::new("arrakis"),
            [],
            MemberId::new("pedro"),
        );
        let (input, mut lines) = mpsc::unbounded_channel();
        let project = ProjectId::new("ground-control");
        let posted = Posted::default();
        held.shared.lock().unwrap().sessions.insert(
            "claude-ground-control-1".into(),
            Session {
                project: Some(project.clone()),
                id: None,
                input,
                posted: posted.clone(),
            },
        );
        let mut claude = Claude::new("/nonexistent", held, None, None);
        let (out, mut emits) = Outbox::channel(8);
        let room = About::Project(project);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut line = |text: &str| {
            runtime.block_on(claude.post(room.clone(), text.into(), &out));
            match emits.try_recv() {
                Ok(Emit::Post {
                    about,
                    content: Content::Chat(chat),
                }) => (about, chat.from.to_string(), chat.text),
                other => panic!("expected your line in the room, got {other:?}"),
            }
        };

        let liet = line("@liet ta ai?");
        assert_eq!(liet, (room.clone(), "pedro".into(), "@liet ta ai?".into()));
        assert!(lines.try_recv().is_err(), "the held session didn't get it");

        // Taken by the held session, it's in the room at once, before the
        // session gets to read it; its echo is expected.
        let taken = line("roda os testes");
        assert_eq!(taken.2, "roda os testes");
        assert!(lines.try_recv().is_ok());
        assert_eq!(*posted.lock().unwrap(), ["roda os testes"]);
    }

    #[test]
    fn the_echo_of_what_the_room_posted_is_not_posted_again() {
        let mut reader = reader();
        reader
            .posted
            .lock()
            .unwrap()
            .push_back("roda os testes".into());
        let prompt = r#"{"type":"user","message":{"role":"user","content":"roda os testes"},"session_id":"37e6a786-43a7-487e-a7e4-eabed91ecf56"}"#;
        let mut next = || PermissionId::new(7u64);
        assert!(said(&reader.line(prompt, &mut next)).is_empty());
        assert!(reader.posted.lock().unwrap().is_empty());
        // Once echoed, the same words again are history.
        assert_eq!(
            said(&reader.line(prompt, &mut next)),
            [("pedro".into(), "roda os testes".into())]
        );
    }

    #[test]
    fn an_interrupt_is_the_sdks_control_request() {
        let line = interrupt_line("ground-control-interrupt-1");
        assert!(line.ends_with('\n'));
        assert_eq!(
            serde_json::from_str::<Value>(&line).unwrap(),
            json!({
                "type": "control_request",
                "request_id": "ground-control-interrupt-1",
                "request": {"subtype": "interrupt"},
            })
        );
    }

    #[test]
    fn stop_interrupts_the_session_spoken_to_and_says_so() {
        use crate::claude::{Claude, ClaudeAction};
        use crate::connector::Connector as _;
        use gc_domain::action::Context;

        let held = Held::new(
            "/nonexistent",
            HostId::new("arrakis"),
            [],
            MemberId::new("pedro"),
        );
        let project = ProjectId::new("ground-control");
        let mut claude = Claude::new("/nonexistent", held.clone(), None, None);
        let (out, mut emits) = Outbox::channel(8);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut stop = || {
            let context = Context {
                project: Some(project.clone()),
                ..Context::default()
            };
            runtime.block_on(claude.invoke(ClaudeAction::Stop, context, &out));
            match emits.try_recv() {
                Ok(Emit::Post {
                    content: Content::Event(event),
                    ..
                }) => event.text,
                other => panic!("expected a note, got {other:?}"),
            }
        };

        assert_eq!(stop(), "no Claude session here to stop");

        let (input, mut lines) = mpsc::unbounded_channel();
        held.shared.lock().unwrap().sessions.insert(
            "claude-ground-control-1".into(),
            Session {
                project: Some(project.clone()),
                id: None,
                input,
                posted: Posted::default(),
            },
        );
        assert_eq!(stop(), "interrupting claude-ground-control-1");
        let line: Value = serde_json::from_str(&lines.try_recv().unwrap()).unwrap();
        assert_eq!(line["request"]["subtype"], "interrupt");
    }

    #[test]
    fn a_request_claude_code_takes_back_is_withdrawn() {
        // As an interrupted turn ends: the waiting request is cancelled,
        // and Claude Code notes the interruption as yours.
        let cancel = r#"{"type":"control_cancel_request","request_id":"2a41eee9"}"#;
        let cancelled = effects(cancel);
        assert_eq!(
            cancelled,
            [Effect::Cancelled {
                request_id: "2a41eee9".into()
            }]
        );
        let note = r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]},"parent_tool_use_id":null,"session_id":"cb0dede2-03f1-4b01-bdad-c912c6684735"}"#;
        assert!(said(&effects(note)).is_empty());

        let held = Held::new(
            "/nonexistent",
            HostId::new("arrakis"),
            [],
            MemberId::new("pedro"),
        );
        let waiting = |holder: &str, request_id: &str| Waiting {
            holder: holder.into(),
            request_id: request_id.into(),
            input: json!({}),
            kept: json!([]),
        };
        {
            let mut shared = held.shared.lock().unwrap();
            shared
                .waiting
                .insert(PermissionId::new(1u64), waiting("c1", "2a41eee9"));
            shared
                .waiting
                .insert(PermissionId::new(2u64), waiting("c2", "2a41eee9"));
        }
        let (out, mut emits) = Outbox::channel(8);
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(held.apply("c1", cancelled, &out));
        assert_eq!(
            emits.try_recv().unwrap(),
            Emit::Event(DomainEvent::PermissionWithdrawn {
                permission: PermissionId::new(1u64)
            })
        );
        assert!(emits.try_recv().is_err());
        let left: Vec<_> = held
            .shared
            .lock()
            .unwrap()
            .waiting
            .keys()
            .cloned()
            .collect();
        assert_eq!(left, [PermissionId::new(2u64)], "another session's stays");
    }

    #[test]
    fn a_subagents_prompt_is_not_yours() {
        let line = r#"{"type":"user","message":{"role":"user","content":"Você é o subagente de índice 2."},"parent_tool_use_id":"toolu_7","session_id":"37e6a786-43a7-487e-a7e4-eabed91ecf56"}"#;
        assert!(said(&effects(line)).is_empty());
    }

    #[test]
    fn mode_and_model_changes_are_control_requests() {
        let line = mode_line("ground-control-mode-1", "plan").unwrap();
        assert!(line.ends_with('\n'));
        assert_eq!(
            serde_json::from_str::<Value>(&line).unwrap(),
            json!({
                "type": "control_request",
                "request_id": "ground-control-mode-1",
                "request": {"subtype": "set_permission_mode", "mode": "plan"},
            })
        );
        let line = model_line("ground-control-model-1", "haiku").unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&line).unwrap()["request"],
            json!({"subtype": "set_model", "model": "haiku"})
        );
        let line = model_line("ground-control-model-2", "default").unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&line).unwrap()["request"],
            json!({"subtype": "set_model"}),
            "default hands it back to the config"
        );
    }

    #[test]
    fn only_listed_modes_and_models_are_sent() {
        assert_eq!(mode_line("r", "bypassPermissions"), None);
        assert_eq!(mode_line("r", "default"), None);
        assert_eq!(model_line("r", "--dangerously-skip-permissions"), None);
        assert_eq!(choose("bypassPermissions", None, MODES), None);
        assert_eq!(
            choose("bypassPermissions", Some("bypassPermissions"), MODES),
            None
        );
    }

    #[test]
    fn what_is_typed_wins_over_the_form() {
        let chose = |args: &str, answer: Option<&str>| choose(args, answer, MODES);
        assert_eq!(chose("plan", None), Some(("plan".into(), String::new())));
        assert_eq!(
            chose("plan  claude-gc-2 ", Some("manual")),
            Some(("plan".into(), "claude-gc-2".into()))
        );
        assert_eq!(
            chose("claude-gc-2", Some("acceptEdits")),
            Some(("acceptEdits".into(), "claude-gc-2".into())),
            "not a mode: the form's answer, and the args name the session"
        );
        assert_eq!(
            chose("", Some("auto")),
            Some(("auto".into(), String::new()))
        );
    }

    #[test]
    fn a_refused_change_is_an_alert() {
        let refused = r#"{"type":"control_response","response":{"subtype":"error","request_id":"ground-control-mode-17","error":"Invalid permission mode"}}"#;
        assert_eq!(
            said(&effects(refused)),
            [(
                "event".into(),
                "couldn't change the mode: Invalid permission mode".into()
            )]
        );
        let fine = r#"{"type":"control_response","response":{"subtype":"success","request_id":"ground-control-model-17"}}"#;
        assert!(effects(fine).is_empty());
        let others = r#"{"type":"control_response","response":{"subtype":"error","request_id":"ground-control-init","error":"x"}}"#;
        assert!(effects(others).is_empty());
    }

    #[test]
    fn mode_switches_the_session_spoken_to_and_says_so() {
        use crate::claude::{Claude, ClaudeAction};
        use crate::connector::Connector as _;
        use gc_domain::action::Context;

        let held = Held::new(
            "/nonexistent",
            HostId::new("arrakis"),
            [],
            MemberId::new("pedro"),
        );
        let project = ProjectId::new("ground-control");
        let mut claude = Claude::new("/nonexistent", held.clone(), None, None);
        let (out, mut emits) = Outbox::channel(8);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut invoke = |action: ClaudeAction, args: &str| {
            let context = Context {
                project: Some(project.clone()),
                args: args.into(),
                ..Context::default()
            };
            runtime.block_on(claude.invoke(action, context, &out));
            match emits.try_recv() {
                Ok(Emit::Post {
                    content: Content::Event(event),
                    ..
                }) => (event.text, event.level),
                other => panic!("expected a note, got {other:?}"),
            }
        };

        assert_eq!(
            invoke(ClaudeAction::Mode, "plan"),
            (
                "no Claude session here to change the mode of".into(),
                Level::Alert
            )
        );

        let (input, mut lines) = mpsc::unbounded_channel();
        held.shared.lock().unwrap().sessions.insert(
            "claude-ground-control-1".into(),
            Session {
                project: Some(project.clone()),
                id: None,
                input,
                posted: Posted::default(),
            },
        );
        assert_eq!(
            invoke(ClaudeAction::Mode, "bypassPermissions").1,
            Level::Alert
        );
        assert!(lines.try_recv().is_err(), "nothing sent");
        assert_eq!(
            invoke(ClaudeAction::Mode, "plan"),
            ("claude-ground-control-1 now in plan".into(), Level::Info)
        );
        let line: Value = serde_json::from_str(&lines.try_recv().unwrap()).unwrap();
        assert_eq!(line["request"]["mode"], "plan");
        assert_eq!(
            invoke(ClaudeAction::Model, "haiku claude-ground-control-1"),
            ("claude-ground-control-1 now on haiku".into(), Level::Info)
        );
        let line: Value = serde_json::from_str(&lines.try_recv().unwrap()).unwrap();
        assert_eq!(line["request"]["model"], "haiku");
        assert!(
            line["request_id"]
                .as_str()
                .unwrap()
                .starts_with("ground-control-model-")
        );
    }

    #[test]
    fn a_turn_says_typing_then_the_tool_then_idle_each_once() {
        let mut reader = reader();
        let mut next = || PermissionId::new(1u64);
        let mut told = |line: &str| -> Vec<Presence> {
            reader
                .line(line, &mut next)
                .into_iter()
                .filter_map(|e| match e {
                    Effect::Emit(Emit::Change(Change::Presence { presence, .. })) => Some(presence),
                    _ => None,
                })
                .collect()
        };
        let start = r#"{"type":"stream_event","event":{"type":"message_start","message":{}},"uuid":"u","session_id":"s"}"#;
        let delta = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Vou "}},"uuid":"u","session_id":"s"}"#;
        let tool = r#"{"type":"assistant","message":{"id":"m1","role":"assistant","model":"claude","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"cargo test --workspace -- --nocapture --test-threads 1"}}]},"session_id":"s"}"#;
        let result = r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]},"session_id":"37e6a786-43a7-487e-a7e4-eabed91ecf56"}"#;
        let reply = r#"{"type":"assistant","message":{"id":"m2","role":"assistant","model":"claude","content":[{"type":"text","text":"Passou."}]},"session_id":"s"}"#;
        let end = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":1200,"duration_api_ms":900,"num_turns":1,"result":"Passou.","session_id":"s","uuid":"u1","total_cost_usd":0.01,"usage":{"input_tokens":10,"output_tokens":38}}"#;

        assert_eq!(told(start), [Presence::Typing]);
        assert!(told(delta).is_empty() && told(delta).is_empty());
        assert_eq!(
            told(tool),
            [Presence::Running(Tool {
                name: "Bash".into(),
                summary: "cargo test --workspace -- --nocapture --test-threads…".into(),
            })]
        );
        assert!(
            told(result).is_empty(),
            "still running until Claude goes on"
        );
        assert_eq!(told(start), [Presence::Typing]);
        assert!(told(reply).is_empty());
        assert_eq!(told(end), [Presence::Idle]);
        assert!(told(end).is_empty(), "idle already");
    }

    #[test]
    fn a_held_session_is_known_by_its_id() {
        let held = Held::new(
            "/nowhere",
            HostId::new("arrakis"),
            [],
            MemberId::new("pedro"),
        );
        let (input, _lines) = mpsc::unbounded_channel();
        held.shared.lock().unwrap().sessions.insert(
            "liet".into(),
            Session {
                project: None,
                id: Some("9735fabf".into()),
                input,
                posted: Posted::default(),
            },
        );
        assert!(held.holds("9735fabf"));
        assert!(!held.holds("b2206064"));
    }

    #[test]
    fn new_session_ids_are_uuids_and_differ() {
        let (a, b) = (new_session_id(), new_session_id());
        assert_ne!(a, b);
        let parts: Vec<usize> = a.split('-').map(str::len).collect();
        assert_eq!(parts, [8, 4, 4, 4, 12]);
        assert_eq!(&a[14..15], "4", "version 4: {a}");
        assert!("89ab".contains(&a[19..20]), "variant: {a}");
    }

    #[test]
    fn a_session_ends_only_once_you_say_yes() {
        use crate::claude::{Claude, ClaudeAction};
        use crate::connector::Connector as _;
        use gc_domain::action::Context;

        let held = Held::new(
            "/nonexistent",
            HostId::new("arrakis"),
            [],
            MemberId::new("pedro"),
        );
        let mut claude = Claude::new("/nonexistent", held, None, None);
        let (out, mut emits) = Outbox::channel(8);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut end = |answer: Option<&str>| {
            let context = Context {
                project: Some(ProjectId::new("ground-control")),
                answers: answer
                    .map(|a| ("end".to_string(), a.to_string()))
                    .into_iter()
                    .collect(),
                member: Some(MemberId::new("claude:liet")),
                ..Context::default()
            };
            runtime.block_on(claude.invoke(ClaudeAction::End, context, &out));
            emits.try_recv().is_ok()
        };
        assert!(!end(None), "no answer: nothing happens");
        assert!(!end(Some("no")), "no: nothing happens");
        assert!(end(Some("yes")), "yes: it tries, and says so");
        let (out2, mut emits2) = Outbox::channel(8);
        let context = Context {
            project: Some(ProjectId::new("ground-control")),
            answers: [("end".to_string(), "yes".to_string())]
                .into_iter()
                .collect(),
            ..Context::default()
        };
        runtime.block_on(claude.invoke(ClaudeAction::End, context, &out2));
        assert!(
            emits2.try_recv().is_err(),
            "no agent selected: nothing ends"
        );
    }

    #[test]
    fn earlier_sessions_are_found_by_their_last_name() {
        let dir = std::env::temp_dir().join(format!("gc-named-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let title = |t: &str| format!(r#"{{"type":"custom-title","customTitle":"{t}"}}"#);
        std::fs::write(dir.join("old.jsonl"), title("liet")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(
            dir.join("renamed.jsonl"),
            format!("{}\n{}", title("liet"), title("liet (2)")),
        )
        .unwrap();
        std::fs::write(dir.join("other.jsonl"), title("duncan")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("new.jsonl"), title("liet")).unwrap();
        assert_eq!(named_sessions(&dir, "liet"), ["new", "old"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
