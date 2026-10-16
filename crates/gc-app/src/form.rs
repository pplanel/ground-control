//! A connector's form, while it is open over the screen.
//!
//! An action that declares a form asks it before it runs: the app shows
//! the fields in its own popup, and Enter sends the action with the
//! answers. Keys: Tab and the arrows move between fields; Left and Right
//! pick a choice; Space flips a toggle; typing edits text; Esc cancels.

use gc_domain::Command;
use gc_domain::action::Context;
use gc_domain::form::{Answers, Field, FieldKind, FormSpec};
use gc_domain::id::{ActionId, ProjectId};
use gc_ui::form::{FormRow, FormValue};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// An open form: the action it is for, where it runs, and the answers so
/// far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenForm {
    pub(crate) action: ActionId,
    pub(crate) summary: String,
    project: Option<ProjectId>,
    args: String,
    pub(crate) fields: Vec<Field>,
    pub(crate) answers: Vec<Answer>,
    pub(crate) focus: usize,
    pub(crate) error: Option<String>,
}

/// One field's answer so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answer {
    Text(String),
    Choice(usize),
    Toggle(bool),
}

impl OpenForm {
    /// `spec`'s form for `action`, every field at its default.
    pub(crate) fn new(
        action: ActionId,
        summary: String,
        spec: FormSpec,
        project: Option<ProjectId>,
        args: String,
    ) -> Self {
        let answers = spec
            .fields
            .iter()
            .map(|field| match &field.kind {
                FieldKind::Text { default, .. } => Answer::Text(default.clone()),
                FieldKind::Choice { default, .. } => Answer::Choice(*default),
                FieldKind::Toggle { default } => Answer::Toggle(*default),
            })
            .collect();
        Self {
            action,
            summary,
            project,
            args,
            fields: spec.fields,
            answers,
            focus: 0,
            error: None,
        }
    }

    /// The answers as the connector gets them, or why they can't go yet:
    /// the label of a required text left empty.
    fn answers(&self) -> Result<Answers, String> {
        self.fields
            .iter()
            .zip(&self.answers)
            .map(|(field, answer)| {
                let text = match (&field.kind, answer) {
                    (FieldKind::Text { required: true, .. }, Answer::Text(t))
                        if t.trim().is_empty() =>
                    {
                        return Err(format!("{} can't be empty", field.label));
                    }
                    (_, Answer::Text(t)) => t.trim().to_string(),
                    (FieldKind::Choice { options, .. }, Answer::Choice(i)) => {
                        options.get(*i).cloned().unwrap_or_default()
                    }
                    (_, Answer::Toggle(on)) => on.to_string(),
                    (_, Answer::Choice(i)) => i.to_string(),
                };
                Ok((field.name.clone(), text))
            })
            .collect()
    }
}

/// What a key does while a form is open: the command to send when Enter
/// sends it.
pub(crate) fn key(open: &mut Option<OpenForm>, key: KeyEvent) -> Option<Command> {
    let form = open.as_mut()?;
    let count = form.fields.len();
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Esc => *open = None,
        KeyCode::Enter => match form.answers() {
            Ok(answers) => {
                let form = open.take()?;
                return Some(Command::Invoke {
                    action: form.action,
                    context: Context {
                        project: form.project,
                        args: form.args,
                        answers,
                    },
                });
            }
            Err(why) => form.error = Some(why),
        },
        KeyCode::Tab | KeyCode::Down => form.focus = (form.focus + 1) % count.max(1),
        KeyCode::BackTab | KeyCode::Up => {
            form.focus = (form.focus + count.max(1) - 1) % count.max(1);
        }
        code => {
            let field = form.fields.get(form.focus)?;
            let answer = form.answers.get_mut(form.focus)?;
            match (&field.kind, answer, code) {
                (FieldKind::Choice { options, .. }, Answer::Choice(i), KeyCode::Right) => {
                    *i = (*i + 1) % options.len().max(1);
                }
                (FieldKind::Choice { options, .. }, Answer::Choice(i), KeyCode::Left) => {
                    *i = (*i + options.len().max(1) - 1) % options.len().max(1);
                }
                (_, Answer::Toggle(on), KeyCode::Char(' ') | KeyCode::Left | KeyCode::Right) => {
                    *on = !*on;
                }
                (_, Answer::Text(text), KeyCode::Backspace) => {
                    text.pop();
                }
                (_, Answer::Text(text), KeyCode::Char(c)) if !ctrl => text.push(c),
                _ => {}
            }
            form.error = None;
        }
    }
    None
}

impl OpenForm {
    /// The form's rows as the popup shows them.
    pub(crate) fn rows(&self) -> Vec<FormRow> {
        self.fields
            .iter()
            .zip(&self.answers)
            .map(|(field, answer)| FormRow {
                label: field.label.clone(),
                value: match (&field.kind, answer) {
                    (FieldKind::Choice { options, .. }, Answer::Choice(i)) => {
                        FormValue::Choice(options.get(*i).cloned().unwrap_or_default())
                    }
                    (_, Answer::Text(text)) => FormValue::Text(text.clone()),
                    (_, Answer::Toggle(on)) => FormValue::Toggle(*on),
                    (_, Answer::Choice(i)) => FormValue::Choice(i.to_string()),
                },
            })
            .collect()
    }
}
