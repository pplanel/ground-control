//! The Agents tab's Runtime page: where the tab opens, what its agents
//! run and its worktrees, what isn't known shown as such, and a row's
//! details in the inspector.

use gc_app::nav::Panel;
use gc_app::{AgentsPage, Model, Msg, ProjectTab, update, view};
use gc_backend::connector::{describe, describe_agents, describe_chat};
use gc_backend::domain::DomainEvent;
use gc_backend::domain::id::{MemberId, ProjectId, ToolCallId};
use gc_backend::domain::member::{MemberKind, Presence, Tool};
use gc_backend::domain::project::Divergence;
use gc_backend::domain::room::Room;
use gc_backend::domain::runtime::{
    ContextUse, Known, Process, Runtime, Task, TaskKind, TaskState, Tokens, Worktree, issue_key,
};
use gc_backend::domain::settings::{Edit, Key, Scope, Settings, Value};
use gc_backend::mock::{MockGithub, MockMesh, Responder, fixtures};
use gc_ui::Theme;
use jiff::{SignedDuration, Timestamp};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

const RUNTIME: ProjectTab = ProjectTab::Agents(AgentsPage::Runtime);
const CHAT: ProjectTab = ProjectTab::Agents(AgentsPage::Chat);

fn now() -> Timestamp {
    "2026-10-16T12:00:00Z".parse().unwrap()
}

/// `minutes` before now.
fn ago(minutes: i64) -> Timestamp {
    now() - SignedDuration::from_mins(minutes)
}

fn gc() -> ProjectId {
    ProjectId::new("ground-control")
}

/// The fixture lobby on a `width`×36 screen, with `settings`.
fn lobby(width: u16, settings: Settings) -> Model {
    let mut model = Model::new(Theme::default(), "0.1.0", fixtures::me(), now())
        .with_home("/Users/pplanel")
        .with_settings(settings);
    update(&mut model, Msg::Resize { width, height: 36 });
    update(
        &mut model,
        Msg::Domain(DomainEvent::Snapshot(Box::new(fixtures::world(now())))),
    );
    model.plug(describe_chat(&Responder::new(
        fixtures::me(),
        &fixtures::events(now()),
    )));
    model.plug(describe(&MockGithub::default()));
    model.plug(describe_agents(&MockMesh::new(fixtures::world(now()))));
    model
}

fn key(model: &mut Model, code: KeyCode) {
    update(model, Msg::Key(KeyEvent::from(code)));
}

fn press(model: &mut Model, keys: &str) {
    for c in keys.chars() {
        key(model, KeyCode::Char(c));
    }
}

/// Opens `project`'s room, on its overview.
fn open(model: &mut Model, project: &str) {
    let room = Room::Project(ProjectId::new(project));
    press(model, "gg");
    for _ in 0..20 {
        if model.selected_room() == Some(&room) {
            key(model, KeyCode::Enter);
            return;
        }
        press(model, "j");
    }
    panic!("{project} isn't in the navigator");
}

/// The screen, `width`×36, as text, one line per row.
fn screen(model: &Model, width: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, 36)).expect("test backend");
    terminal.draw(|frame| view(model, frame)).expect("draw");
    let buffer = terminal.backend().buffer().clone();
    (0..36)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn task(id: &str, kind: TaskKind, description: &str, state: TaskState, minutes: i64) -> Task {
    Task {
        id: ToolCallId::new(id),
        session: MemberId::new("liet"),
        kind,
        description: Some(description.into()),
        background: true,
        parent: None,
        state,
        started: Some(ago(minutes)),
        ended: (!state.running()).then(|| ago(minutes - 3)),
        tools: None,
        last_tool: None,
        outcome: None,
    }
}

fn subagent(kind: &str) -> TaskKind {
    TaskKind::Subagent {
        kind: Some(kind.into()),
    }
}

