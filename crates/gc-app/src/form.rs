//! A connector's form, while it is open over the screen.
//!
//! An action that declares a form asks it before it runs, and a connector
//! may ask a question while it works: either way the app shows the fields
//! in its own popup, and Enter sends the action, or the answer, with
//! them. Keys: Tab and the arrows move between fields; Left and Right
//! pick a choice; Space flips a toggle; typing edits text; Esc cancels.
//!
//! A setting is edited in the same popup: its value, then where to save
//! it (this project, every project) or where to reset it, so it is
//! inherited again; Enter makes the edit.

use gc_domain::Command;
use gc_domain::action::Context;
use gc_domain::form::{Answers, Field, FieldKind, FormSpec, Question};
use gc_domain::id::{ActionId, MemberId, PermissionId, ProjectId, QuestionId};
use gc_domain::message::{Decision, PermissionRequest};
use gc_domain::settings::{Edit, Key, Kind, Scope, Settings, Value};
use gc_ui::form::{FormRow, FormValue};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// An open form: the action it is for, where it runs, and the answers so
/// far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenForm {
    /// What the answers go to.
    target: Target,
    /// The form's title: the action's summary, or the question.
    pub(crate) summary: String,
    /// What a permission request is for, in a line.
    details: Vec<String>,
    pub(crate) fields: Vec<Field>,
    pub(crate) answers: Vec<Answer>,
    pub(crate) focus: usize,
    pub(crate) error: Option<String>,
}

/// What a form's answers go to.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    /// An action that asks before it runs.
    Action {
        action: ActionId,
        project: Option<ProjectId>,
        args: String,
        /// The member it acts on, for a member's action.
        member: Option<MemberId>,
    },
    /// A question a connector asked while it works.
    Question { id: QuestionId, connector: String },
    /// An agent's permission request: yes, always, no, or details first.
    Permission { id: PermissionId },
    /// A setting, for `project` or every project: the form's last field
    /// says which of `saves`.
    Setting {
        project: ProjectId,
        key: Key,
        saves: Vec<Save>,
    },
}

/// Where a setting's form saves it, or resets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Save {
    /// Set it for this project.
    Here,
    /// Set it for every project.
    Everywhere,
    /// Take this project's own value out: it inherits.
    ResetHere,
    /// Take the global value out: the default again.
    ResetEverywhere,
}

impl Save {
    /// How the form offers it.
    fn label(self) -> &'static str {
        match self {
            Self::Here => "for this project",
            Self::Everywhere => "for every project",
            Self::ResetHere => "reset here: inherit",
            Self::ResetEverywhere => "reset for every project: default",
        }
    }

    /// The edit it makes to `key` of `project`, with `value` when it
    /// sets one.
    fn edit(self, project: &ProjectId, key: Key, value: Value) -> Edit {
        let here = Scope::Project(project.clone());
        match self {
            Self::Here => Edit::Set {
                scope: here,
                key,
                value,
            },
            Self::Everywhere => Edit::Set {
                scope: Scope::Global,
                key,
                value,
            },
            Self::ResetHere => Edit::Reset { scope: here, key },
            Self::ResetEverywhere => Edit::Reset {
                scope: Scope::Global,
                key,
            },
        }
    }
}

/// The name of a setting form's last field, where it saves.
const SAVE: &str = "save";

