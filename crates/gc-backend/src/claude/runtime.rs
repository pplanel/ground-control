//! What a held session's stream tells about what it runs: its runtime
//! (model, mode, effort, context, tokens), the subagents it starts and
//! the commands it runs in the background ([`gc_domain::runtime`]).
//!
//! The room shows none of a subagent's turns (see [`super::held`]); they
//! are counted here instead, a [`Task`] per subagent. Claude Code says:
//!
//! - in `system/init`, its model, permission mode, effort (when set) and
//!   folder; in `system/status`, a mode changed mid-session;
//! - in each top-level `assistant` line, the model and the turn's usage,
//!   which is how full its context is; in `result`, the window of each
//!   model it used and what it has spent (`modelUsage`, which counts
//!   subagents too);
//! - an `Agent` (once `Task`) call starts a subagent, and every line with
//!   that call's id as `parent_tool_use_id` is the subagent's: its tool
//!   calls are counted from them, its own nested subagents too;
//! - a call with `run_in_background` starts background work;
//! - `system/task_started`, `task_progress`, `task_updated` and
//!   `task_notification` (Claude Code 2.1.239 and later) tell when such
//!   work started, how it goes and how it ended, a background subagent's
//!   too, and work started without a call of its own (`Monitor`).
//!
//! What it doesn't say: a background command's process (see
//! [`crate::processes`] for the processes under the session), or a
//! subagent's folder. A foreground subagent ends with its call's result;
//! background work ends only when Claude Code notifies it, and when the
//! session ends first, it is [`TaskState::Lost`].

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;

use gc_domain::event::DomainEvent;
use gc_domain::id::{MemberId, ToolCallId};
use gc_domain::member::Tool;
use gc_domain::runtime::{ContextUse, Known, Runtime, Task, TaskKind, TaskState, Tokens};
use jiff::{SignedDuration, Timestamp};
use serde_json::Value;

use crate::permissions;

/// The tools that start a subagent: `Agent`, and its older name.
const SUBAGENTS: &[&str] = &["Agent", "Task"];
/// How many recent tool calls are kept, to name work Claude Code reports
/// only by its task.
const RECENT: usize = 64;
/// The longest outcome kept: a subagent's report is its whole answer.
const OUTCOME: usize = 200;

/// A held session's runtime as it was launched, from its holder: its
/// command's `--model`, `--permission-mode` and `--effort`, its folder,
/// its processes and when it started. The stream tells the rest.
///
/// ```
/// use gc_backend::claude::runtime::launched;
/// use gc_domain::id::MemberId;
///
/// let command = ["claude", "-p", "--permission-mode", "plan", "--effort", "high"].map(String::from);
/// let runtime = launched(MemberId::new("claude:liet"), &command, None, Some(41), 40, None);
/// assert_eq!(runtime.mode.as_deref(), Some("plan"));
/// assert_eq!(runtime.effort.as_deref(), Some("high"));
/// assert_eq!(runtime.model, None);
/// assert_eq!((runtime.pid, runtime.holder), (Some(41), Some(40)));
/// ```
pub fn launched(
    member: MemberId,
    command: &[String],
    cwd: Option<PathBuf>,
    pid: Option<u32>,
    holder: u32,
    started: Option<Timestamp>,
) -> Runtime {
    let flag = |name: &str| {
        command
            .windows(2)
            .find(|pair| pair[0] == name)
            .map(|pair| pair[1].clone())
    };
    Runtime {
        cwd,
        model: flag("--model"),
        mode: flag("--permission-mode"),
        effort: flag("--effort"),
        started,
        pid,
        holder: Some(holder),
        ..Runtime::new(member, Known::Full)
    }
}

/// Follows one held session's stream, line by line, and tells what
/// changed in its runtime and tasks. Fed a session's whole history at
/// once, it ends where the session is.
#[derive(Debug, Clone)]
pub struct Tracker {
    runtime: Runtime,
    /// The runtime as last told.
    told: Option<Runtime>,
    tasks: BTreeMap<ToolCallId, Task>,
    /// Tasks as last told.
    told_tasks: HashMap<ToolCallId, Task>,
    /// Tasks changed by the line being read.
    touched: BTreeSet<ToolCallId>,
    /// The tool calls seen per subagent, so a call told twice counts once.
    calls: HashMap<ToolCallId, HashSet<String>>,
    /// Claude Code's task ids, to the call that started each.
    task_ids: HashMap<String, ToolCallId>,
    /// Recent tool calls: id, tool, what it runs.
    recent: VecDeque<(String, String, String)>,
    /// Each model's context window, as `result` lines say.
    windows: BTreeMap<String, u64>,
    /// The latest time a line carried: when what it tells happened.
    clock: Option<Timestamp>,
    /// The time of the last fact told, so each is later than the one
    /// before and the world keeps the last.
    last: Option<Timestamp>,
}

