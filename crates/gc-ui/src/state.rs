//! A room's state at a glance: labelled values, each drawn by what it is.

use gc_domain::member::Presence;
use gc_domain::signal::Value;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};
use unicode_width::UnicodeWidthStr;

use crate::marker::Marker;
use crate::theme::Theme;

/// One labelled value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateRow {
    /// What the value is, such as `branch`.
    pub label: String,
    /// The value, typed so the panel can style it.
    pub value: StateValue,
}

/// A value, by kind. The panel picks icon and color from the kind, so
/// callers say what a value means, not how it looks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateValue {
    /// Plain text.
    Text(String),
    /// A connector's signal, drawn by what its value means.
    Signal(Value),
    /// An agent's presence, with its marker.
    Presence(Presence),
    /// A count; in the attention color when it asks for action.
    Count {
        /// How many.
        n: usize,
        /// Whether a non-zero count calls for action.
        attention: bool,
    },
}

/// Rows of `label  value`, labels in a quiet column.
#[derive(Debug, Clone, Copy)]
pub struct StatePanel<'a> {
    rows: &'a [StateRow],
    theme: &'a Theme,
}

impl<'a> StatePanel<'a> {
    /// A panel of `rows` in `theme`.
    pub fn new(rows: &'a [StateRow], theme: &'a Theme) -> Self {
        Self { rows, theme }
    }

    fn value(&self, value: &StateValue) -> Vec<Span<'static>> {
        let theme = self.theme;
        match value {
            StateValue::Text(text) => vec![Span::styled(text.clone(), theme.text)],
            StateValue::Signal(Value::Status { tone, text }) => vec![
                tone.span(theme),
                Span::styled(format!(" {text}"), tone.style(theme)),
            ],
            StateValue::Signal(Value::Count(n)) => {
                vec![Span::styled(n.to_string(), theme.text)]
            }
            StateValue::Signal(Value::Text(text)) => {
                vec![Span::styled(text.clone(), theme.text)]
            }
            StateValue::Presence(p) => {
                vec![
                    p.span(theme),
                    Span::styled(format!(" {}", presence_word(p)), theme.text),
                ]
            }
            StateValue::Count { n, attention } => {
                let style = if *attention && *n > 0 {
                    Style::new()
                        .fg(theme.attention)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::new().fg(theme.text)
                };
                vec![Span::styled(n.to_string(), style)]
            }
        }
    }
}

/// `presence` in words; a tool being run with what it runs on, such as
/// `running Bash · cargo test`.
pub fn presence_word(presence: &Presence) -> String {
    match presence {
        Presence::Working => "working".into(),
        Presence::Typing => "typing".into(),
        Presence::Running(tool) if tool.summary.is_empty() => format!("running {}", tool.name),
        Presence::Running(tool) => format!("running {} · {}", tool.name, tool.summary),
        Presence::Waiting => "waiting for you".into(),
        Presence::Idle => "idle".into(),
        Presence::Done => "done".into(),
        Presence::Gone => "gone".into(),
    }
}

impl Widget for StatePanel<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let label_width = self.rows.iter().map(|r| r.label.width()).max().unwrap_or(0);
        let lines: Vec<Line> = self
            .rows
            .iter()
            .map(|row| {
                let mut spans = vec![Span::styled(
                    format!("{:<label_width$}  ", row.label),
                    self.theme.text_subtle,
                )];
                spans.extend(self.value(&row.value));
                Line::from(spans)
            })
            .collect();
        Paragraph::new(lines).render(area, buf);
    }
}
