//! What the inspector shows of a selection ([`crate::inspector`]), as
//! blocks for [`crate::page`] to lay out, beside the page or over it:
//!
//! - an agent: what it is, where it runs, what it is doing, and the
//!   actions its connector offers on it, with their keys;
//! - a tool call: who ran it and how it went, the whole of what it ran,
//!   and the end of what came out;
//! - a permission request: who asks, the whole of what for, and the keys
//!   that answer it;
//! - a row of a connector's table: its cells, under their headings;
//! - on the Runtime page, an agent: its whole runtime and the tree of
//!   processes under it; a subagent or a background command: what it is
//!   for, how it went, and a command whole; a worktree: where it is, its
//!   branch, HEAD, how it stands, and who works in it.
//!
//! Only what the world knows is shown: what it doesn't know yet (an
//! agent's session, mode or model) isn't guessed. Anything else selected,
//! such as a chat message, has no details.

use gc_domain::id::{MemberId, MessageId, PageId, ToolCallId};
use gc_domain::member::{AgentRole, MemberKind, Provider};
use gc_domain::message::{Content, Message, PermissionRequest, PermissionState, ToolCall};
use gc_domain::signal::{Tone, Value};
use gc_ui::pairs::Pair;
use gc_ui::state::{StateRow, StateValue};

use crate::inspector::Selected;
use crate::model::Model;
use crate::nav::Intent;
use crate::page::{Block, Body};
use crate::present::runtime::{self as shown, Row, UNKNOWN};

/// A selection's details: a title, then blocks, the first untitled for
/// the title to go above it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Details {
    /// What it is, such as an agent's name or a tool's.
    pub(crate) title: String,
    /// What there is to know about it, top to bottom.
    pub(crate) blocks: Vec<Block>,
}

/// Where the details show, which changes what fits and which keys work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// Beside the page, where the page's keys act.
    Beside,
    /// Over the page, where the inspector's own keys act; a long output
    /// is scrolled `scroll` lines up from its end.
    Over {
        /// How far up.
        scroll: usize,
    },
}

/// The most rows a command takes beside the page, so its output shows
/// too; over the page there is room for more.
const COMMAND_BESIDE: u16 = 6;
const COMMAND_OVER: u16 = 12;

/// The details of `selected` shown at `place`, if it has any.
pub(crate) fn details(model: &Model, selected: &Selected, place: Place) -> Option<Details> {
    match selected {
        Selected::Member(member) => agent(model, member),
        Selected::Message(message) => message_details(model, message, place),
        Selected::Row { page, row } => table_row(model, page, *row),
        Selected::Runtime(row) => runtime_row(model, row, place),
    }
}

/// A labelled text.
fn text(label: &str, text: impl Into<String>) -> StateRow {
    StateRow {
        label: label.into(),
        value: StateValue::Text(text.into()),
    }
}

/// A labelled status, marked by its tone.
fn status(label: &str, tone: Tone, text: &str) -> StateRow {
    StateRow {
        label: label.into(),
        value: StateValue::Signal(Value::Status {
            tone,
            text: text.into(),
        }),
    }
}

/// The program a provider's agents run.
fn program(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Claude Code",
        Provider::Gemini => "Gemini CLI",
        Provider::Pi => "Pi",
        Provider::Agy => "Antigravity",
    }
}

/// Agent `id`: its role, machine, presence, program and projects, and the
/// actions its connector offers on it; `None` for a person.
fn agent(model: &Model, id: &MemberId) -> Option<Details> {
    let member = model.world.member(id)?;
    let MemberKind::Agent(agent) = &member.kind else {
        return None;
    };
    let role = match agent.role {
        AgentRole::Coordinator => "coordinator",
        AgentRole::HostAgent => "host agent",
        AgentRole::Worker => "worker",
    };
    let mut rows = vec![
        text("role", role),
        text("host", agent.host.to_string()),
        StateRow {
            label: "doing".into(),
            value: StateValue::Presence(agent.presence.clone()),
        },
    ];
    if let Some(provider) = agent.provider {
        rows.push(text("runs", program(provider)));
    }
    let projects: Vec<String> = model
        .world
        .projects()
        .filter(|p| model.world.members_of(&p.id).any(|m| m.id == *id))
        .map(|p| p.id.to_string())
        .collect();
    if !projects.is_empty() {
        rows.push(text("in", projects.join(", ")));
    }
    let mut blocks = vec![Block::new(Body::Fields(rows))];
    // Its connector's, as the buttons beside a connector's pages look;
    // they run by their keys, from the members list.
    let actions: Vec<_> = model
        .plugged
        .iter()
        .filter(|plug| {
            agent.provider.is_some() && Provider::from_agent(&plug.name) == agent.provider
        })
        .flat_map(|plug| plug.agent_actions.iter().cloned())
        .collect();
    let buttons = super::pages::buttons_of(model, &actions, None);
    if !buttons.is_empty() {
        blocks.push(Block::new(Body::Buttons(buttons)).titled("Actions"));
    }
    Some(Details {
        title: member.name.clone(),
        blocks,
    })
}