impl Tracker {
    /// Follows the session whose runtime is `runtime` so far (see
    /// [`launched`]).
    pub fn new(runtime: Runtime) -> Self {
        Self {
            runtime,
            told: None,
            tasks: BTreeMap::new(),
            told_tasks: HashMap::new(),
            touched: BTreeSet::new(),
            calls: HashMap::new(),
            task_ids: HashMap::new(),
            recent: VecDeque::new(),
            windows: BTreeMap::new(),
            clock: None,
            last: None,
        }
    }

    /// The session's runtime so far.
    pub fn runtime(&self) -> &Runtime {
        &self.runtime
    }

    /// The session's tasks so far, by id.
    pub fn tasks(&self) -> impl Iterator<Item = &Task> {
        self.tasks.values()
    }

    /// The runtime as known now, as a fact true at `now`, if not told yet.
    pub fn first(&mut self, now: Timestamp) -> Vec<DomainEvent> {
        self.changes(now)
    }

    /// What `line` changes, as facts true at `now`: the runtime, if it
    /// changed, and each task that did.
    pub fn line(&mut self, line: &str, now: Timestamp) -> Vec<DomainEvent> {
        let Ok(value) = serde_json::from_str::<Value>(line.trim()) else {
            return Vec::new();
        };
        if let Some(at) = value["timestamp"]
            .as_str()
            .and_then(|t| t.parse::<Timestamp>().ok())
        {
            self.clock = Some(self.clock.map_or(at, |clock| clock.max(at)));
        }
        match value["type"].as_str() {
            Some("system") => self.system(&value),
            Some("assistant") => self.assistant(&value),
            Some("user") => self.user(&value),
            Some("result") => self.result(&value),
            _ => {}
        }
        self.changes(now)
    }

    /// The session ended: work still running is lost, as facts true at
    /// `now`.
    pub fn ended(&mut self, now: Timestamp) -> Vec<DomainEvent> {
        let running: Vec<ToolCallId> = self
            .tasks
            .iter()
            .filter(|(_, task)| task.state.running())
            .map(|(id, _)| id.clone())
            .collect();
        for id in running {
            if let Some(task) = self.task(&id) {
                task.state = TaskState::Lost;
            }
        }
        self.changes(now)
    }

    /// What changed since last told, as facts true at `now` or just after
    /// the last.
    fn changes(&mut self, now: Timestamp) -> Vec<DomainEvent> {
        let at = match self.last {
            Some(last) if now <= last => last + SignedDuration::from_nanos(1),
            _ => now,
        };
        let mut events = Vec::new();
        if self.told.as_ref() != Some(&self.runtime) {
            self.told = Some(self.runtime.clone());
            events.push(DomainEvent::RuntimeChanged {
                runtime: Box::new(self.runtime.clone()),
                at,
            });
        }
        for id in std::mem::take(&mut self.touched) {
            let Some(task) = self.tasks.get(&id) else {
                continue;
            };
            if self.told_tasks.get(&id) != Some(task) {
                self.told_tasks.insert(id, task.clone());
                events.push(DomainEvent::TaskChanged {
                    task: Box::new(task.clone()),
                    at,
                });
            }
        }
        if !events.is_empty() {
            self.last = Some(at);
        }
        events
    }

    /// Task `id`, to change, marked as changed.
    fn task(&mut self, id: &ToolCallId) -> Option<&mut Task> {
        let task = self.tasks.get_mut(id)?;
        self.touched.insert(id.clone());
        Some(task)
    }

    /// The call that started Claude Code's task `task_id`, or the one a
    /// `tool_use_id` names.
    fn task_of(&self, value: &Value) -> Option<ToolCallId> {
        value["task_id"]
            .as_str()
            .and_then(|id| self.task_ids.get(id).cloned())
            .or_else(|| value["tool_use_id"].as_str().map(ToolCallId::new))
    }

