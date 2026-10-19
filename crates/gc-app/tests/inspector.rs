//! The inspector: the selection's details beside the page on a wide
//! screen, over it on a narrow one or when asked, and gone with the
//! selection.

use gc_app::nav::Panel;
use gc_app::{AgentsPage, Effect, Model, Msg, ProjectTab, Screen, update, view};
use gc_backend::claude::Claude;
use gc_backend::claude::held::Held;
use gc_backend::connector::{Outbox, Stamper, describe, describe_agents, describe_chat, spawn};
use gc_backend::domain::id::{HostId, MemberId, MessageId, PageId, ProjectId, ToolCallId};
use gc_backend::domain::message::{About, Content, Decision, Message, ToolCall, ToolOutput};
use gc_backend::domain::page::PageContent;
use gc_backend::domain::room::Room;
use gc_backend::domain::signal::Subject;
use gc_backend::domain::{Command, DomainEvent};
use gc_backend::mock::{MockGithub, MockLinear, MockMesh, Responder, fixtures};
use gc_ui::Theme;
use jiff::Timestamp;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn now() -> Timestamp {
    "2026-10-16T12:00:00Z".parse().unwrap()
}

/// The fixture lobby on a `width`×`height` screen, with Claude plugged
/// for its actions on agents.
fn lobby(width: u16, height: u16) -> Model {
    let mut model =
        Model::new(Theme::default(), "0.1.0", fixtures::me(), now()).with_home("/Users/pplanel");
    update(&mut model, Msg::Resize { width, height });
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
    model.plug(describe(&MockLinear::default()));
    let held = Held::new("/nonexistent", HostId::new("arrakis"), [], fixtures::me());
    model.plug(describe(&Claude::new("/nonexistent", held, None, None)));
    assert_eq!(model.status(), None, "every key fits");
    model
}

fn key(model: &mut Model, code: KeyCode) -> Vec<Effect> {
    update(model, Msg::Key(KeyEvent::from(code)))
}

fn press(model: &mut Model, keys: &str) -> Vec<Effect> {
    keys.chars()
        .flat_map(|c| key(model, KeyCode::Char(c)))
        .collect()
}

fn ctrl(model: &mut Model, c: char) {
    update(
        model,
        Msg::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)),
    );
}

fn render(model: &Model, width: u16, height: u16) -> TestBackend {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test backend");
    terminal.draw(|frame| view(model, frame)).expect("draw");
    terminal.backend().clone()
}

