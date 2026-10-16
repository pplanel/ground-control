//! Moving around the lobby with the keyboard: sequences, focus, selection.

use gc_app::nav::{Direction, Panel};
use gc_app::{Effect, Model, Msg, update, view};
use gc_backend::domain::DomainEvent;
use gc_backend::domain::id::{MessageId, ProjectId};
use gc_backend::domain::room::Room;
use gc_backend::mock::fixtures;
use gc_ui::Theme;
use jiff::Timestamp;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn now() -> Timestamp {
    "2026-10-16T12:00:00Z".parse().unwrap()
}

/// The fixture lobby on a `width`×`height` screen.
fn lobby(width: u16, height: u16) -> Model {
    let mut model = Model::new(Theme::default(), "0.1.0", fixtures::me(), now());
    update(&mut model, Msg::Resize { width, height });
    update(
        &mut model,
        Msg::Domain(DomainEvent::Snapshot(Box::new(fixtures::world(now())))),
    );
    model
}

fn press(model: &mut Model, keys: &str) -> Vec<Effect> {
    keys.chars()
        .flat_map(|c| update(model, Msg::Key(KeyEvent::from(KeyCode::Char(c)))))
        .collect()
}

fn ctrl(model: &mut Model, c: char) -> Vec<Effect> {
    update(
        model,
        Msg::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)),
    )
}

fn project(id: &str) -> Room {
    Room::Project(ProjectId::new(id))
}

fn render(model: &Model, width: u16, height: u16) -> TestBackend {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test backend");
    terminal.draw(|frame| view(model, frame)).expect("draw");
    terminal.backend().clone()
}

#[test]
fn j_and_k_walk_the_navigator_in_order() {
    let mut m = lobby(160, 48);
    assert_eq!(m.focus(), Panel::Navigator);
    press(&mut m, "j");
    assert_eq!(
        m.selected_room(),
        Some(&project("airshell")),
        "projects are sorted by name"
    );
    press(&mut m, "jj");
    assert_eq!(m.selected_room(), Some(&project("crush_ui")));
    press(&mut m, "k");
    assert_eq!(m.selected_room(), Some(&project("claude-mesh")));
}

#[test]
fn gg_and_g_jump_to_the_ends() {
    let mut m = lobby(160, 48);
    press(&mut m, "G");
    assert!(
        matches!(m.selected_room(), Some(Room::Direct(_))),
        "direct rooms come last"
    );
    press(&mut m, "g");
    assert_eq!(
        m.selected_room().map(|r| matches!(r, Room::Direct(_))),
        Some(true),
        "one g waits"
    );
    press(&mut m, "g");
    assert_eq!(m.selected_room(), Some(&project("airshell")));
}

#[test]
fn a_broken_sequence_retries_its_last_key() {
    let mut m = lobby(160, 48);
    press(&mut m, "gj");
    assert_eq!(
        m.selected_room(),
        Some(&project("airshell")),
        "g then j is just j"
    );
}

#[test]
fn pending_keys_show_on_the_bottom_line() {
    let mut m = lobby(120, 36);
    press(&mut m, "g");
    let screen = render(&m, 120, 36);
    let bottom = screen
        .buffer()
        .content()
        .iter()
        .skip(120 * 35)
        .map(|c| c.symbol())
        .collect::<String>();
    assert!(bottom.trim_end().ends_with('g'), "bottom line: {bottom:?}");
}

#[test]
fn ctrl_l_and_ctrl_h_move_between_panels_and_leave_at_the_edges() {
    let mut m = lobby(160, 48);
    assert_eq!(ctrl(&mut m, 'l'), vec![]);
    assert_eq!(m.focus(), Panel::Feed);
    assert_eq!(
        ctrl(&mut m, 'l'),
        vec![Effect::FocusPane(Direction::Right)],
        "the right bar isn't focusable"
    );
    assert_eq!(ctrl(&mut m, 'h'), vec![]);
    assert_eq!(m.focus(), Panel::Navigator);
    assert_eq!(ctrl(&mut m, 'h'), vec![Effect::FocusPane(Direction::Left)]);
    assert_eq!(ctrl(&mut m, 'k'), vec![Effect::FocusPane(Direction::Up)]);
}