/// What ground-control's agents run: Liet held, with two subagents and
/// a test run going and a subagent done, and the processes under it;
/// rooms in its own terminal, told by its hooks; the coordinator told by
/// nothing. Its worktrees: the main one, and one per issue.
fn running() -> Vec<DomainEvent> {
    let at = now();
    let mut events = vec![
        DomainEvent::RuntimeChanged {
            runtime: Box::new(Runtime {
                cwd: Some("/Users/pplanel/src/pplanel/ground-control".into()),
                model: Some("claude-opus-5-5".into()),
                mode: Some("auto".into()),
                effort: Some("high".into()),
                context: Some(ContextUse {
                    used: 124_000,
                    window: Some(200_000),
                }),
                tokens: Some(Tokens {
                    input: 42_000,
                    output: 18_500,
                    cache_read: 1_250_000,
                    cache_write: 64_000,
                }),
                started: Some(ago(72)),
                pid: Some(88231),
                holder: Some(88200),
                ..Runtime::new(MemberId::new("liet"), Known::Full)
            }),
            at,
        },
        DomainEvent::RuntimeChanged {
            runtime: Box::new(Runtime {
                cwd: Some(
                    "/Users/pplanel/src/pplanel/ground-control/.claude/worktrees/hgr-264".into(),
                ),
                mode: Some("acceptEdits".into()),
                started: Some(ago(30)),
                pid: Some(4410),
                ..Runtime::new(MemberId::new("rooms"), Known::Partial)
            }),
            at,
        },
    ];
    let logo = Task {
        tools: Some(38),
        last_tool: Some(Tool {
            name: "Edit".into(),
            summary: "crates/gc-ui/src/logo.rs".into(),
        }),
        ..task(
            "t1",
            subagent("general-purpose"),
            "HGR-263 logo",
            TaskState::Running,
            14,
        )
    };
    let settings = Task {
        tools: Some(51),
        ..task(
            "t2",
            subagent("general-purpose"),
            "HGR-264 settings",
            TaskState::Running,
            14,
        )
    };
    let tests = task(
        "t3",
        TaskKind::Command {
            tool: "Bash".into(),
            command: Some("cargo test --workspace --all-targets -- --test-threads 1".into()),
        },
        "run the tests",
        TaskState::Running,
        2,
    );
    let survey = Task {
        tools: Some(12),
        outcome: Some("completed".into()),
        ..task(
            "t4",
            subagent("Explore"),
            "survey the inspector",
            TaskState::Done,
            40,
        )
    };
    let hooked = Task {
        session: MemberId::new("rooms"),
        background: false,
        ..task(
            "a1",
            TaskKind::Subagent { kind: None },
            "check the feed",
            TaskState::Running,
            5,
        )
    };
    for task in [logo, settings, tests, survey, hooked] {
        events.push(DomainEvent::TaskChanged {
            task: Box::new(task),
            at,
        });
    }
    let process = |pid, parent, depth, command: &str, cpu, minutes, memory| Process {
        pid,
        parent,
        depth,
        command: command.into(),
        cpu,
        started: ago(minutes),
        memory,
    };
    events.push(DomainEvent::ProcessesChanged {
        member: MemberId::new("liet"),
        processes: vec![
            process(
                88231,
                88200,
                0,
                "claude --output-format stream-json",
                34,
                72,
                None,
            ),
            process(90112, 88231, 1, "cargo test --workspace", 12, 2, None),
            process(
                90140,
                90112,
                2,
                "rustc --crate-name gc_app",
                973,
                1,
                Some(512_000),
            ),
        ],
        at,
    });
    let base = "/Users/pplanel/src/pplanel/ground-control";
    let worktree = |path: String, branch: &str, against, dirty| Worktree {
        path: path.into(),
        branch: Some(branch.into()),
        head: "555ceee".into(),
        main: branch == "main",
        against_main: against,
        dirty,
        issue: issue_key(branch),
    };
    events.push(DomainEvent::WorktreesChanged {
        project: gc(),
        worktrees: vec![
            worktree(base.into(), "main", None, Some(3)),
            worktree(
                format!("{base}/.claude/worktrees/hgr-263"),
                "hgr-263-logo",
                Some(Divergence {
                    ahead: 0,
                    behind: 0,
                }),
                Some(3),
            ),
            worktree(
                format!("{base}/.claude/worktrees/hgr-264"),
                "hgr-264-settings",
                Some(Divergence {
                    ahead: 1,
                    behind: 2,
                }),
                Some(0),
            ),
            worktree(
                format!("{base}/.claude/worktrees/hgr-265"),
                "hgr-265-gone",
                None,
                None,
            ),
        ],
        at,
    });
    events
}

/// ground-control's room on a `width`-wide screen, its agents at work,
/// on its overview.
fn ground_control(width: u16, settings: Settings) -> Model {
    let mut m = lobby(width, settings);
    for event in running() {
        update(&mut m, Msg::Domain(event));
    }
    open(&mut m, "ground-control");
    m
}

