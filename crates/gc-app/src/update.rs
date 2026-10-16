//! The only place the model changes.

use crokey::KeyCombination;
use gc_domain::DomainEvent;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;

use crate::command::ExCommand;
use crate::model::{Mode, Model, Status};
use crate::nav::{Direction, Intent, Panel, Resolution, step};
use crate::present;

/// Something that happened, for [`update`] to react to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Msg {
    /// A key was pressed.
    Key(KeyEvent),
    /// The terminal is this size now (sent once at start, then on resize).
    Resize {
        /// Columns.
        width: u16,
        /// Rows.
        height: u16,
    },
    /// Something happened in the world, reported by a backend.
    Domain(DomainEvent),
}

/// Work for the runtime, returned by [`update`] instead of done inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Leave the app.
    Quit,
    /// Focus went past the edge of the app in this direction; hand it to
    /// whatever is there, such as the neighbouring tmux pane.
    FocusPane(Direction),
}

/// Applies `msg` to `model` and returns what the runtime should do next.
///
/// ```
/// use gc_app::{Effect, Model, Msg, update};
/// use gc_domain::id::MemberId;
/// use gc_ui::Theme;
/// use ratatui::crossterm::event::{KeyCode, KeyEvent};
///
/// let now = "2026-10-16T12:00:00Z".parse().unwrap();
/// let mut model = Model::new(Theme::default(), "0.1.0", MemberId::new("pedro"), now);
/// let key = |c| Msg::Key(KeyEvent::from(KeyCode::Char(c)));
/// update(&mut model, key(':'));
/// update(&mut model, key('q'));
/// assert_eq!(update(&mut model, Msg::Key(KeyEvent::from(KeyCode::Enter))), vec![Effect::Quit]);
/// ```
pub fn update(model: &mut Model, msg: Msg) -> Vec<Effect> {
    match msg {
        Msg::Key(key) if is_interrupt(key) => vec![Effect::Quit],
        Msg::Key(key) => match &mut model.mode {
            Mode::Normal => normal(model, key),
            Mode::Command(line) => {
                command(line, key).map_or_else(Vec::new, |done| finish(model, done))
            }
        },
        Msg::Resize { width, height } => {
            model.screen = Rect::new(0, 0, width, height);
            vec![]
        }
        Msg::Domain(event) => {
            model.world.apply(event);
            vec![]
        }
    }
}

/// Ctrl-C always quits, whatever the mode.
fn is_interrupt(key: KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c')
}

/// Adds `key` to the pending sequence and acts once it resolves. When a
/// sequence goes nowhere (`g` then `j`), the last key is tried on its own,
/// as vim does.
fn normal(model: &mut Model, key: KeyEvent) -> Vec<Effect> {
    model.pending.push(KeyCombination::from(key));
    match model.keymap.resolve(&model.pending) {
        Resolution::Intent(intent) => {
            model.pending.clear();
            act(model, intent)
        }
        Resolution::Pending => vec![],
        Resolution::Unbound => {
            let retry = model.pending.len() > 1;
            model.pending.clear();
            if retry { normal(model, key) } else { vec![] }
        }
    }
}

/// Carries out an intent in Normal mode.
fn act(model: &mut Model, intent: Intent) -> Vec<Effect> {
    match intent {
        Intent::CommandLine => {
            model.status = None;
            model.mode = Mode::Command(String::new());
        }
        Intent::Focus(direction) => {
            let panels = model.panels();
            match panels.neighbour(panels.visible(model.focus), direction) {
                Some(panel) => model.focus = panel,
                None => return vec![Effect::FocusPane(direction)],
            }
        }
        Intent::Down | Intent::Up | Intent::Top | Intent::Bottom => match model.focus() {
            Panel::Navigator => {
                let rooms = present::room_order(&model.world, &model.me);
                model.selected_room = step(&rooms, model.selected_room.as_ref(), intent);
            }
            Panel::Feed => {
                let messages = present::message_order(&model.world);
                model.selected_message = step(&messages, model.selected_message.as_ref(), intent);
            }
        },
        // Opening a room arrives with the room screen (HGR-220), help with
        // the help overlay; Back has nothing to close yet.
        Intent::Open | Intent::Back | Intent::Help => {}
    }
    vec![]
}

/// How editing the command line ended.
enum CommandLine {
    /// Enter: run what was typed.
    Run(String),
    /// Esc, or backspace on an empty line: back to Normal.
    Cancel,
}

/// Edits `line` with `key`; `Some` when editing is over.
fn command(line: &mut String, key: KeyEvent) -> Option<CommandLine> {
    match key.code {
        KeyCode::Enter => Some(CommandLine::Run(std::mem::take(line))),
        KeyCode::Esc => Some(CommandLine::Cancel),
        KeyCode::Backspace if line.is_empty() => Some(CommandLine::Cancel),
        KeyCode::Backspace => {
            line.pop();
            None
        }
        KeyCode::Char(c) => {
            line.push(c);
            None
        }
        _ => None,
    }
}

fn finish(model: &mut Model, done: CommandLine) -> Vec<Effect> {
    model.mode = Mode::Normal;
    let CommandLine::Run(line) = done else {
        return vec![];
    };
    match ExCommand::parse(&line) {
        Ok(ExCommand::Quit) => vec![Effect::Quit],
        Err(err) => {
            model.status = Some(Status::Error(err.to_string()));
            vec![]
        }
    }
}