/// Message `id`'s details: a tool call's or a permission request's.
fn message_details(model: &Model, id: &MessageId, place: Place) -> Option<Details> {
    let message = model.world.all_messages().find(|m| m.id == *id)?;
    match &message.content {
        Content::Tool(call) => Some(tool_call(model, message, call, place)),
        Content::Permission(request) => Some(permission(model, message, request, place)),
        Content::Chat(_) | Content::Event(_) => None,
    }
}

/// `text` as it is, up to the rows that fit at `place`.
fn verbatim(model: &Model, text: &str, place: Place) -> Block {
    let most = match place {
        Place::Beside => COMMAND_BESIDE,
        Place::Over { .. } => COMMAND_OVER,
    };
    Block::new(Body::Verbatim {
        text: text.into(),
        style: model.theme.text.into(),
        tail: None,
    })
    .up_to(most)
}

/// Tool call `call`, posted as `message`: who ran it, when and how it
/// went, the whole of what it ran, and the end of what came out.
fn tool_call(model: &Model, message: &Message, call: &ToolCall, place: Place) -> Details {
    let state = match &call.output {
        None => status("state", Tone::Busy, "no output yet"),
        Some(output) if output.error => status("state", Tone::Bad, "failed"),
        Some(_) => status("state", Tone::Good, "done"),
    };
    let rows = vec![
        text("by", super::author(&model.world, &call.from).name),
        text("when", super::ago(model.now, message.at)),
        state,
    ];
    let input = if call.tool == "Bash" {
        "Command"
    } else {
        "Input"
    };
    let mut blocks = vec![
        Block::new(Body::Fields(rows)),
        verbatim(model, &call.input, place).titled(input),
    ];
    if let Some(output) = &call.output {
        let scroll = match place {
            Place::Beside => 0,
            Place::Over { scroll } => scroll,
        };
        let title = if output.cut {
            "Output, its end"
        } else {
            "Output"
        };
        let text = if output.text.is_empty() {
            "(nothing)".to_string()
        } else {
            output.text.clone()
        };
        blocks.push(
            Block::new(Body::Verbatim {
                text,
                style: model.theme.text.into(),
                tail: Some(scroll),
            })
            .titled(title)
            .fill(),
        );
    }
    Details {
        title: call.tool.clone(),
        blocks,
    }
}

/// Permission request `request`, posted as `message`: who asks, for which
/// tool, where and how it stands, the whole of what it asks, and, while it
/// waits, the keys that answer it where it is shown.
fn permission(
    model: &Model,
    message: &Message,
    request: &PermissionRequest,
    place: Place,
) -> Details {
    let state = match request.state {
        PermissionState::Pending => status("state", Tone::Busy, "waiting for you"),
        PermissionState::Approved => status("state", Tone::Good, "approved"),
        PermissionState::Denied => status("state", Tone::Bad, "denied"),
        PermissionState::Withdrawn => status("state", Tone::Quiet, "answered elsewhere"),
    };
    let rows = vec![
        text("from", super::author(&model.world, &request.from).name),
        text("tool", request.tool.clone()),
        text("in", super::label(&model.world, &message.about, &model.me)),
        text("when", super::ago(model.now, message.at)),
        state,
    ];
    let mut blocks = vec![
        Block::new(Body::Fields(rows)),
        verbatim(model, &request.summary, place).titled("Asks for"),
    ];
    if request.state == PermissionState::Pending {
        blocks.push(Block::new(Body::Pairs(answers(model, place))).titled("Answer"));
    }
    Details {
        title: format!("{} asks", request.tool),
        blocks,
    }
}