/// The answers a permission popup offers, in order.
const PERMISSION: [&str; 4] = ["yes", "always", "no", "details"];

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
        member: Option<MemberId>,
    ) -> Self {
        let target = Target::Action {
            action,
            project,
            args,
            member,
        };
        Self::open(target, summary, spec)
    }

    /// The popup for a permission request: `who` asks to use the
    /// request's tool, for `what`; Yes, No, or Details, which goes to the
    /// request in its room.
    pub(crate) fn permission(request: &PermissionRequest, who: &str, what: &str) -> Self {
        let target = Target::Permission {
            id: request.id.clone(),
        };
        let spec = FormSpec {
            fields: vec![Field::choice("answer", "Allow", &PERMISSION)],
        };
        let mut form = Self::open(target, format!("{who} asks to use {}", request.tool), spec);
        form.details = vec![what.to_string()];
        form
    }

    /// The lines to show above the fields: what a permission request is
    /// for, in a line.
    pub(crate) fn detail(&self) -> &[String] {
        &self.details
    }

    /// The keys line the popup shows.
    pub(crate) fn keys(&self) -> &'static str {
        match self.target {
            Target::Permission { .. } => {
                "y yes · a always · n no · d details in the room · esc later"
            }
            Target::Setting { .. } => "tab next · ←→ pick · space flip · enter save · esc cancel",
            _ => "tab next · ←→ pick · space flip · enter run · esc cancel",
        }
    }

    /// The popup editing `key` for `project` in `settings`: its value as
    /// it resolves now, then where to save it, or to reset it, among the
    /// places it may be set.
    pub(crate) fn setting(project: &ProjectId, key: Key, settings: &Settings) -> Self {
        let resolved = settings.get(Some(project), key);
        let here = Scope::Project(project.clone());
        let saves: Vec<Save> = [
            (Save::Here, key.settable(&here)),
            (Save::Everywhere, key.settable(&Scope::Global)),
            (Save::ResetHere, key.settable(&here)),
            (Save::ResetEverywhere, key.settable(&Scope::Global)),
        ]
        .into_iter()
        .filter_map(|(save, offered)| offered.then_some(save))
        .collect();
        let current = match &resolved.value {
            Some(Value::Text(text)) => text.clone(),
            Some(Value::List(items)) => items.join(", "),
            None => String::new(),
        };
        let mut fields = match key.kind() {
            Kind::Choice(options) => vec![Field {
                name: "value".into(),
                label: key.label().into(),
                kind: FieldKind::Choice {
                    options: options.iter().map(ToString::to_string).collect(),
                    default: options.iter().position(|o| *o == current).unwrap_or(0),
                },
            }],
            Kind::Set(options) => {
                let on = settings.list(Some(project), key);
                options
                    .iter()
                    .map(|option| Field::toggle(option, option, on.iter().any(|o| o == option)))
                    .collect()
            }
            Kind::Text | Kind::Path | Kind::List => {
                vec![Field::text("value", key.label(), &current, false)]
            }
        };
        let labels: Vec<&str> = saves.iter().map(|s| s.label()).collect();
        fields.push(Field::choice(SAVE, "Save", &labels));
        let shown = resolved
            .value
            .as_ref()
            .map_or_else(|| key.unset().to_string(), ToString::to_string);
        let target = Target::Setting {
            project: project.clone(),
            key,
            saves,
        };
        let mut form = Self::open(
            target,
            format!("{} · {}", key.label(), key.name()),
            FormSpec { fields },
        );
        form.details = vec![
            key.help().to_string(),
            format!("now {shown}, from {}", resolved.source),
        ];
        form
    }

    /// The edit a setting's form makes, or why it can't yet.
    fn edit(&self) -> Option<Result<Edit, String>> {
        let Target::Setting {
            project,
            key,
            saves,
        } = &self.target
        else {
            return None;
        };
        let answers = match self.answers() {
            Ok(answers) => answers,
            Err(why) => return Some(Err(why)),
        };
        let save = saves
            .iter()
            .copied()
            .find(|s| answers.get(SAVE).map(String::as_str) == Some(s.label()))?;
        let value = match key.kind() {
            Kind::Set(options) => Ok(Value::List(
                options
                    .iter()
                    .filter(|o| answers.get(**o).map(String::as_str) == Some("true"))
                    .map(ToString::to_string)
                    .collect(),
            )),
            _ => {
                let text = answers.get("value").cloned().unwrap_or_default();
                match save {
                    // A reset takes no value: whatever is typed doesn't matter.
                    Save::ResetHere | Save::ResetEverywhere => Ok(Value::Text(text)),
                    _ => key.parse(&text),
                }
            }
        };
        Some(value.map(|value| save.edit(project, *key, value)))
    }

    /// `question`'s form, every field at its default.
    pub(crate) fn question(question: &Question) -> Self {
        let target = Target::Question {
            id: question.id.clone(),
            connector: question.connector.clone(),
        };
        Self::open(target, question.title.clone(), question.form.clone())
    }

    fn open(target: Target, summary: String, spec: FormSpec) -> Self {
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
            target,
            summary,
            details: Vec::new(),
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

/// What a form does when a key closes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Send this.
    Send(Command),
    /// Go to this permission request in its room.
    Show(PermissionId),
    /// Make this change to the settings.
    Edit(Edit),
}

/// What a key does while a form is open: what comes of it when it
/// closes the form.
pub(crate) fn key(open: &mut Option<OpenForm>, key: KeyEvent) -> Option<Outcome> {
    let form = open.as_mut()?;
    let count = form.fields.len();
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    if let Target::Permission { id } = &form.target {
        let id = id.clone();
        let chosen = match form.answers.first() {
            Some(Answer::Choice(i)) => PERMISSION.get(*i).copied(),
            _ => None,
        };
        let decide = |open: &mut Option<OpenForm>, decision| {
            *open = None;
            Some(Outcome::Send(Command::Resolve {
                permission: id.clone(),
                decision,
            }))
        };
        match (key.code, chosen) {
            (KeyCode::Char('y'), _) | (KeyCode::Enter, Some("yes")) => {
                return decide(open, Decision::Approve);
            }
            (KeyCode::Char('a'), _) | (KeyCode::Enter, Some("always")) => {
                return decide(open, Decision::Always);
            }
            (KeyCode::Char('n'), _) | (KeyCode::Enter, Some("no")) => {
                return decide(open, Decision::Deny);
            }
            (KeyCode::Char('d'), _) | (KeyCode::Enter, Some("details")) => {
                *open = None;
                return Some(Outcome::Show(id));
            }
            _ => {}
        }
    }
    match key.code {
        KeyCode::Esc => *open = None,
        KeyCode::Enter if matches!(form.target, Target::Setting { .. }) => match form.edit()? {
            Ok(edit) => {
                *open = None;
                return Some(Outcome::Edit(edit));
            }
            Err(why) => form.error = Some(why),
        },
        KeyCode::Enter => match form.answers() {
            Ok(answers) => {
                let form = open.take()?;
                return Some(Outcome::Send(match form.target {
                    Target::Action {
                        action,
                        project,
                        args,
                        member,
                    } => Command::Invoke {
                        action,
                        context: Context {
                            project,
                            args,
                            answers,
                            member,
                        },
                    },
                    Target::Question { id, connector } => Command::Answer {
                        question: id,
                        connector,
                        answers,
                    },
                    // Enter is handled above for permissions and settings.
                    Target::Permission { .. } | Target::Setting { .. } => return None,
                }));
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