    /// `system` lines: the session's settings, and tasks' lives.
    fn system(&mut self, value: &Value) {
        let text = |name: &str| value[name].as_str().map(str::to_string);
        match value["subtype"].as_str() {
            Some("init") => {
                self.runtime.model = text("model").or(self.runtime.model.take());
                self.runtime.mode = text("permissionMode").or(self.runtime.mode.take());
                self.runtime.effort = text("effort").or(self.runtime.effort.take());
                self.runtime.cwd = text("cwd").map(PathBuf::from).or(self.runtime.cwd.take());
                self.window();
            }
            Some("status") => {
                if let Some(mode) = text("permissionMode") {
                    self.runtime.mode = Some(mode);
                }
            }
            Some("task_started") => self.task_started(value),
            Some("task_progress") => {
                let Some(id) = self.task_of(value) else {
                    return;
                };
                let tools = count(&value["usage"]["tool_uses"]);
                let last = text("last_tool_name");
                if let Some(task) = self.task(&id) {
                    task.tools = task.tools.max(tools);
                    if let Some(name) = last
                        && task.last_tool.as_ref().is_none_or(|t| t.name != name)
                    {
                        task.last_tool = Some(Tool::new(name, ""));
                    }
                }
            }
            Some("task_updated") => {
                let Some(id) = self.task_of(value) else {
                    return;
                };
                let patch = &value["patch"];
                let state = patch["status"].as_str().map(state);
                let ended = patch["end_time"]
                    .as_i64()
                    .and_then(|ms| Timestamp::from_millisecond(ms).ok());
                let error = patch["error"].as_str().map(short);
                let background = patch["is_backgrounded"].as_bool();
                if let Some(task) = self.task(&id) {
                    task.state = state.unwrap_or(task.state);
                    task.ended = ended.or(task.ended);
                    task.outcome = error.or(task.outcome.take());
                    task.background = background.unwrap_or(task.background);
                }
            }
            Some("task_notification") => {
                let Some(id) = self.task_of(value) else {
                    return;
                };
                let state = value["status"].as_str().map(state);
                let summary = value["summary"].as_str().map(short);
                let tools = count(&value["usage"]["tool_uses"]);
                let clock = self.clock;
                if let Some(task) = self.task(&id) {
                    task.state = state.unwrap_or(task.state);
                    task.outcome = summary.or(task.outcome.take());
                    task.tools = task.tools.max(tools);
                    if !task.state.running() {
                        task.ended = task.ended.or(clock);
                    }
                }
            }
            _ => {}
        }
    }

    /// `system/task_started`: work Claude Code tracks began. It names a
    /// task already known by its call, or one that has none here yet.
    fn task_started(&mut self, value: &Value) {
        if value["ambient"] == true || value["skip_transcript"] == true {
            return; // Housekeeping, not work.
        }
        let Some(task_id) = value["task_id"].as_str() else {
            return;
        };
        let id = value["tool_use_id"].as_str().map_or_else(
            || ToolCallId::new(format!("task:{task_id}")),
            ToolCallId::new,
        );
        self.task_ids.insert(task_id.to_string(), id.clone());
        let parent = value["parent_task_id"]
            .as_str()
            .and_then(|p| self.task_ids.get(p).cloned());
        let agent = value["task_type"] == "local_agent";
        let kind = value["subagent_type"].as_str().map(str::to_string);
        let description = value["description"].as_str().map(str::to_string);
        let background = value["is_backgrounded"].as_bool();
        if !self.tasks.contains_key(&id) {
            let call = self
                .recent
                .iter()
                .find(|(call, ..)| *call == id.to_string());
            let kind = if agent {
                TaskKind::Subagent { kind: None }
            } else {
                TaskKind::Command {
                    tool: call.map_or_else(
                        || value["task_type"].as_str().unwrap_or("task").to_string(),
                        |(_, tool, _)| tool.clone(),
                    ),
                    command: call.map(|(.., what)| what.clone()),
                }
            };
            let task = self.started(id.clone(), kind, None, parent.clone());
            self.tasks.insert(id.clone(), task);
        }
        if let Some(task) = self.task(&id) {
            if let TaskKind::Subagent { kind: known @ None } = &mut task.kind {
                *known = kind;
            }
            task.description = task.description.take().or(description);
            task.background = background.unwrap_or(task.background);
            task.parent = task.parent.take().or(parent);
        }
    }

    /// A task `id` of `kind` starting now, from `parent`'s turn if any.
    fn started(
        &self,
        id: ToolCallId,
        kind: TaskKind,
        description: Option<String>,
        parent: Option<ToolCallId>,
    ) -> Task {
        Task {
            id,
            session: self.runtime.member.clone(),
            kind,
            description,
            background: false,
            parent,
            state: TaskState::Running,
            started: self.clock,
            ended: None,
            tools: None,
            last_tool: None,
            outcome: None,
        }
    }

