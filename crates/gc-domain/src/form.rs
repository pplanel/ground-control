//! Forms: what a connector asks before an action runs.
//!
//! A connector never draws: it declares the fields it needs
//! ([`FormSpec`]), the app shows them in its own popup with its own keys,
//! and the answers travel with the action in its
//! [`Context`](crate::action::Context). The same shape could carry an
//! MCP server's elicitation.

use std::collections::BTreeMap;

use crate::id::{ProjectId, QuestionId};

/// What an action asks, in order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FormSpec {
    /// Its fields, top to bottom.
    pub fields: Vec<Field>,
}

/// One question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// Its name in the answers, such as `branch`.
    pub name: String,
    /// How the form labels it, such as `Branch`.
    pub label: String,
    /// What kind of answer, with its default.
    pub kind: FieldKind,
}

/// What kind of answer a field takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldKind {
    /// Free text; an empty answer isn't accepted when `required`.
    Text {
        /// What it starts with.
        default: String,
        /// Whether it must not be empty.
        required: bool,
    },
    /// One of a few options.
    Choice {
        /// The options, in order.
        options: Vec<String>,
        /// The option it starts on.
        default: usize,
    },
    /// Yes or no.
    Toggle {
        /// What it starts as.
        default: bool,
    },
}

/// The answers to a form, by field name, as text: a choice is its
/// option, a toggle `true` or `false`.
pub type Answers = BTreeMap<String, String>;

impl Field {
    /// A text field.
    pub fn text(name: &str, label: &str, default: &str, required: bool) -> Self {
        Self {
            name: name.into(),
            label: label.into(),
            kind: FieldKind::Text {
                default: default.into(),
                required,
            },
        }
    }

    /// A choice among `options`, starting on the first.
    pub fn choice(name: &str, label: &str, options: &[&str]) -> Self {
        Self {
            name: name.into(),
            label: label.into(),
            kind: FieldKind::Choice {
                options: options.iter().map(ToString::to_string).collect(),
                default: 0,
            },
        }
    }

    /// A yes or no.
    pub fn toggle(name: &str, label: &str, default: bool) -> Self {
        Self {
            name: name.into(),
            label: label.into(),
            kind: FieldKind::Toggle { default },
        }
    }
}

/// A question a connector asks while it works, waiting for an answer:
/// a title and a form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// Its id; the answer goes back with it.
    pub id: QuestionId,
    /// The connector asking, which gets the answer.
    pub connector: String,
    /// What it asks, in a line, such as `Deploy release.yml to production?`.
    pub title: String,
    /// The project it is about, if one: its overview lists it with what
    /// needs you.
    pub project: Option<ProjectId>,
    /// What it needs to know.
    pub form: FormSpec,
}