#[test]
fn ctrl_w_sequences_move_focus_too() {
    let mut m = lobby(160, 48);
    ctrl(&mut m, 'w');
    press(&mut m, "l");
    assert_eq!(m.focus(), Panel::Feed);
}

#[test]
fn on_a_narrow_screen_the_feed_has_focus_and_left_leaves() {
    let mut m = lobby(70, 24);
    assert_eq!(m.focus(), Panel::Feed, "the navigator is hidden");
    assert_eq!(ctrl(&mut m, 'h'), vec![Effect::FocusPane(Direction::Left)]);
}

#[test]
fn the_feed_selection_starts_at_the_newest_and_walks_back() {
    let mut m = lobby(160, 48);
    ctrl(&mut m, 'l');
    press(&mut m, "k");
    let newest = m.selected_message().cloned().expect("selected");
    press(&mut m, "k");
    let older = m.selected_message().cloned().expect("selected");
    assert!(older < newest);
    press(&mut m, "G");
    assert_eq!(m.selected_message(), Some(&newest));
}

#[test]
fn selections_hold_their_item_as_new_messages_arrive() {
    let mut m = lobby(160, 48);
    ctrl(&mut m, 'l');
    press(&mut m, "k");
    let selected = m.selected_message().cloned();
    let world = fixtures::world(now());
    let late = world.all_messages().last().cloned().map(|mut message| {
        message.id = MessageId::new(999u64);
        message
    });
    update(
        &mut m,
        Msg::Domain(DomainEvent::Posted(late.expect("a message"))),
    );
    assert_eq!(m.selected_message().cloned(), selected);
}

#[test]
fn navigator_selection_160x48() {
    let mut m = lobby(160, 48);
    press(&mut m, "jj");
    insta::assert_snapshot!(render(&m, 160, 48));
}

/// The background of the first cell of the row that shows `text`.
fn row_background(screen: &TestBackend, text: &str) -> ratatui::style::Color {
    let buffer = screen.buffer();
    let width = buffer.area.width as usize;
    let row = buffer
        .content()
        .chunks(width)
        .position(|cells| {
            cells
                .iter()
                .map(|c| c.symbol())
                .collect::<String>()
                .contains(text)
        })
        .unwrap_or_else(|| panic!("{text} not on screen"));
    buffer.content()[row * width + 1].bg
}

#[test]
fn the_selection_is_highlighted_only_in_the_focused_panel() {
    let theme = Theme::default();
    let mut m = lobby(160, 48);
    press(&mut m, "jj");
    assert_eq!(m.selected_room(), Some(&project("claude-mesh")));
    assert_eq!(
        row_background(&render(&m, 160, 48), "claude-mesh  "),
        theme.selection
    );

    ctrl(&mut m, 'l');
    assert_ne!(
        row_background(&render(&m, 160, 48), "claude-mesh  "),
        theme.selection,
        "unfocused: no highlight"
    );
}

#[test]
fn question_mark_toggles_the_keys_overlay_and_esc_closes_it() {
    let mut m = lobby(120, 36);
    press(&mut m, "?");
    assert!(m.help_open());
    insta::assert_snapshot!(render(&m, 120, 36));
    press(&mut m, "?");
    assert!(!m.help_open());
    press(&mut m, "?");
    update(&mut m, Msg::Key(KeyEvent::from(KeyCode::Esc)));
    assert!(!m.help_open());
}

#[test]
fn ctrl_w_shows_as_pending_until_its_second_key() {
    let mut m = lobby(120, 36);
    ctrl(&mut m, 'w');
    let screen = render(&m, 120, 36);
    let bottom = screen
        .buffer()
        .content()
        .iter()
        .skip(120 * 35)
        .map(|c| c.symbol())
        .collect::<String>();
    assert!(
        bottom.trim_end().ends_with("ctrl-w"),
        "bottom line: {bottom:?}"
    );
}