    /// `assistant` lines: the session's model and context, from its own
    /// turns; the calls that start tasks, and those a subagent makes.
    fn assistant(&mut self, value: &Value) {
        let message = &value["message"];
        let parent = value["parent_tool_use_id"].as_str().map(ToolCallId::new);
        if parent.is_none() {
            if let Some(model) = message["model"].as_str() {
                self.runtime.model = Some(model.to_string());
            }
            let usage = &message["usage"];
            if usage.is_object() {
                let used = [
                    "input_tokens",
                    "cache_creation_input_tokens",
                    "cache_read_input_tokens",
                ]
                .iter()
                .filter_map(|field| usage[*field].as_u64())
                .sum();
                self.runtime.context = Some(ContextUse { used, window: None });
                self.window();
            }
        }
        let calls = message["content"].as_array().into_iter().flatten();
        for block in calls.filter(|block| block["type"] == "tool_use") {
            let (Some(call), Some(name)) = (block["id"].as_str(), block["name"].as_str()) else {
                continue;
            };
            let input = &block["input"];
            let what = permissions::input(input);
            if let Some(parent) = &parent
                && let Some(task) = self.task(parent)
            {
                task.last_tool = Some(Tool::new(name, &what));
                let seen = self.calls.entry(parent.clone()).or_default();
                seen.insert(call.to_string());
                let seen = u32::try_from(seen.len()).unwrap_or(u32::MAX);
                if let Some(task) = self.tasks.get_mut(parent) {
                    task.tools = Some(task.tools.unwrap_or_default().max(seen));
                }
            }
            let id = ToolCallId::new(call);
            let background = input["run_in_background"] == true;
            let kind = if SUBAGENTS.contains(&name) {
                Some(TaskKind::Subagent {
                    kind: input["subagent_type"].as_str().map(str::to_string),
                })
            } else if background {
                Some(TaskKind::Command {
                    tool: name.to_string(),
                    command: Some(Tool::new(name, &what).summary),
                })
            } else {
                None
            };
            if let Some(kind) = kind
                && !self.tasks.contains_key(&id)
            {
                let description = input["description"].as_str().map(str::to_string);
                let mut task = self.started(id.clone(), kind, description, parent.clone());
                task.background = background;
                self.tasks.insert(id.clone(), task);
                self.touched.insert(id);
            }
            if self.recent.len() == RECENT {
                self.recent.pop_front();
            }
            self.recent.push_back((
                call.to_string(),
                name.to_string(),
                Tool::new(name, &what).summary,
            ));
        }
    }

    /// `user` lines: a result ends a foreground subagent's call, and so
    /// the subagent. A background task's result only says it started.
    fn user(&mut self, value: &Value) {
        let clock = self.clock;
        let results = value["message"]["content"].as_array().into_iter().flatten();
        let ended: Vec<(ToolCallId, bool)> = results
            .filter(|block| block["type"] == "tool_result")
            .filter_map(|block| {
                let id = ToolCallId::new(block["tool_use_id"].as_str()?);
                Some((id, block["is_error"] == true))
            })
            .collect();
        for (id, error) in ended {
            let Some(task) = self.tasks.get(&id) else {
                continue;
            };
            if task.background || !task.state.running() {
                continue;
            }
            if let Some(task) = self.task(&id) {
                task.state = if error {
                    TaskState::Failed
                } else {
                    TaskState::Done
                };
                task.ended = task.ended.or(clock);
            }
        }
    }

    /// `result` lines: each model's window and what the session spent,
    /// all models together (subagents' included).
    fn result(&mut self, value: &Value) {
        let Some(models) = value["modelUsage"].as_object() else {
            return;
        };
        let mut tokens = Tokens::default();
        for (model, usage) in models {
            if let Some(window) = usage["contextWindow"].as_u64().filter(|w| *w > 0) {
                self.windows.insert(model.clone(), window);
            }
            let field = |name: &str| usage[name].as_u64().unwrap_or_default();
            tokens.input += field("inputTokens");
            tokens.output += field("outputTokens");
            tokens.cache_read += field("cacheReadInputTokens");
            tokens.cache_write += field("cacheCreationInputTokens");
        }
        self.runtime.tokens = Some(tokens);
        self.window();
    }

    /// Gives the context its model's window, once a `result` has told it.
    fn window(&mut self) {
        let window = self
            .runtime
            .model
            .as_ref()
            .and_then(|model| self.windows.get(model))
            .copied();
        if let Some(context) = &mut self.runtime.context {
            context.window = window.or(context.window);
        }
    }
}

/// A count Claude Code reports, if it does.
fn count(value: &Value) -> Option<u32> {
    value.as_u64().map(|n| u32::try_from(n).unwrap_or(u32::MAX))
}

/// A task's status as Claude Code names it (`completed`, `failed`,
/// `killed`, `stopped`…), as a state; one it doesn't end with is running.
fn state(status: &str) -> TaskState {
    match status {
        "completed" => TaskState::Done,
        "failed" => TaskState::Failed,
        "killed" | "stopped" => TaskState::Stopped,
        _ => TaskState::Running,
    }
}

