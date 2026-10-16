//! The empty lobby: how it looks at the contract sizes, and the `:` line.
//! Review snapshot changes with `cargo insta review`.

use gc_app::{Effect, Mode, Model, Msg, Status, update, view};
use gc_ui::Theme;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn model() -> Model {
    Model::new(Theme::default(), "0.1.0")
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
    insta::assert_snapshot!(render(&model(), 80, 24));
}

#[test]
fn empty_lobby_120x36() {
    insta::assert_snapshot!(render(&model(), 120, 36));
}

#[test]
fn typing_a_command_shows_it_on_the_bottom_line() {
    let mut m = model();
    type_str(&mut m, ":qu");
    assert_eq!(m.mode(), &Mode::Command("qu".into()));
    insta::assert_snapshot!(render(&m, 80, 24));
}

#[test]
fn colon_q_enter_quits() {
    let mut m = model();
    type_str(&mut m, ":q");
    assert_eq!(update(&mut m, key(KeyCode::Enter)), vec![Effect::Quit]);
}

#[test]
fn ctrl_c_quits_from_any_mode() {
    let mut m = model();
    type_str(&mut m, ":");
    let ctrl_c = Msg::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert_eq!(update(&mut m, ctrl_c), vec![Effect::Quit]);
}

#[test]
fn unknown_command_reports_and_returns_to_normal() {
    let mut m = model();
    type_str(&mut m, ":frob");
    assert_eq!(update(&mut m, key(KeyCode::Enter)), vec![]);
    assert_eq!(m.mode(), &Mode::Normal);
    assert_eq!(
        m.status(),
        Some(&Status::Error("not a command: frob".into()))
    );
}

#[test]
fn esc_and_backspace_on_empty_line_cancel() {
    let mut m = model();
    type_str(&mut m, ":");
    update(&mut m, key(KeyCode::Esc));
    assert_eq!(m.mode(), &Mode::Normal);

    type_str(&mut m, ":x");
    update(&mut m, key(KeyCode::Backspace));
    assert_eq!(m.mode(), &Mode::Command(String::new()));
    update(&mut m, key(KeyCode::Backspace));
    assert_eq!(m.mode(), &Mode::Normal);
}