/// The keys that answer a request at `place`: over the page, its own, as
/// the request's popup has them; beside it, the page's.
fn answers(model: &Model, place: Place) -> Vec<Pair> {
    let pair = |key: &str, value: &str| Pair {
        key: key.into(),
        value: value.into(),
    };
    match place {
        Place::Over { .. } => vec![
            pair("y", "yes"),
            pair("a", "always: don't ask again"),
            pair("n", "no"),
            pair("esc", "later"),
        ],
        Place::Beside => {
            let keymap = model.registry.keymap();
            [
                (Intent::Approve, "yes"),
                (Intent::Deny, "no"),
                (Intent::Inspect, "open: yes, always or no"),
            ]
            .into_iter()
            .filter_map(|(intent, what)| Some(pair(&keymap.keys_for(&intent.action())?, what)))
            .collect()
        }
    }
}

/// Row `row` of the first table on `page`, the page shown: its cells as
/// labelled values, under their headings.
fn table_row(model: &Model, page: &PageId, row: usize) -> Option<Details> {
    if model.page() != Some(page) {
        return None;
    }
    let (columns, rows) = super::table(model)?;
    let cells = rows.get(row)?;
    let fields = columns
        .iter()
        .zip(cells)
        .map(|(column, value)| StateRow {
            label: column.clone(),
            value: StateValue::Signal(value.clone()),
        })
        .collect();
    let label = super::pages(model)
        .and_then(|(pages, current)| pages.get(current).map(|p| p.label.clone()))
        .unwrap_or_else(|| page.to_string());
    Some(Details {
        title: format!("{label} · {} of {}", row + 1, rows.len()),
        blocks: vec![Block::new(Body::Fields(fields))],
    })
}

/// A row of the Runtime page: an agent, a task or a worktree.
fn runtime_row(model: &Model, row: &Row, place: Place) -> Option<Details> {
    match row {
        Row::Session(member) => session_details(model, member),
        Row::Task { session, task } => task_details(model, session, task, place),
        Row::Worktree(path) => worktree(model, path),
    }
}

/// `value`, or [`UNKNOWN`] when it isn't told.
fn told(value: Option<impl Into<String>>) -> String {
    value.map_or_else(|| UNKNOWN.to_string(), Into::into)
}

