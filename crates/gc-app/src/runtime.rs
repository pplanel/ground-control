//! What a project's agents are running, gathered for a screen: each
//! session's runtime, subagents, background work and processes, and the
//! project's worktrees with who works in each.
//!
//! Nothing here draws. Counts a source can't know stay `None`, so a
//! screen says "unknown" instead of showing a zero: a session in its own
//! terminal tells its subagents through hooks, but not its background
//! work; one nobody reports on tells neither.

use std::path::PathBuf;
use std::time::Duration;

use gc_domain::World;
use gc_domain::id::{MemberId, ProjectId};
use gc_domain::project::Divergence;
use gc_domain::runtime::{ContextUse, Known, Task, TaskKind, Tokens};
use jiff::Timestamp;

/// A project's agents at work, and its worktrees.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RuntimeView {
    /// The agents here, by name.
    pub sessions: Vec<SessionRow>,
    /// Its worktrees, the main one first.
    pub worktrees: Vec<WorktreeRow>,
}

/// One agent session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRow {
    /// The agent.
    pub member: MemberId,
    /// How it's shown.
    pub name: String,
    /// How much is known about it.
    pub known: Known,
    /// Its model, if told.
    pub model: Option<String>,
    /// Its permission mode, if told.
    pub mode: Option<String>,
    /// Its effort, if set.
    pub effort: Option<String>,
    /// How full its context is, if told.
    pub context: Option<ContextUse>,
    /// What it has spent, if told.
    pub tokens: Option<Tokens>,
    /// How long it has run, if its start is known.
    pub uptime: Option<Duration>,
    /// Its own process, if told.
    pub pid: Option<u32>,
    /// Subagents running; `None` when nothing tells them.
    pub subagents: Option<usize>,
    /// Background commands running; `None` unless the session is held.
    pub background: Option<usize>,
    /// Its tasks, running ones first, then the latest ended.
    pub tasks: Vec<Task>,
    /// How many processes run under it, its own included.
    pub processes: usize,
    /// The CPU they use together, in tenths of a percent.
    pub cpu: u32,
    /// The worktree it works in, if known.
    pub worktree: Option<PathBuf>,
}

/// One worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeRow {
    /// Where it is.
    pub path: PathBuf,
    /// Its branch; `None` when detached.
    pub branch: Option<String>,
    /// The issue its branch names, such as `HGR-263`.
    pub issue: Option<String>,
    /// Whether it is the main working copy.
    pub main: bool,
    /// Ahead of and behind the main branch, when told.
    pub against_main: Option<Divergence>,
    /// Files changed in it, when git could read it.
    pub dirty: Option<u32>,
    /// The agents working in it, by name.
    pub agents: Vec<String>,
}

/// What `project`'s agents are running, as of `now`.
pub fn runtime(world: &World, project: &ProjectId, now: Timestamp) -> RuntimeView {
    let mut sessions: Vec<SessionRow> = world
        .members_of(project)
        .filter(|m| m.agent().is_some() && m.here())
        .map(|member| session(world, project, &member.id, &member.name, now))
        .collect();
    sessions.sort_by(|a, b| a.name.cmp(&b.name));
    let worktrees = world
        .worktrees(project)
        .iter()
        .map(|worktree| {
            let mut agents: Vec<String> = world
                .working_in(project, worktree)
                .filter_map(|r| world.member(&r.member).map(|m| m.name.clone()))
                .collect();
            agents.sort();
            WorktreeRow {
                path: worktree.path.clone(),
                branch: worktree.branch.clone(),
                issue: worktree.issue.clone(),
                main: worktree.main,
                against_main: worktree.against_main,
                dirty: worktree.dirty,
                agents,
            }
        })
        .collect();
    RuntimeView {
        sessions,
        worktrees,
    }
}

/// How many recent ended tasks a session shows.
const ENDED: usize = 5;

