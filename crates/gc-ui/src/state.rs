//! A room's state at a glance: labelled values, each drawn by what it is.

use gc_domain::member::Presence;
use gc_domain::project::CiState;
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
    pub label: &'static str,
    /// The value, typed so the panel can style it.
    pub value: StateValue,
}

/// A value, by kind. The panel picks icon and color from the kind, so
/// callers say what a value means, not how it looks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateValue {
    /// Plain text.
    Text(String),
    /// A CI state, with its marker.
    Ci(CiState),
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
            StateValue::Ci(ci) => vec![
                ci.span(theme),
                Span::styled(format!(" {}", ci_word(*ci)), ci.style(theme)),
            ],
            StateValue::Presence(p) => {
                vec![
                    p.span(theme),
                    Span::styled(format!(" {}", presence_word(*p)), theme.text),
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

fn ci_word(ci: CiState) -> &'static str {
    match ci {
        CiState::Unknown => "unknown",
        CiState::Running => "running",
        CiState::Passing => "passing",
        CiState::Failing => "failing",
    }
}

fn presence_word(presence: Presence) -> &'static str {
    match presence {
        Presence::Working => "working",
        Presence::Waiting => "waiting for you",
        Presence::Idle => "idle",
        Presence::Done => "done",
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
