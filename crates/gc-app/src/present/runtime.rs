//! The Agents tab's Runtime page: what a project's agents are running,
//! from [`crate::runtime`], as tables the page draws.
//!
//! Each agent is a row with its state, model · mode · effort, context,
//! uptime and process; under it, as a tree, the subagents and background
//! work it started, running ones first, then the latest ended. Then the
//! project's worktrees: branch, issue, how each stands against main,
//! what's changed, and who works in each.
//!
//! What a source can't tell shows as [`UNKNOWN`], never as a zero; a
//! session only its hooks report on says so. A cell that doesn't apply
//! (a subagent's context) is left blank.
//!
//! The selection walks one list, agents and their work then worktrees
//! ([`rows`]), so drawing it, moving it and inspecting it agree.

use std::path::PathBuf;
use std::time::Duration;

use gc_domain::id::{MemberId, ProjectId, ToolCallId};
use gc_domain::member::Presence;
use gc_domain::room::Room;
use gc_domain::runtime::{ContextUse, Known, Task, TaskKind, TaskState};
use gc_domain::signal::{Tone, Value};
use gc_ui::state::presence_word;

use crate::model::{Model, Screen};
use crate::nav::Panel;
use crate::page::{Block, Body, Height, Page};
use crate::runtime::{RuntimeView, SessionRow, WorktreeRow, runtime};

/// What a value no source has told shows as.
pub(crate) const UNKNOWN: &str = "–";

/// One selectable row of the page, by what it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Row {
    /// An agent session.
    Session(MemberId),
    /// A subagent or a background command a session started.
    Task {
        /// The session.
        session: MemberId,
        /// The task.
        task: ToolCallId,
    },
    /// A worktree, by its path.
    Worktree(PathBuf),
}

/// What the open project's agents run, as of the model's now; `None`
/// outside a project's room.
pub(crate) fn view(model: &Model) -> Option<RuntimeView> {
    let Screen::Room(Room::Project(project)) = &model.screen else {
        return None;
    };
    Some(runtime(&model.world, project, model.now))
}

/// Whether `view` has nothing to show: no agents, and no worktree but
/// the main one.
fn quiet(view: &RuntimeView) -> bool {
    view.sessions.is_empty() && view.worktrees.iter().all(|w| w.main)
}

/// The page's rows, in the order drawn: each agent then its work, then
/// the worktrees; none while nothing runs.
pub(crate) fn rows(model: &Model) -> Vec<Row> {
    view(model).map(|view| rows_of(&view)).unwrap_or_default()
}

/// [`rows`] of `view`.
fn rows_of(view: &RuntimeView) -> Vec<Row> {
    if quiet(view) {
        return Vec::new();
    }
    let sessions = view.sessions.iter().flat_map(|session| {
        std::iter::once(Row::Session(session.member.clone())).chain(session.tasks.iter().map(
            |task| Row::Task {
                session: session.member.clone(),
                task: task.id.clone(),
            },
        ))
    });
    let worktrees = view.worktrees.iter().map(|w| Row::Worktree(w.path.clone()));
    sessions.chain(worktrees).collect()
}

/// The Runtime page of `project`: its agents and their work, then its
/// worktrees; or a quiet line saying nothing runs, and how to start an
/// agent.
pub(crate) fn page(model: &Model, project: &ProjectId) -> Page {
    let view = runtime(&model.world, project, model.now);
    let quiet_line = |text: &str| {
        Block::new(Body::Note {
            text: text.into(),
            style: model.theme.text_subtle.into(),
        })
    };
    if quiet(&view) {
        return Page {
            main: vec![quiet_line(
                "nothing runs here · /claude new starts an agent",
            )],
            ..Page::default()
        };
    }
    let focused = model.focus() == Panel::Feed;
    let agents = agent_rows(model, &view);
    let shown = agents.len();
    let mut main = Vec::new();
    if agents.is_empty() {
        main.push(quiet_line("no agents here · /claude new starts one").titled("Agents"));
    } else {
        let mut table = Block::new(Body::Table {
            columns: ["agent", "state", "runs", "context", "up", "process"]
                .map(String::from)
                .to_vec(),
            rows: agents,
            selected: model.selected_row.filter(|row| *row < shown),
            focused,
        })
        .titled("Agents");
        // Its heading and its rows; the worktrees take what is left.
        table.height = Height::Rows(u16::try_from(shown + 1).unwrap_or(u16::MAX));
        main.push(table);
    }
    let worktrees = if view.worktrees.is_empty() {
        // Not read yet, rather than none: there is always the main one.
        quiet_line(&format!("{UNKNOWN} not read yet"))
    } else {
        Block::new(Body::Table {
            columns: ["worktree", "branch", "issue", "main", "changes", "agents"]
                .map(String::from)
                .to_vec(),
            rows: view.worktrees.iter().map(worktree_row).collect(),
            selected: model.selected_row.and_then(|row| row.checked_sub(shown)),
            focused,
        })
    };
    main.push(worktrees.titled("Worktrees"));
    Page {
        main,
        ..Page::default()
    }
}

