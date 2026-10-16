//! The only place the model changes.

use gc_domain::DomainEvent;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::command::ExCommand;
use crate::model::{Mode, Model, Status};

/// Something that happened, for [`update`] to react to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Msg {
    /// A key was pressed.
    Key(KeyEvent),
    /// The terminal changed size; views lay out from the frame, so there is
    /// nothing to store, but the runtime redraws.
    Resize,
    /// Something happened in the world, reported by a backend.
    Domain(DomainEvent),
}

/// Work for the runtime, returned by [`update`] instead of done inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Leave the app.
    Quit,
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
        Msg::Resize => vec![],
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

fn normal(model: &mut Model, key: KeyEvent) -> Vec<Effect> {
    if key.code == KeyCode::Char(':') {
        model.status = None;
        model.mode = Mode::Command(String::new());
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