/// Agent session `member`: how much is known of it, all of its runtime,
/// and the processes under it, as a tree.
fn session_details(model: &Model, member: &MemberId) -> Option<Details> {
    let project = model.project_in_play()?;
    let view = shown::view(model)?;
    let row = view.sessions.into_iter().find(|s| s.member == *member)?;
    let world = &model.world;
    let runtime = world.runtime(member);
    let known = match row.known {
        gc_domain::runtime::Known::Full => "all: its own stream",
        gc_domain::runtime::Known::Partial => "partial: from hooks",
        gc_domain::runtime::Known::Unknown => "nothing reports on it",
    };
    let mut rows = Vec::new();
    if let Some(agent) = world.member(member).and_then(|m| m.agent()) {
        rows.push(StateRow {
            label: "doing".into(),
            value: StateValue::Presence(agent.presence.clone()),
        });
    }
    let full = row.known == gc_domain::runtime::Known::Full;
    let effort = match (&row.effort, full) {
        (Some(effort), _) => effort.clone(),
        (None, true) => "not set".into(),
        (None, false) => UNKNOWN.into(),
    };
    let context = row.context.map_or_else(
        || UNKNOWN.to_string(),
        |c| match c.window {
            Some(window) if c.percent().is_some() => format!(
                "{} · {} of {}",
                shown::context(Some(c)),
                shown::thousands(c.used),
                shown::thousands(window)
            ),
            _ => shown::context(Some(c)),
        },
    );
    let tokens = row.tokens.map(|t| {
        format!(
            "{} · in {} · out {} · cache read {} · written {}",
            shown::thousands(t.total()),
            shown::thousands(t.input),
            shown::thousands(t.output),
            shown::thousands(t.cache_read),
            shown::thousands(t.cache_write)
        )
    });
    let count = |n: Option<usize>| told(n.map(|n| format!("{n} running")));
    rows.extend([
        text("known", known),
        text("model", told(row.model.clone())),
        text("mode", told(row.mode.clone())),
        text("effort", effort),
        text("context", context),
        text("tokens", told(tokens)),
        text("up", told(row.uptime.map(shown::span))),
        text("pid", told(row.pid.map(|p| p.to_string()))),
    ]);
    if let Some(holder) = runtime.and_then(|r| r.holder) {
        rows.push(text("held by", holder.to_string()));
    }
    let home = model.home.as_deref();
    rows.extend([
        text(
            "in",
            told(
                runtime
                    .and_then(|r| r.cwd.as_deref())
                    .map(|p| super::shown_path(p, home)),
            ),
        ),
        text("subagents", count(row.subagents)),
        text("background", count(row.background)),
    ]);
    if let Some(worktree) = row
        .worktree
        .as_deref()
        .and_then(|p| world.worktree_at(&project, p))
        .filter(|w| !w.main)
    {
        rows.push(text("worktree", told(worktree.branch.clone())));
    }
    let mut blocks = vec![Block::new(Body::Fields(rows))];
    let processes = world.processes(member);
    let tree = if processes.is_empty() {
        format!("{UNKNOWN} none seen")
    } else {
        processes
            .iter()
            .map(|p| {
                let indent = "  ".repeat(usize::try_from(p.depth).unwrap_or(0));
                let memory = p.memory.map_or_else(
                    || "memory unavailable".to_string(),
                    |kib| format!("{} MiB", kib / 1024),
                );
                format!(
                    "{indent}{} · {} cpu · {} · {memory}\n{indent}  {}",
                    p.pid,
                    shown::cpu(p.cpu),
                    shown::span(p.elapsed(model.now)),
                    p.command
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    blocks.push(
        Block::new(Body::Verbatim {
            text: tree,
            style: model.theme.text.into(),
            tail: None,
        })
        .titled("Processes")
        .fill(),
    );
    Some(Details {
        title: row.name,
        blocks,
    })
}

/// Task `id` of `session`: what it is and is for, how it stands and
/// ended, its tools, and a command whole.
fn task_details(
    model: &Model,
    session: &MemberId,
    id: &ToolCallId,
    place: Place,
) -> Option<Details> {
    use gc_domain::runtime::TaskKind;
    let world = &model.world;
    let task = world.tasks(session).find(|t| t.id == *id)?;
    let by = super::author(world, session).name;
    let (title, kind) = match &task.kind {
        TaskKind::Subagent { kind } => (
            "Subagent".to_string(),
            kind.as_deref().map_or_else(
                || "subagent".to_string(),
                |kind| format!("subagent · {kind}"),
            ),
        ),
        TaskKind::Command { tool, .. } => (
            format!("{tool} in the background"),
            format!("background command · {tool}"),
        ),
    };
    let mut rows = vec![
        text("is", kind),
        StateRow {
            label: "state".into(),
            value: StateValue::Signal(shown::task_state(task.state)),
        },
        text("by", by),
        text("for", told(task.description.clone())),
        text(
            "started",
            told(task.started.map(|at| super::ago(model.now, at))),
        ),
        text("ran", told(shown::ran(task, model.now).map(shown::span))),
    ];
    if let TaskKind::Subagent { .. } = task.kind {
        rows.push(text("tools", told(task.tools.map(|n| n.to_string()))));
        let last = task.last_tool.as_ref().map(|tool| {
            if tool.summary.is_empty() {
                tool.name.clone()
            } else {
                format!("{} · {}", tool.name, tool.summary)
            }
        });
        rows.push(text("last tool", told(last)));
    }
    let outcome = match (&task.outcome, task.state.running()) {
        (Some(outcome), _) => outcome.clone(),
        (None, true) => "still running".into(),
        (None, false) => UNKNOWN.into(),
    };
    rows.push(text("outcome", outcome));
    let mut blocks = vec![Block::new(Body::Fields(rows))];
    if let TaskKind::Command {
        command: Some(command),
        ..
    } = &task.kind
    {
        blocks.push(verbatim(model, command, place).titled("Command"));
    }
    Some(Details { title, blocks })
}

/// The worktree at `path`: where it is, its branch and HEAD, how it
/// stands against main, what's changed, and who works in it.
fn worktree(model: &Model, path: &std::path::Path) -> Option<Details> {
    let project = model.project_in_play()?;
    let worktree = model
        .world
        .worktrees(&project)
        .iter()
        .find(|w| w.path == path)?;
    let row = shown::view(model)?
        .worktrees
        .into_iter()
        .find(|w| w.path == path)?;
    let against = match (worktree.main, worktree.against_main) {
        (true, _) => "is main".to_string(),
        (false, None) => UNKNOWN.into(),
        (false, Some(d)) => format!("{} ahead · {} behind", d.ahead, d.behind),
    };
    let changes = match worktree.dirty {
        None => UNKNOWN.to_string(),
        Some(0) => "clean".into(),
        Some(n) => format!("{n} files"),
    };
    let agents = if row.agents.is_empty() {
        "none".to_string()
    } else {
        row.agents.join(", ")
    };
    let rows = vec![
        text("path", super::shown_path(path, model.home.as_deref())),
        text(
            "branch",
            worktree.branch.clone().unwrap_or_else(|| "detached".into()),
        ),
        text("HEAD", worktree.head.clone()),
        text(
            "issue",
            worktree.issue.clone().unwrap_or_else(|| "none".into()),
        ),
        text("main", against),
        text("changes", changes),
        text("agents", agents),
    ];
    let title = path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into(),
    );
    Some(Details {
        title,
        blocks: vec![Block::new(Body::Fields(rows))],
    })
}

#[cfg(test)]
mod tests {
    use gc_domain::DomainEvent;
    use gc_domain::action::{ActionSpec, Scope};
    use gc_domain::id::{ActionId, HostId, PermissionId, ProjectId, ToolCallId};
    use gc_domain::member::{Agent, Member, Presence};
    use gc_domain::message::{About, Chat, Decision, ToolOutput};
    use gc_domain::plug::Plug;
    use gc_ui::Theme;
    use jiff::Timestamp;

    use super::*;
    use crate::update::{Msg, update};

    fn now() -> Timestamp {
        "2026-10-16T12:00:00Z".parse().unwrap()
    }

    /// A model knowing Liet (a Claude agent) and Pedro, with Claude's
    /// actions plugged, two of them on agents.
    fn model() -> Model {
        let mut model = Model::new(Theme::default(), "0", MemberId::new("pedro"), now());
        let agent = Member {
            id: MemberId::new("liet"),
            name: "Liet".into(),
            kind: MemberKind::Agent(Agent {
                host: HostId::new("arrakis"),
                role: AgentRole::HostAgent,
                presence: Presence::Idle,
                provider: Some(Provider::Claude),
            }),
        };
        let human = Member {
            id: MemberId::new("pedro"),
            name: "Pedro".into(),
            kind: MemberKind::Human {
                handle: "pplanel".into(),
            },
        };
        for member in [agent, human] {
            let event = DomainEvent::MemberUpserted { member, at: now() };
            update(&mut model, Msg::Domain(event));
        }
        let spec = |id: &str, keys: &str| ActionSpec {
            id: ActionId::new(id),
            summary: id.into(),
            scope: Scope::Project,
            command: None,
            keys: Some(keys.into()),
            form: None,
            icon: None,
            primary: false,
        };
        model.plug(Plug {
            name: "claude".into(),
            actions: vec![spec("claude.new", "g a c"), spec("claude.stop", "g a x")],
            agent_actions: vec![ActionId::new("claude.stop")],
            ..Plug::default()
        });
        model
    }

    fn post(model: &mut Model, id: u64, content: Content) -> Selected {
        let message = Message {
            id: MessageId::new(id),
            at: now(),
            about: About::Project(ProjectId::new("ground-control")),
            content,
        };
        update(model, Msg::Domain(DomainEvent::Posted(message)));
        Selected::Message(MessageId::new(id))
    }

    /// The labels of the first block's fields, and the other blocks'
    /// titles.
    fn shape(details: &Details) -> (Vec<String>, Vec<Option<String>>) {
        let labels = match &details.blocks[0].body {
            Body::Fields(rows) => rows.iter().map(|r| r.label.clone()).collect(),
            other => panic!("fields first, not {other:?}"),
        };
        let titles = details.blocks[1..]
            .iter()
            .map(|b| b.title.clone())
            .collect();
        (labels, titles)
    }

    #[test]
    fn an_agent_shows_what_it_is_and_only_its_actions_on_agents() {
        let m = model();
        let details = details(&m, &Selected::Member(MemberId::new("liet")), Place::Beside)
            .expect("an agent has details");
        assert_eq!(details.title, "Liet");
        assert_eq!(
            shape(&details),
            (
                ["role", "host", "doing", "runs"].map(String::from).to_vec(),
                vec![Some("Actions".into())]
            )
        );
        let Body::Buttons(buttons) = &details.blocks[1].body else {
            panic!("its actions as buttons");
        };
        let keys: Vec<_> = buttons.iter().map(|b| b.key.clone()).collect();
        assert_eq!(keys, [Some("gax".into())], "not claude.new");
        let pedro = Selected::Member(MemberId::new("pedro"));
        assert_eq!(details_of(&m, &pedro), None, "a person has none");
    }

    fn details_of(m: &Model, selected: &Selected) -> Option<Details> {
        details(m, selected, Place::Beside)
    }

    #[test]
    fn a_tool_call_shows_its_input_whole_and_its_output_once_it_ends() {
        let mut m = model();
        let call = ToolCall {
            id: ToolCallId::new("t1"),
            from: MemberId::new("liet"),
            tool: "Bash".into(),
            input: "cargo test \\\n  --workspace".into(),
            output: None,
        };
        let selected = post(&mut m, 1, Content::Tool(call));
        let running = details_of(&m, &selected).expect("details");
        assert_eq!(running.title, "Bash");
        assert_eq!(
            shape(&running),
            (
                ["by", "when", "state"].map(String::from).to_vec(),
                vec![Some("Command".into())]
            ),
            "no output yet"
        );
        assert!(matches!(&running.blocks[1].body,
            Body::Verbatim { text, tail: None, .. } if text == "cargo test \\\n  --workspace"));
        let output = ToolOutput::new("ok", false);
        let event = DomainEvent::ToolFinished {
            call: ToolCallId::new("t1"),
            output,
        };
        update(&mut m, Msg::Domain(event));
        let over = details(&m, &selected, Place::Over { scroll: 3 }).expect("details");
        assert!(matches!(&over.blocks[2].body,
            Body::Verbatim { text, tail: Some(3), .. } if text == "ok"));
    }

    #[test]
    fn a_request_shows_the_keys_that_answer_it_where_it_is_shown() {
        let mut m = model();
        let request = PermissionRequest {
            id: PermissionId::new(7u64),
            from: MemberId::new("liet"),
            tool: "Bash".into(),
            summary: "rm -rf target".into(),
            state: PermissionState::Pending,
        };
        let selected = post(&mut m, 1, Content::Permission(request));
        let keys = |place| {
            let details = details(&m, &selected, place).expect("details");
            match &details.blocks.last().expect("blocks").body {
                Body::Pairs(pairs) => pairs.iter().map(|p| p.key.clone()).collect::<Vec<_>>(),
                other => panic!("keys last, not {other:?}"),
            }
        };
        assert_eq!(keys(Place::Beside), ["a", "d", "o"], "the page's keys");
        assert_eq!(
            keys(Place::Over { scroll: 0 }),
            ["y", "a", "n", "esc"],
            "the popup's"
        );
        update(
            &mut m,
            Msg::Domain(DomainEvent::PermissionResolved {
                permission: PermissionId::new(7u64),
                decision: Decision::Deny,
            }),
        );
        let decided = details_of(&m, &selected).expect("details");
        assert_eq!(decided.blocks.len(), 2, "nothing to answer anymore");
    }

    #[test]
    fn a_chat_message_has_no_details() {
        let mut m = model();
        let chat = Content::Chat(Chat {
            from: MemberId::new("liet"),
            text: "hi".into(),
            mentions: vec![],
        });
        let selected = post(&mut m, 1, chat);
        assert_eq!(details_of(&m, &selected), None);
    }
}