/// The first line of `text`, at most [`OUTCOME`] characters.
fn short(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or_default();
    let mut short: String = line.chars().take(OUTCOME).collect();
    if short.len() < text.trim().len() {
        short.push('…');
    }
    short
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    // Lines from a real session (Claude Code 2.1.302, `-p --output-format
    // stream-json --verbose`), trimmed of fields not read here: it ran
    // `sleep 3; echo bg-done` in the background and a general-purpose
    // subagent that ran `echo sub-hello`.
    const INIT: &str = r#"{"type":"system","subtype":"init","cwd":"/src/ground-control","session_id":"22283b8a-aa14-4330-ad07-066ce5e54590","model":"claude-haiku-5-5","permissionMode":"default","claude_code_version":"2.1.302"}"#;
    const BACKGROUND: &str = r#"{"type":"assistant","message":{"model":"claude-haiku-5-5","id":"msg_011CgBFK2Ldmz6295kkUU3Yi","type":"message","role":"assistant","content":[{"type":"tool_use","id":"toolu_01XkpUZCs2Z3bDbyWNyqoLvh","name":"Bash","input":{"command":"sleep 3; echo bg-done","description":"Run sleep 3 then echo bg-done in background","run_in_background":true},"caller":{"type":"direct"}}],"stop_reason":null,"usage":{"input_tokens":2,"cache_creation_input_tokens":21349,"cache_read_input_tokens":11228,"output_tokens":2,"service_tier":"standard"}},"parent_tool_use_id":null,"session_id":"22283b8a-aa14-4330-ad07-066ce5e54590","uuid":"5f0d2089-7908-43b4-aa66-900f4cb6665e","timestamp":"2026-10-19T08:03:31.501Z"}"#;
    const AGENT: &str = r#"{"type":"assistant","message":{"model":"claude-haiku-5-5","id":"msg_011CgBFK2Ldmz6295kkUU3Yi","type":"message","role":"assistant","content":[{"type":"tool_use","id":"toolu_013pCG5HzjkVj8TNiWWTYHWN","name":"Agent","input":{"subagent_type":"general-purpose","description":"echo probe","prompt":"Run the Bash command: echo sub-hello. Then reply with its output.","run_in_background":false},"caller":{"type":"direct"}}],"stop_reason":null,"usage":{"input_tokens":2,"cache_creation_input_tokens":21349,"cache_read_input_tokens":11228,"output_tokens":2,"service_tier":"standard"}},"parent_tool_use_id":null,"session_id":"22283b8a-aa14-4330-ad07-066ce5e54590","uuid":"36e1ea95-a992-4d21-8836-441b0a341dcc","timestamp":"2026-10-19T08:03:31.827Z"}"#;
    const AGENT_STARTED: &str = r#"{"type":"system","subtype":"task_started","task_id":"a81e1d68c437c656f","run_id":"0mveywhoo-2be0de1a","tool_use_id":"toolu_013pCG5HzjkVj8TNiWWTYHWN","description":"echo probe","subagent_type":"general-purpose","is_backgrounded":false,"spawn_depth":1,"task_type":"local_agent","prompt":"Run the Bash command: echo sub-hello. Then reply with its output.","uuid":"6967ff97-0858-4e27-a917-76afc0e48fc0","session_id":"22283b8a-aa14-4330-ad07-066ce5e54590"}"#;
    const BACKGROUND_STARTED: &str = r#"{"type":"system","subtype":"task_started","task_id":"bosu4o3gt","run_id":"0mveywitv-91319226","tool_use_id":"toolu_01XkpUZCs2Z3bDbyWNyqoLvh","description":"Run sleep 3 then echo bg-done in background","is_backgrounded":true,"task_type":"local_bash","uuid":"b91c2d66-22c8-4f13-a5fd-00fc3ef0d25f","session_id":"22283b8a-aa14-4330-ad07-066ce5e54590"}"#;
    const BACKGROUND_ACK: &str = r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu_01XkpUZCs2Z3bDbyWNyqoLvh","type":"tool_result","content":"Command running in background with ID: bosu4o3gt. Output is being written to: /tmp/tasks/bosu4o3gt.output. You will be notified when it completes.","is_error":false}]},"parent_tool_use_id":null,"session_id":"22283b8a-aa14-4330-ad07-066ce5e54590","uuid":"bd55b89b-a106-4fb1-8915-373c1ea8da52","timestamp":"2026-10-19T08:03:33.472Z","tool_use_result":{"stdout":"","stderr":"","interrupted":false,"backgroundTaskId":"bosu4o3gt"}}"#;
    const AGENT_PROGRESS: &str = r#"{"type":"system","subtype":"task_progress","task_id":"a81e1d68c437c656f","run_id":"0mveywhoo-2be0de1a","tool_use_id":"toolu_013pCG5HzjkVj8TNiWWTYHWN","description":"Running Print sub-hello via echo","subagent_type":"general-purpose","usage":{"total_tokens":26907,"tool_uses":1,"duration_ms":2306},"last_tool_name":"Bash","uuid":"3595ae15-acda-4753-8081-55f3050a23cd","session_id":"22283b8a-aa14-4330-ad07-066ce5e54590"}"#;
    const AGENT_CALL: &str = r#"{"type":"assistant","message":{"model":"claude-haiku-5-5","id":"msg_011CgBFKEWrbD7NrMNcCDCQy","type":"message","role":"assistant","content":[{"type":"tool_use","id":"toolu_01Dw8LGttJfrJob8iY16uats","name":"Bash","input":{"command":"echo sub-hello","description":"Print sub-hello via echo"},"caller":{"type":"direct"}}],"stop_reason":null,"usage":{"input_tokens":2,"cache_creation_input_tokens":26674,"cache_read_input_tokens":0,"output_tokens":3,"service_tier":"standard"}},"parent_tool_use_id":"toolu_013pCG5HzjkVj8TNiWWTYHWN","agent_id":"a81e1d68c437c656f","session_id":"22283b8a-aa14-4330-ad07-066ce5e54590","uuid":"d23ebb8e-3c68-4715-b918-bca2345e3792","timestamp":"2026-10-19T08:03:34.151Z","subagent_type":"general-purpose","task_description":"echo probe"}"#;
    const AGENT_RESULT: &str = r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu_01Dw8LGttJfrJob8iY16uats","type":"tool_result","content":"sub-hello","is_error":false}]},"parent_tool_use_id":"toolu_013pCG5HzjkVj8TNiWWTYHWN","agent_id":"a81e1d68c437c656f","session_id":"22283b8a-aa14-4330-ad07-066ce5e54590","uuid":"7a1c44a8-1a29-4069-bfa7-5dad6347eedf","timestamp":"2026-10-19T08:03:34.346Z"}"#;
    const BACKGROUND_UPDATED: &str = r#"{"type":"system","subtype":"task_updated","task_id":"bosu4o3gt","run_id":"0mveywitv-91319226","patch":{"status":"completed","end_time":1792397016352},"uuid":"36d0bfa8-c54d-4bf6-b018-29b60f2d51fa","session_id":"22283b8a-aa14-4330-ad07-066ce5e54590"}"#;
    const BACKGROUND_NOTIFIED: &str = r#"{"type":"system","subtype":"task_notification","task_id":"bosu4o3gt","run_id":"0mveywitv-91319226","tool_use_id":"toolu_01XkpUZCs2Z3bDbyWNyqoLvh","status":"completed","output_file":"/tmp/tasks/bosu4o3gt.output","summary":"Background command \"Run sleep 3 then echo bg-done in background\" completed (exit code 0)","uuid":"42133d2f-4b6d-4c53-a0a4-7a836327ea01","session_id":"22283b8a-aa14-4330-ad07-066ce5e54590"}"#;
    const AGENT_NOTIFIED: &str = r#"{"type":"system","subtype":"task_notification","task_id":"a81e1d68c437c656f","run_id":"0mveywhoo-2be0de1a","tool_use_id":"toolu_013pCG5HzjkVj8TNiWWTYHWN","status":"completed","output_file":"/tmp/tasks/a81e1d68c437c656f.output","summary":"The command printed:\n\n```\nsub-hello\n```","usage":{"total_tokens":30664,"tool_uses":1,"duration_ms":4884},"uuid":"56cac4b7-3266-4b80-867f-43ca90f369e3","session_id":"22283b8a-aa14-4330-ad07-066ce5e54590"}"#;
    const AGENT_DONE: &str = r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu_013pCG5HzjkVj8TNiWWTYHWN","type":"tool_result","content":[{"type":"text","text":"The command printed: sub-hello"}]}]},"parent_tool_use_id":null,"session_id":"22283b8a-aa14-4330-ad07-066ce5e54590","uuid":"711bd81a-6b8e-4b88-a6b5-a39d9af63016","timestamp":"2026-10-19T08:03:36.979Z","tool_use_result":{"status":"completed","agentId":"a81e1d68c437c656f","agentType":"general-purpose"}}"#;
    const RESULT: &str = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":15000,"duration_api_ms":11694,"num_turns":4,"stop_reason":"end_turn","session_id":"22283b8a-aa14-4330-ad07-066ce5e54590","total_cost_usd":0.010916329999999998,"usage":{"input_tokens":6,"cache_creation_input_tokens":27485,"cache_read_input_tokens":82184,"output_tokens":746},"modelUsage":{"claude-haiku-5-5":{"inputTokens":10,"outputTokens":1072,"cacheReadInputTokens":108858,"cacheCreationInputTokens":57835,"webSearchRequests":0,"costUSD":0.010916329999999998,"contextWindow":1000000,"maxOutputTokens":128000}},"permission_denials":[],"subagent_stats":{"spawned":1,"completed":1}}"#;

    const SESSION: &[&str] = &[
        INIT,
        BACKGROUND,
        AGENT,
        AGENT_STARTED,
        BACKGROUND_STARTED,
        BACKGROUND_ACK,
        AGENT_PROGRESS,
        AGENT_CALL,
        AGENT_RESULT,
        BACKGROUND_UPDATED,
        BACKGROUND_NOTIFIED,
        AGENT_NOTIFIED,
        AGENT_DONE,
        RESULT,
    ];

    fn now() -> Timestamp {
        "2026-10-19T09:00:00Z".parse().unwrap()
    }

    fn tracker() -> Tracker {
        let command = ["claude", "-p", "--effort", "high"].map(String::from);
        Tracker::new(launched(
            MemberId::new("claude:liet"),
            &command,
            None,
            Some(41),
            40,
            Some(now()),
        ))
    }

    fn read(tracker: &mut Tracker, lines: &[&str]) -> Vec<DomainEvent> {
        lines
            .iter()
            .flat_map(|line| tracker.line(line, now()))
            .collect()
    }

    fn task<'a>(tracker: &'a Tracker, id: &str) -> &'a Task {
        tracker
            .tasks()
            .find(|t| t.id.to_string() == id)
            .unwrap_or_else(|| panic!("no task {id}"))
    }

    #[test]
    fn the_session_says_its_model_mode_context_and_what_it_spent() {
        let mut tracker = tracker();
        read(&mut tracker, &[INIT, BACKGROUND]);
        let runtime = tracker.runtime();
        assert_eq!(runtime.model.as_deref(), Some("claude-haiku-5-5"));
        assert_eq!(runtime.mode.as_deref(), Some("default"));
        assert_eq!(runtime.effort.as_deref(), Some("high"), "from its command");
        assert_eq!(
            runtime.context,
            Some(ContextUse {
                used: 2 + 21_349 + 11_228,
                window: None
            }),
            "the window is unknown until a result says it"
        );
        assert_eq!(runtime.tokens, None);
        read(&mut tracker, &[RESULT]);
        let runtime = tracker.runtime();
        assert_eq!(
            runtime.context.and_then(|c| c.window),
            Some(1_000_000),
            "the result names the model's window"
        );
        assert_eq!(runtime.tokens.map(|t| t.output), Some(1_072));
        assert_eq!(runtime.cwd, Some(PathBuf::from("/src/ground-control")));
    }

    #[test]
    fn a_subagent_is_counted_and_ends_with_its_call() {
        let mut tracker = tracker();
        read(&mut tracker, &SESSION[..9]);
        let agent = task(&tracker, "toolu_013pCG5HzjkVj8TNiWWTYHWN");
        assert_eq!(
            agent.kind,
            TaskKind::Subagent {
                kind: Some("general-purpose".into())
            }
        );
        assert_eq!(agent.description.as_deref(), Some("echo probe"));
        assert_eq!(agent.state, TaskState::Running);
        assert_eq!(agent.tools, Some(1));
        assert_eq!(agent.last_tool, Some(Tool::new("Bash", "echo sub-hello")));
        assert_eq!(
            agent.started,
            Some("2026-10-19T08:03:31.827Z".parse().unwrap())
        );
        read(&mut tracker, &SESSION[9..]);
        let agent = task(&tracker, "toolu_013pCG5HzjkVj8TNiWWTYHWN");
        assert_eq!(agent.state, TaskState::Done);
        assert_eq!(
            agent.ended,
            Some("2026-10-19T08:03:34.346Z".parse().unwrap())
        );
        assert_eq!(agent.outcome.as_deref(), Some("The command printed:…"));
        assert!(!agent.background);
    }

    #[test]
    fn background_work_runs_past_its_call_until_it_is_notified() {
        let mut tracker = tracker();
        read(&mut tracker, &SESSION[..6]);
        let work = task(&tracker, "toolu_01XkpUZCs2Z3bDbyWNyqoLvh");
        assert_eq!(
            work.kind,
            TaskKind::Command {
                tool: "Bash".into(),
                command: Some("sleep 3; echo bg-done".into())
            }
        );
        assert!(work.background);
        assert_eq!(
            work.state,
            TaskState::Running,
            "its result only says it started"
        );
        read(&mut tracker, &SESSION[6..11]);
        let work = task(&tracker, "toolu_01XkpUZCs2Z3bDbyWNyqoLvh");
        assert_eq!(work.state, TaskState::Done);
        assert_eq!(
            work.ended,
            Timestamp::from_millisecond(1_792_397_016_352).ok()
        );
        assert_eq!(
            work.outcome.as_deref(),
            Some(
                "Background command \"Run sleep 3 then echo bg-done in background\" completed (exit code 0)"
            )
        );
    }

    #[test]
    fn a_subagents_calls_count_once_however_often_they_are_told() {
        let mut tracker = tracker();
        read(
            &mut tracker,
            &[AGENT, AGENT_CALL, AGENT_CALL, AGENT_PROGRESS],
        );
        assert_eq!(
            task(&tracker, "toolu_013pCG5HzjkVj8TNiWWTYHWN").tools,
            Some(1)
        );
    }

    #[test]
    fn only_changes_are_told_each_later_than_the_last() {
        let mut tracker = tracker();
        let first = tracker.first(now());
        assert!(matches!(&first[..], [DomainEvent::RuntimeChanged { .. }]));
        // Facts from one line share a time; each fact about the same
        // thing is later than the one before.
        let mut times: HashMap<String, Vec<Timestamp>> = HashMap::new();
        for event in read(&mut tracker, SESSION) {
            let (key, at) = match event {
                DomainEvent::RuntimeChanged { at, .. } => ("runtime".to_string(), at),
                DomainEvent::TaskChanged { task, at } => (task.id.to_string(), at),
                other => panic!("not a runtime fact: {other:?}"),
            };
            times.entry(key).or_default().push(at);
        }
        assert!(
            times.values().all(|t| t.windows(2).all(|w| w[0] < w[1])),
            "{times:?}"
        );
        assert!(
            read(&mut tracker, &[AGENT_RESULT]).is_empty(),
            "nothing new"
        );
    }

    #[test]
    fn a_history_read_at_once_ends_where_the_session_is() {
        let mut live = tracker();
        let told: Vec<DomainEvent> = live
            .first(now())
            .into_iter()
            .chain(read(&mut live, SESSION))
            .collect();
        let world: gc_domain::World = told.into_iter().collect();
        let liet = MemberId::new("claude:liet");
        let mut tasks: Vec<&Task> = world.tasks(&liet).collect();
        tasks.sort_by_key(|t| t.id.clone());
        let mine: Vec<&Task> = live.tasks().collect();
        assert_eq!(tasks, mine);
        assert_eq!(world.runtime(&liet), Some(live.runtime()));
    }

    #[test]
    fn work_still_running_when_the_session_ends_is_lost() {
        let mut tracker = tracker();
        read(&mut tracker, &[BACKGROUND, BACKGROUND_STARTED, AGENT]);
        let lost = tracker.ended(now());
        assert_eq!(lost.len(), 2);
        assert!(tracker.tasks().all(|t| t.state == TaskState::Lost));
        read(&mut tracker, &[AGENT_DONE]);
        assert_eq!(
            task(&tracker, "toolu_013pCG5HzjkVj8TNiWWTYHWN").state,
            TaskState::Lost
        );
    }

    #[test]
    fn housekeeping_and_unreadable_lines_change_nothing() {
        let mut tracker = tracker();
        tracker.first(now());
        let ambient = r#"{"type":"system","subtype":"task_started","task_id":"w1","task_type":"local_bash","description":"watch","ambient":true,"uuid":"u","session_id":"s"}"#;
        assert!(tracker.line(ambient, now()).is_empty());
        assert!(tracker.line("not json", now()).is_empty());
        assert_eq!(tracker.tasks().count(), 0);
    }

    #[test]
    fn work_started_without_a_call_seen_is_named_by_its_task() {
        let mut tracker = tracker();
        let monitor = r#"{"type":"system","subtype":"task_started","task_id":"m1","tool_use_id":"toolu_m","description":"tail the log","is_backgrounded":true,"task_type":"local_bash","uuid":"u","session_id":"s"}"#;
        read(&mut tracker, &[monitor]);
        let work = task(&tracker, "toolu_m");
        assert_eq!(
            work.kind,
            TaskKind::Command {
                tool: "local_bash".into(),
                command: None
            }
        );
        assert!(work.background);
        assert_eq!(work.description.as_deref(), Some("tail the log"));
    }
}