/// The screen, `width`×36, as text, one line per row.
fn screen(model: &Model, width: u16) -> String {
    let backend = render(model, width, 36);
    let buffer = backend.buffer();
    (0..36)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// ground-control's room open on its Agents tab's Chat, `width` columns
/// wide.
fn agents_tab(width: u16) -> Model {
    let mut m = lobby(width, 36);
    press(&mut m, "gg");
    while m.selected_room() != Some(&Room::Project(ProjectId::new("ground-control"))) {
        press(&mut m, "j");
    }
    key(&mut m, KeyCode::Enter);
    press(&mut m, "gt]");
    assert_eq!(m.project_tab(), Some(&ProjectTab::Agents(AgentsPage::Chat)));
    m
}

/// The agents tab with Liet selected in the members list.
fn liet_selected(width: u16) -> Model {
    let mut m = agents_tab(width);
    ctrl(&mut m, 'h');
    assert_eq!(m.focus(), Panel::Members);
    for _ in 0..10 {
        press(&mut m, "j");
        if m.selected_member() == Some(&MemberId::new("liet")) {
            return m;
        }
    }
    panic!("Liet isn't in the members list");
}

/// What `cargo test` printed, failing: more lines than fit beside.
fn test_output() -> String {
    let mut lines: Vec<String> = (1..=40)
        .map(|n| format!("test page::tests::case_{n:02} ... ok"))
        .collect();
    lines.push("test inspector::opens ... FAILED".into());
    lines.push(String::new());
    lines.push("test result: FAILED. 40 passed; 1 failed".into());
    lines.join("\n")
}

/// Liet running a long `cargo test` in ground-control, posted now, and
/// what it printed.
fn tool_call(m: &mut Model) {
    let command = "cargo test --workspace --all-targets -- --test-threads 1 \\\n  \
                   && cargo clippy --workspace --all-targets -- -D warnings";
    update(
        m,
        Msg::Domain(DomainEvent::Posted(Message {
            id: MessageId::new(500u64),
            at: now(),
            about: About::Project(ProjectId::new("ground-control")),
            content: Content::Tool(ToolCall {
                id: ToolCallId::new("toolu_1"),
                from: MemberId::new("liet"),
                tool: "Bash".into(),
                input: command.into(),
                output: None,
            }),
        })),
    );
    update(
        m,
        Msg::Domain(DomainEvent::ToolFinished {
            call: ToolCallId::new("toolu_1"),
            output: ToolOutput::new(&test_output(), true),
        }),
    );
}

/// The agents tab with Liet's tool call selected in the feed.
fn tool_call_selected(width: u16) -> Model {
    let mut m = agents_tab(width);
    tool_call(&mut m);
    press(&mut m, "k");
    assert_eq!(m.selected_message(), Some(&MessageId::new(500u64)));
    m
}

/// What the mock GitHub reports about every fixture project.
async fn with_tables(m: &mut Model) {
    let projects: Vec<_> = fixtures::world(now())
        .projects()
        .map(|p| p.id.clone())
        .collect();
    let (out, mut seen) = Outbox::channel(256);
    let _github = spawn(MockGithub::new(projects), out);
    let mut stamper = Stamper::default();
    let end = tokio::time::Instant::now() + std::time::Duration::from_secs(1);
    while let Ok(Some(emit)) = tokio::time::timeout_at(end, seen.recv()).await {
        update(m, Msg::Domain(stamper.stamp(emit, now())));
    }
}

#[test]
fn an_agent_selected_shows_beside_the_page_120x36() {
    let m = liet_selected(120);
    let shown = screen(&m, 120);
    assert!(shown.contains("Liet ──"), "titled with its name");
    assert!(shown.contains("host agent"));
    assert!(shown.contains("gax"), "its actions, with their keys");
    insta::assert_snapshot!(render(&m, 120, 36));
}

#[test]
fn a_tool_call_selected_shows_its_command_whole_and_its_outputs_end_120x36() {
    let m = tool_call_selected(120);
    let shown = screen(&m, 120);
    assert!(
        shown.contains("-D warnings"),
        "the command, wrapped, not cut"
    );
    assert!(shown.contains("test result: FAILED"), "the output's end");
    insta::assert_snapshot!(render(&m, 120, 36));
}

#[test]
fn a_permission_selected_shows_what_it_asks_and_the_keys_120x36() {
    let mut m = agents_tab(120);
    press(&mut m, "n");
    let shown = screen(&m, 120);
    assert!(shown.contains("Edit asks"));
    assert!(shown.contains("crates/gc-app/src/view.rs"));
    insta::assert_snapshot!(render(&m, 120, 36));
}

#[tokio::test(start_paused = true)]
async fn a_github_row_selected_shows_its_cells_under_the_buttons_120x36() {
    let mut m = agents_tab(120);
    with_tables(&mut m).await;
    press(&mut m, "gai");
    press(&mut m, "j");
    let shown = screen(&m, 120);
    assert!(shown.contains("Issues · 1 of"), "titled with its page");
    insta::assert_snapshot!(render(&m, 120, 36));
    ctrl(&mut m, 'l');
    assert_eq!(m.focus(), Panel::Buttons);
    assert!(
        screen(&m, 120).contains("Issues · 1 of"),
        "the row stays selected while the buttons have focus"
    );
}

#[test]
fn a_chat_message_selected_has_no_details() {
    let mut m = agents_tab(120);
    // The last message is Liet's chat; the requests come after it.
    press(&mut m, "k");
    while !matches!(
        m.world()
            .all_messages()
            .find(|msg| Some(&msg.id) == m.selected_message())
            .map(|msg| &msg.content),
        Some(Content::Chat(_))
    ) {
        press(&mut m, "k");
    }
    let wide = screen(&m, 120);
    assert!(!wide.contains("asks ──"), "nothing beside");
    press(&mut m, "o");
    assert!(!m.inspecting(), "nothing to open");
}

#[test]
fn esc_puts_the_details_away_until_the_selection_moves_then_leaves() {
    let mut m = liet_selected(120);
    key(&mut m, KeyCode::Esc);
    assert!(!screen(&m, 120).contains("Liet ──"), "put away");
    assert!(matches!(m.screen(), Screen::Room(_)), "still in the room");
    press(&mut m, "k");
    press(&mut m, "j");
    assert!(
        screen(&m, 120).contains("Liet ──"),
        "back with the selection"
    );
    key(&mut m, KeyCode::Esc);
    key(&mut m, KeyCode::Esc);
    assert_eq!(m.screen(), &Screen::Lobby, "the next Esc leaves the room");
}

#[test]
fn moving_focus_away_from_the_selection_closes_the_details() {
    let mut m = liet_selected(120);
    ctrl(&mut m, 'l');
    assert_eq!(m.focus(), Panel::Feed);
    assert!(!screen(&m, 120).contains("Liet ──"));
}

#[test]
fn on_a_narrow_screen_the_details_open_over_the_page_on_enter() {
    let mut m = liet_selected(100);
    assert!(!screen(&m, 100).contains("Liet ──"), "no room beside");
    key(&mut m, KeyCode::Enter);
    assert!(m.inspecting());
    let shown = screen(&m, 100);
    assert!(shown.contains("╭ Liet "), "a box titled with its name");
    assert!(shown.contains("host agent"));
    insta::assert_snapshot!(
        "a_narrow_screen_opens_the_details_over_the_page_100x36",
        render(&m, 100, 36)
    );
    key(&mut m, KeyCode::Esc);
    assert!(!m.inspecting());
    assert!(matches!(m.screen(), Screen::Room(_)), "only the box closed");
}

#[test]
fn o_opens_a_tool_calls_details_and_k_scrolls_its_output_up() {
    let mut m = tool_call_selected(100);
    press(&mut m, "o");
    assert!(m.inspecting());
    assert!(
        screen(&m, 100).contains("test result: FAILED"),
        "from its end"
    );
    press(&mut m, "g");
    let top = screen(&m, 100);
    assert!(top.contains("case_01"), "up to its top");
    assert!(!top.contains("test result: FAILED"));
    press(&mut m, "G");
    assert!(
        screen(&m, 100).contains("test result: FAILED"),
        "back to its end"
    );
    press(&mut m, "q");
    assert!(!m.inspecting());
}

#[test]
fn enter_on_a_tool_call_still_reads_it_whole() {
    let mut m = tool_call_selected(120);
    key(&mut m, KeyCode::Enter);
    assert!(m.reading().is_some(), "the reader, as for any message");
    assert!(!m.inspecting());
}

#[test]
fn a_request_open_over_the_page_answers_with_its_popups_keys() {
    let mut m = agents_tab(100);
    press(&mut m, "n");
    press(&mut m, "o");
    assert!(
        screen(&m, 100).contains("always"),
        "a is always, as in the popup"
    );
    let effects = press(&mut m, "a");
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::Send(Command::Resolve {
                decision: Decision::Always,
                ..
            })]
        ),
        "{effects:?}"
    );
    assert!(!m.inspecting(), "answered, it closes");
}

#[tokio::test(start_paused = true)]
async fn details_open_over_the_page_close_when_their_selection_goes() {
    let mut m = agents_tab(100);
    with_tables(&mut m).await;
    press(&mut m, "gai");
    press(&mut m, "j");
    key(&mut m, KeyCode::Enter);
    assert!(m.inspecting());
    // The issues are closed elsewhere: the page has no rows anymore.
    update(
        &mut m,
        Msg::Domain(DomainEvent::Page {
            subject: Subject::Project(ProjectId::new("ground-control")),
            page: PageId::new("github.issues"),
            content: PageContent::table(&["#", "title"], vec![]),
            at: now() + jiff::SignedDuration::from_hours(1),
        }),
    );
    assert!(!screen(&m, 100).contains("Issues · 1 of"), "not drawn");
    press(&mut m, "L");
    assert!(!m.inspecting(), "closed");
    assert!(
        matches!(m.project_tab(), Some(ProjectTab::Connector(page)) if page.to_string().starts_with("linear")),
        "and the key goes on to the next tab, as ever"
    );
}