/// Session `member`, shown as `name`, in `project`.
fn session(
    world: &World,
    project: &ProjectId,
    member: &MemberId,
    name: &str,
    now: Timestamp,
) -> SessionRow {
    let known = world.known(member);
    let runtime = world.runtime(member);
    let mut tasks: Vec<Task> = world.tasks(member).cloned().collect();
    let running = |subagent: bool| {
        tasks
            .iter()
            .filter(|t| t.state.running())
            .filter(|t| matches!(t.kind, TaskKind::Subagent { .. }) == subagent)
            .count()
    };
    let subagents = (known >= Known::Partial).then(|| running(true));
    let background = (known == Known::Full).then(|| running(false));
    // Running first, by start; then the latest ended.
    tasks.sort_by_key(|t| (!t.state.running(), std::cmp::Reverse(t.ended), t.started));
    let shown = tasks.iter().filter(|t| t.state.running()).count() + ENDED;
    tasks.truncate(shown);
    let processes = world.processes(member);
    SessionRow {
        member: member.clone(),
        name: name.to_string(),
        known,
        model: runtime.and_then(|r| r.model.clone()),
        mode: runtime.and_then(|r| r.mode.clone()),
        effort: runtime.and_then(|r| r.effort.clone()),
        context: runtime.and_then(|r| r.context),
        tokens: runtime.and_then(|r| r.tokens),
        uptime: runtime
            .and_then(|r| r.started)
            .and_then(|started| Duration::try_from(now.duration_since(started)).ok()),
        pid: runtime.and_then(|r| r.pid),
        subagents,
        background,
        tasks,
        processes: processes.len(),
        cpu: processes.iter().map(|p| p.cpu).sum(),
        worktree: runtime
            .and_then(|r| r.cwd.as_deref())
            .and_then(|cwd| world.worktree_at(project, cwd))
            .map(|w| w.path.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_domain::event::DomainEvent;
    use gc_domain::id::{HostId, ToolCallId};
    use gc_domain::member::{Agent, AgentRole, Member, MemberKind, Presence};
    use gc_domain::runtime::{Process, Runtime, TaskState, Worktree};
    use pretty_assertions::assert_eq;

    fn at(minute: i64) -> Timestamp {
        "2026-10-19T08:00:00Z".parse::<Timestamp>().unwrap()
            + jiff::SignedDuration::from_mins(minute)
    }

    fn gc() -> ProjectId {
        ProjectId::new("ground-control")
    }

    fn agent(id: &str, name: &str) -> [DomainEvent; 2] {
        [
            DomainEvent::MemberUpserted {
                member: Member {
                    id: MemberId::new(id),
                    name: name.into(),
                    kind: MemberKind::Agent(Agent {
                        host: HostId::new("arrakis"),
                        role: AgentRole::Worker,
                        presence: Presence::Working,
                        provider: None,
                    }),
                },
                at: at(0),
            },
            DomainEvent::Joined {
                project: gc(),
                member: MemberId::new(id),
            },
        ]
    }

    fn task(session: &str, id: &str, kind: TaskKind, state: TaskState) -> DomainEvent {
        DomainEvent::TaskChanged {
            task: Box::new(Task {
                id: ToolCallId::new(id),
                session: MemberId::new(session),
                kind,
                description: None,
                background: false,
                parent: None,
                state,
                started: Some(at(1)),
                ended: (!state.running()).then(|| at(2)),
                tools: None,
                last_tool: None,
                outcome: None,
            }),
            at: at(2),
        }
    }

    fn subagent() -> TaskKind {
        TaskKind::Subagent { kind: None }
    }

    fn world() -> World {
        let mut events: Vec<DomainEvent> = agent("claude:liet", "liet")
            .into_iter()
            .chain(agent("claude-s1", "claude · gc"))
            .chain(agent("duncan", "Duncan"))
            .collect();
        events.extend([
            DomainEvent::RuntimeChanged {
                runtime: Box::new(Runtime {
                    cwd: Some("/src/gc/.claude/worktrees/hgr-274".into()),
                    model: Some("claude-opus-5-5".into()),
                    started: Some(at(0)),
                    ..Runtime::new(MemberId::new("claude:liet"), Known::Full)
                }),
                at: at(0),
            },
            DomainEvent::RuntimeChanged {
                runtime: Box::new(Runtime {
                    cwd: Some("/src/gc".into()),
                    ..Runtime::new(MemberId::new("claude-s1"), Known::Partial)
                }),
                at: at(0),
            },
            task("claude:liet", "t1", subagent(), TaskState::Running),
            task("claude:liet", "t2", subagent(), TaskState::Done),
            task(
                "claude:liet",
                "t3",
                TaskKind::Command {
                    tool: "Bash".into(),
                    command: Some("cargo test".into()),
                },
                TaskState::Running,
            ),
            task("claude-s1", "a1", subagent(), TaskState::Running),
            DomainEvent::ProcessesChanged {
                member: MemberId::new("claude:liet"),
                processes: [(41, 0, 34), (52, 1, 973)]
                    .map(|(pid, depth, cpu)| Process {
                        pid,
                        parent: 40,
                        depth,
                        command: "claude".into(),
                        cpu,
                        started: at(0),
                        memory: None,
                    })
                    .to_vec(),
                at: at(3),
            },
            DomainEvent::WorktreesChanged {
                project: gc(),
                worktrees: [
                    ("/src/gc", "main"),
                    ("/src/gc/.claude/worktrees/hgr-274", "hgr-274-runtime-data"),
                ]
                .map(|(path, branch)| Worktree {
                    path: path.into(),
                    branch: Some(branch.into()),
                    head: "abc1234".into(),
                    main: branch == "main",
                    against_main: None,
                    dirty: Some(0),
                    issue: gc_domain::runtime::issue_key(branch),
                })
                .to_vec(),
                at: at(0),
            },
        ]);
        events.into_iter().collect()
    }

    #[test]
    fn what_is_known_is_counted_and_what_isnt_stays_unknown() {
        let view = runtime(&world(), &gc(), at(10));
        let by = |name: &str| view.sessions.iter().find(|s| s.name == name).unwrap();
        let liet = by("liet");
        assert_eq!(liet.known, Known::Full);
        assert_eq!((liet.subagents, liet.background), (Some(1), Some(1)));
        assert_eq!(liet.processes, 2);
        assert_eq!(liet.cpu, 1007);
        assert_eq!(liet.uptime, Some(Duration::from_secs(600)));
        assert_eq!(
            liet.tasks[2].id,
            ToolCallId::new("t2"),
            "ended after running"
        );
        let terminal = by("claude · gc");
        assert_eq!(terminal.known, Known::Partial);
        assert_eq!((terminal.subagents, terminal.background), (Some(1), None));
        let duncan = by("Duncan");
        assert_eq!(duncan.known, Known::Unknown);
        assert_eq!((duncan.subagents, duncan.background), (None, None));
        assert_eq!(duncan.model, None);
    }

    #[test]
    fn each_worktree_lists_who_works_in_it_by_its_issue() {
        let view = runtime(&world(), &gc(), at(10));
        let rows: Vec<(Option<&str>, Vec<&str>)> = view
            .worktrees
            .iter()
            .map(|w| {
                (
                    w.issue.as_deref(),
                    w.agents.iter().map(String::as_str).collect(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            [(None, vec!["claude · gc"]), (Some("HGR-274"), vec!["liet"])]
        );
        let liet = view.sessions.iter().find(|s| s.name == "liet").unwrap();
        assert_eq!(
            liet.worktree,
            Some(PathBuf::from("/src/gc/.claude/worktrees/hgr-274"))
        );
    }

    #[test]
    fn an_empty_world_shows_nothing() {
        assert_eq!(
            runtime(&World::default(), &gc(), at(0)),
            RuntimeView::default()
        );
    }
}