/// Each agent's row, then its tasks' as a tree under it.
fn agent_rows(model: &Model, view: &RuntimeView) -> Vec<Vec<Value>> {
    view.sessions
        .iter()
        .flat_map(|session| {
            let last = session.tasks.len().saturating_sub(1);
            std::iter::once(session_row(model, session)).chain(
                session
                    .tasks
                    .iter()
                    .enumerate()
                    .map(move |(i, task)| task_row(model, task, i == last)),
            )
        })
        .collect()
}

/// A plain cell.
fn text(text: impl Into<String>) -> Value {
    Value::Text(text.into())
}

/// A cell marked by its tone.
fn status(tone: Tone, text: impl Into<String>) -> Value {
    Value::Status {
        tone,
        text: text.into(),
    }
}

/// `session`'s row: name, presence, model · mode · effort, context,
/// uptime, and its process, with how much its source can tell when not
/// all.
fn session_row(model: &Model, session: &SessionRow) -> Vec<Value> {
    let presence = model
        .world
        .member(&session.member)
        .and_then(|m| m.agent())
        .map(|a| a.presence.clone());
    let state = match &presence {
        Some(presence) => status(presence_tone(presence), presence_word(presence)),
        None => text(UNKNOWN),
    };
    let process = {
        let pid = session.pid.map(|pid| format!("pid {pid}"));
        let under = (session.processes > 0).then(|| {
            format!(
                "{} · {} cpu",
                processes(session.processes),
                cpu(session.cpu)
            )
        });
        let parts: Vec<String> = pid.into_iter().chain(under).collect();
        let told = (!parts.is_empty()).then(|| parts.join(" · "));
        // Said quietly where the process goes, which a session nobody
        // holds rarely fills.
        let marker = match session.known {
            Known::Full => None,
            Known::Partial => Some("partial: from hooks"),
            Known::Unknown => Some("nothing reports on it"),
        };
        match (told, marker) {
            (told, None) => text(told.unwrap_or_else(|| UNKNOWN.into())),
            (Some(told), Some(marker)) => status(Tone::Quiet, format!("{told} · {marker}")),
            (None, Some(marker)) => status(Tone::Quiet, marker),
        }
    };
    vec![
        text(session.name.clone()),
        state,
        text(runs(
            session.model.as_deref(),
            session.mode.as_deref(),
            session.effort.as_deref(),
        )),
        text(context(session.context)),
        text(session.uptime.map_or_else(|| UNKNOWN.into(), span)),
        process,
    ]
}

/// A task's row, under its session: what it is, how it stands, what it
/// is for, how long it ran, and its tools or the tool running it.
fn task_row(model: &Model, task: &Task, last: bool) -> Vec<Value> {
    let branch = if last { "└" } else { "├" };
    let (what, doing, detail) = match &task.kind {
        TaskKind::Subagent { .. } => (
            "subagent",
            task.description.clone(),
            task.tools.map_or_else(|| UNKNOWN.into(), tools),
        ),
        TaskKind::Command { tool, command } => (
            "bg",
            command.clone().or_else(|| task.description.clone()),
            tool.clone(),
        ),
    };
    vec![
        text(format!("{branch} {what}")),
        task_state(task.state),
        text(doing.unwrap_or_else(|| UNKNOWN.into())),
        text(""),
        text(ran(task, model.now).map_or_else(|| UNKNOWN.into(), span)),
        text(detail),
    ]
}

/// A worktree's row: its folder, branch, issue, how it stands against
/// main, what's changed in it, and who works in it.
fn worktree_row(worktree: &WorktreeRow) -> Vec<Value> {
    let name = worktree.path.file_name().map_or_else(
        || worktree.path.display().to_string(),
        |n| n.to_string_lossy().into(),
    );
    let against = match (worktree.main, worktree.against_main) {
        (true, _) => String::new(),
        (false, None) => UNKNOWN.into(),
        (false, Some(d)) => format!("+{} −{}", d.ahead, d.behind),
    };
    let changes = match worktree.dirty {
        None => text(UNKNOWN),
        Some(0) => status(Tone::Good, "clean"),
        Some(n) => status(Tone::Busy, format!("{n} changed")),
    };
    vec![
        text(name),
        text(worktree.branch.clone().unwrap_or_else(|| "detached".into())),
        text(worktree.issue.clone().unwrap_or_default()),
        text(against),
        changes,
        text(worktree.agents.join(", ")),
    ]
}