#[test]
fn agents_opens_on_runtime_and_brackets_reach_the_chat() {
    let mut m = ground_control(120, Settings::default());
    press(&mut m, "gt");
    assert_eq!(m.project_tab(), Some(&RUNTIME));
    assert_eq!(m.tab_pages(), (vec!["Runtime".into(), "Chat".into()], 0));
    press(&mut m, "]");
    assert_eq!(m.project_tab(), Some(&CHAT));
    press(&mut m, "gtgT");
    assert_eq!(
        m.project_tab(),
        Some(&RUNTIME),
        "back on Runtime: not remembered"
    );
}

#[test]
fn with_the_setting_on_agents_reopens_on_the_last_page_shown() {
    let mut settings = Settings::default();
    let on = Value::Text("on".into());
    settings
        .apply(Edit::Set {
            scope: Scope::Project(gc()),
            key: Key::AgentsRememberPage,
            value: on,
        })
        .unwrap();
    let mut m = ground_control(120, settings);
    press(&mut m, "gt");
    assert_eq!(m.project_tab(), Some(&RUNTIME), "nothing shown yet");
    press(&mut m, "]gtgT");
    assert_eq!(m.project_tab(), Some(&CHAT));
    key(&mut m, KeyCode::Esc);
    open(&mut m, "ground-control");
    press(&mut m, "gt");
    assert_eq!(m.project_tab(), Some(&CHAT), "and after leaving the room");
}

#[test]
fn runtime_shows_each_agents_work_as_a_tree_and_the_worktrees_120x36() {
    let mut m = ground_control(120, Settings::default());
    press(&mut m, "gt");
    let shown = screen(&m, 120);
    assert!(shown.contains("partial: from hooks"), "{shown}");
    insta::assert_snapshot!(shown);
}

#[test]
fn a_project_where_nothing_runs_says_so_and_how_to_start_an_agent_120x36() {
    let mut m = lobby(120, Settings::default());
    // Its coordinator's session ended.
    let mut coordinator = m
        .world()
        .member(&MemberId::new("coord-crush_ui"))
        .cloned()
        .expect("each project has a coordinator");
    if let MemberKind::Agent(agent) = &mut coordinator.kind {
        agent.presence = Presence::Gone;
    }
    update(
        &mut m,
        Msg::Domain(DomainEvent::MemberUpserted {
            member: coordinator,
            at: now(),
        }),
    );
    open(&mut m, "crush_ui");
    press(&mut m, "gt");
    assert_eq!(m.project_tab(), Some(&RUNTIME));
    let shown = screen(&m, 120);
    assert!(shown.contains("/claude new"), "{shown}");
    insta::assert_snapshot!(shown);
}

#[test]
fn enter_on_an_agent_opens_its_runtime_and_process_tree_120x36() {
    let mut m = ground_control(120, Settings::default());
    press(&mut m, "gt");
    assert_eq!(m.focus(), Panel::Feed);
    press(&mut m, "j");
    assert!(screen(&m, 120).contains("Processes"), "beside the page");
    key(&mut m, KeyCode::Enter);
    assert!(m.inspecting());
    let shown = screen(&m, 120);
    assert!(shown.contains("memory unavailable"), "{shown}");
    insta::assert_snapshot!(shown);
}

#[test]
fn enter_on_a_background_command_opens_it_whole_over_the_page_120x36() {
    let mut m = ground_control(120, Settings::default());
    press(&mut m, "gt");
    // Liet, its two subagents, then the test run.
    press(&mut m, "jjjj");
    key(&mut m, KeyCode::Enter);
    assert!(m.inspecting());
    let shown = screen(&m, 120);
    assert!(shown.contains("--test-threads 1"), "{shown}");
    insta::assert_snapshot!(shown);
}

#[test]
fn a_partial_agent_and_a_worktree_show_what_is_known_120x36() {
    let mut m = ground_control(120, Settings::default());
    press(&mut m, "gt");
    // Liet and its four tasks, the coordinator, then rooms.
    press(&mut m, "jjjjjjj");
    let partial = screen(&m, 120);
    assert!(partial.contains("partial: from hooks"), "{partial}");
    insta::assert_snapshot!("partial_agent", partial);
    // rooms' subagent, then the main worktree and hgr-263's.
    press(&mut m, "jjj");
    insta::assert_snapshot!("worktree", screen(&m, 120));
}
