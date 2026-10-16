//! The lobby: empty and populated, at the contract sizes, and the `:` line.
//! Review snapshot changes with `cargo insta review`.

use gc_app::{Effect, Mode, Model, Msg, Status, update, view};
use gc_backend::connector::describe;
use gc_backend::domain::DomainEvent;
use gc_backend::mock::{MockGithub, fixtures};
use gc_ui::Theme;
use jiff::Timestamp;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn now() -> Timestamp {
    "2026-10-16T12:00:00Z".parse().unwrap()
}

/// A model with nothing known yet.
fn empty() -> Model {
    Model::new(Theme::default(), "0.1.0", fixtures::me(), now())
}

/// A model that has received the fixture world, with the mock GitHub
/// plugged in, whose CI signal the project cards lead with.
fn populated() -> Model {
    let mut model = unplugged();
    model.plug(describe(&MockGithub::default()));
    model
}

/// The fixture world with no connector plugged.
fn unplugged() -> Model {
    let mut model = empty();
    update(
        &mut model,
        Msg::Domain(DomainEvent::Snapshot(Box::new(fixtures::world(now())))),
    );
    model
}

fn key(code: KeyCode) -> Msg {
    Msg::Key(KeyEvent::from(code))
}

fn type_str(model: &mut Model, text: &str) -> Vec<Effect> {
    text.chars()
        .flat_map(|c| update(model, key(KeyCode::Char(c))))
        .collect()
}

fn render(model: &Model, width: u16, height: u16) -> TestBackend {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test backend");
    terminal.draw(|frame| view(model, frame)).expect("draw");
    terminal.backend().clone()
}

#[test]
fn empty_lobby_80x24() {
    insta::assert_snapshot!(render(&empty(), 80, 24));
}

#[test]
fn empty_lobby_120x36() {
    insta::assert_snapshot!(render(&empty(), 120, 36));
}

#[test]
fn lobby_160x48() {
    insta::assert_snapshot!(render(&populated(), 160, 48));
}

#[test]
fn lobby_120x36() {
    insta::assert_snapshot!(render(&populated(), 120, 36));
}

#[test]
fn lobby_without_sidebar_90x30() {
    insta::assert_snapshot!(render(&populated(), 90, 30));
}

#[test]
fn lobby_70x24() {
    insta::assert_snapshot!(render(&populated(), 70, 24));
}

#[test]
fn the_feed_shows_what_belongs_to_no_room() {
    let screen = format!("{:?}", render(&populated(), 160, 48).buffer());
    assert!(
        screen.contains("imperium stopped answering"),
        "a machine's message has no room but the lobby"
    );
    assert!(
        !screen.contains("Domain crate is in"),
        "ground-control's chat stays in its room"
    );
    assert!(
        !screen.contains("airshell pairing doc"),
        "a direct conversation stays in its room"
    );
}

#[test]
fn colon_opens_the_bar_with_a_slash() {
    let mut m = empty();
    type_str(&mut m, ":qu");
    assert_eq!(m.mode(), &Mode::Insert);
    assert_eq!(m.draft(), "/qu");
    insta::assert_snapshot!(render(&m, 80, 24));
}

#[test]
fn colon_q_enter_quits() {
    let mut m = empty();
    type_str(&mut m, ":q");
    assert_eq!(update(&mut m, key(KeyCode::Enter)), vec![Effect::Quit]);
}

#[test]
fn ctrl_c_quits_from_any_mode() {
    let mut m = empty();
    type_str(&mut m, ":");
    let ctrl_c = Msg::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert_eq!(update(&mut m, ctrl_c), vec![Effect::Quit]);
}

#[test]
fn unknown_command_reports_and_stays_in_the_bar() {
    let mut m = empty();
    type_str(&mut m, ":frob");
    assert_eq!(update(&mut m, key(KeyCode::Enter)), vec![]);
    assert_eq!(m.mode(), &Mode::Insert);
    assert_eq!(m.draft(), "");
    assert_eq!(
        m.status(),
        Some(&Status::Error("not a command: frob".into()))
    );
    type_str(&mut m, "/");
    assert_eq!(m.status(), None, "typing again clears it");
}

#[test]
fn esc_leaves_the_bar_and_keeps_the_draft() {
    let mut m = empty();
    type_str(&mut m, "ihello");
    update(&mut m, key(KeyCode::Esc));
    assert_eq!(m.mode(), &Mode::Normal);
    assert_eq!(m.draft(), "hello");
    type_str(&mut m, "i");
    assert_eq!(
        m.draft(),
        "hello",
        "coming back keeps writing the same draft"
    );
}

#[test]
fn domain_events_reach_the_world() {
    let m = populated();
    assert_eq!(m.world().projects().count(), 6);
    assert_eq!(m.world().pending(None).count(), 2);
}

#[test]
fn lobby_with_nerd_font_icons_160x48() {
    let theme = Theme {
        icons: gc_ui::icons::Icons::nerd(),
        ..Theme::default()
    };
    let mut model = Model::new(theme, "0.1.0", fixtures::me(), now());
    update(
        &mut model,
        Msg::Domain(DomainEvent::Snapshot(Box::new(fixtures::world(now())))),
    );
    model.plug(describe(&MockGithub::default()));
    insta::assert_snapshot!(render(&model, 160, 48));
}

#[test]
fn without_github_plugged_cards_have_no_ci_marker() {
    let cards = |m: &Model| {
        let screen = render(m, 120, 36);
        let buffer = screen.buffer();
        let row = |y: u16| {
            (0..120)
                .map(|x| buffer[(x, y)].symbol().to_string())
                .collect::<String>()
        };
        (0..36)
            .map(row)
            .find(|line| line.contains("claude-mesh  "))
            .expect("claude-mesh's card")
    };
    assert!(cards(&populated()).starts_with("  ✗ claude-mesh"));
    assert!(
        cards(&unplugged()).starts_with("  · claude-mesh"),
        "the CI value is known, but no plugged connector declares it"
    );
}

/// The screen's text, row by row.
fn screen_text(model: &Model, width: u16, height: u16) -> String {
    let screen = render(model, width, height);
    let buffer = screen.buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_sidebar_shows_agents_by_host_and_what_plugged_connectors_bring() {
    let plugged = screen_text(&populated(), 160, 48);
    assert!(plugged.contains("● Duncan ● tail-fix"), "caladan's agents");
    assert!(plugged.contains("github  ci · /gh rerun"));
    assert!(plugged.contains("gar  re-run CI"));

    let bare = screen_text(&unplugged(), 160, 48);
    assert!(bare.contains("Hosts"));
    assert!(!bare.contains("Connectors") && !bare.contains("Actions"));
}