/// How a presence's state is marked.
fn presence_tone(presence: &Presence) -> Tone {
    match presence {
        Presence::Working | Presence::Typing | Presence::Running(_) | Presence::Waiting => {
            Tone::Busy
        }
        Presence::Done => Tone::Good,
        Presence::Idle | Presence::Gone => Tone::Quiet,
    }
}

/// How a task stands, marked by its tone.
pub(crate) fn task_state(state: TaskState) -> Value {
    match state {
        TaskState::Running => status(Tone::Busy, "running"),
        TaskState::Done => status(Tone::Good, "done"),
        TaskState::Failed => status(Tone::Bad, "failed"),
        TaskState::Stopped => status(Tone::Quiet, "stopped"),
        TaskState::Lost => status(Tone::Quiet, "lost"),
    }
}

/// Model · mode · effort: the first two [`UNKNOWN`] when not told, the
/// effort left out when not set. A model's `claude-` goes.
pub(crate) fn runs(model: Option<&str>, mode: Option<&str>, effort: Option<&str>) -> String {
    let model = model.map(|m| m.strip_prefix("claude-").unwrap_or(m));
    [model.unwrap_or(UNKNOWN), mode.unwrap_or(UNKNOWN)]
        .into_iter()
        .chain(effort)
        .collect::<Vec<_>>()
        .join(" · ")
}

/// How full a context is: its share of the window, or while the window
/// isn't told, the tokens in it.
pub(crate) fn context(context: Option<ContextUse>) -> String {
    match context {
        None => UNKNOWN.into(),
        Some(c) => c.percent().map_or_else(
            || format!("{} tokens", thousands(c.used)),
            |p| format!("{p}%"),
        ),
    }
}

/// `n` tokens, short: `840`, `12k`, `1.2M`.
pub(crate) fn thousands(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{}k", n / 1_000),
        _ => format!("{}.{}M", n / 1_000_000, n % 1_000_000 / 100_000),
    }
}

/// How long `task` ran: until now while it runs, else until it ended;
/// `None` when its start isn't told.
pub(crate) fn ran(task: &Task, now: jiff::Timestamp) -> Option<Duration> {
    let until = if task.state.running() {
        now
    } else {
        task.ended?
    };
    Duration::try_from(until.duration_since(task.started?)).ok()
}

/// A duration in its two largest units: `45s`, `14m`, `1h12m`, `2d3h`.
pub(crate) fn span(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..60 => format!("{s}s"),
        60..3_600 => format!("{}m", s / 60),
        3_600..86_400 => format!("{}h{:02}m", s / 3_600, s % 3_600 / 60),
        _ => format!("{}d{}h", s / 86_400, s % 86_400 / 3_600),
    }
}

/// CPU in tenths of a percent, as a percentage: `12.3%`.
pub(crate) fn cpu(tenths: u32) -> String {
    format!("{}.{}%", tenths / 10, tenths % 10)
}

/// `n` processes.
fn processes(n: usize) -> String {
    if n == 1 {
        "1 proc".into()
    } else {
        format!("{n} procs")
    }
}

/// `n` tool calls.
fn tools(n: u32) -> String {
    if n == 1 {
        "1 tool".into()
    } else {
        format!("{n} tools")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_show_their_two_largest_units() {
        let s = |n| span(Duration::from_secs(n));
        assert_eq!(
            [s(45), s(14 * 60 + 5), s(4_320), s(2 * 86_400 + 3 * 3_600)],
            ["45s", "14m", "1h12m", "2d3h"]
        );
    }

    #[test]
    fn what_isnt_told_shows_as_unknown_not_zero() {
        assert_eq!(runs(None, Some("auto"), None), "– · auto");
        assert_eq!(
            runs(Some("claude-opus-5-5"), Some("plan"), Some("high")),
            "opus-5-5 · plan · high"
        );
        assert_eq!(context(None), "–");
        let used = |window| {
            Some(ContextUse {
                used: 124_000,
                window,
            })
        };
        assert_eq!(context(used(Some(200_000))), "62%");
        assert_eq!(context(used(None)), "124k tokens");
    }

    #[test]
    fn cpu_and_tokens_read_short() {
        assert_eq!([cpu(1007), cpu(3)], ["100.7%", "0.3%"]);
        assert_eq!(
            [thousands(840), thousands(12_400), thousands(1_250_000)],
            ["840", "12k", "1.2M"]
        );
    }
}
