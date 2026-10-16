//! A connector's form, drawn by the app.

use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph, Widget};
use unicode_width::UnicodeWidthStr;

use crate::theme::Theme;

/// How wide the box is, unless the screen is narrower.
const WIDTH: u16 = 64;

/// A field's answer, as the form shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormValue {
    /// Text being written.
    Text(String),
    /// The option picked.
    Choice(String),
    /// Yes or no.
    Toggle(bool),
}

/// One row of the form: a label and its answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormRow {
    /// What it asks, such as `Branch`.
    pub label: String,
    /// The answer so far.
    pub value: FormValue,
}

/// A centered box titled with the action, a row per field with the one
/// in focus lit, the keys at the bottom, and what is wrong, if anything.
#[derive(Debug, Clone, Copy)]
pub struct FormView<'a> {
    title: &'a str,
    rows: &'a [FormRow],
    focus: usize,
    error: Option<&'a str>,
    detail: &'a [String],
    keys: &'a str,
    theme: &'a Theme,
}

impl<'a> FormView<'a> {
    /// The form titled `title` with `rows`, `focus` lit, in `theme`.
    pub fn new(title: &'a str, rows: &'a [FormRow], focus: usize, theme: &'a Theme) -> Self {
        Self {
            title,
            rows,
            focus,
            error: None,
            detail: &[],
            keys: "tab next · ←→ pick · space flip · enter run · esc cancel",
            theme,
        }
    }

    /// Lines shown above the fields, such as what a request asks for.
    pub fn detail(mut self, lines: &'a [String]) -> Self {
        self.detail = lines;
        self
    }

    /// The keys line at the bottom, in place of the form's usual one.
    pub fn keys(mut self, keys: &'a str) -> Self {
        self.keys = keys;
        self
    }

    /// What keeps the form from going, shown under it.
    pub fn error(mut self, error: Option<&'a str>) -> Self {
        self.error = error;
        self
    }

    fn value(&self, value: &FormValue, focused: bool) -> Vec<Span<'static>> {
        let theme = self.theme;
        match value {
            FormValue::Text(text) => {
                let mut spans = vec![Span::styled(text.clone(), theme.text_strong)];
                if focused {
                    spans.push(Span::styled(
                        " ",
                        Style::new().add_modifier(Modifier::REVERSED),
                    ));
                }
                spans
            }
            FormValue::Choice(option) => vec![
                Span::styled("‹ ", theme.text_subtle),
                Span::styled(option.clone(), theme.text_strong),
                Span::styled(" ›", theme.text_subtle),
            ],
            FormValue::Toggle(on) => vec![Span::styled(
                if *on { "[x] yes" } else { "[ ] no" },
                theme.text_strong,
            )],
        }
    }
}

impl Widget for FormView<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let theme = self.theme;
        let label_width = self.rows.iter().map(|r| r.label.width()).max().unwrap_or(0);
        let rows = u16::try_from(self.rows.len()).unwrap_or(u16::MAX);
        let detail = u16::try_from(self.detail.len()).unwrap_or(u16::MAX);
        let detail_gap = u16::from(detail > 0);
        let height = rows + detail + detail_gap + 6 + u16::from(self.error.is_some());
        let [column] = Layout::horizontal([Constraint::Length(WIDTH.min(area.width))])
            .flex(Flex::Center)
            .areas(area);
        let [boxed] = Layout::vertical([Constraint::Length(height.min(area.height))])
            .flex(Flex::Center)
            .areas(column);

        let mut lines: Vec<Line> = self
            .detail
            .iter()
            .map(|line| Line::styled(line.clone(), theme.text))
            .collect();
        if detail > 0 {
            lines.push(Line::raw(""));
        }
        lines.extend(self.rows.iter().enumerate().map(|(i, row)| {
            let focused = i == self.focus;
            let marker = if focused { "❯ " } else { "  " };
            let label_style = if focused {
                Style::new()
                    .fg(theme.text_strong)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::new().fg(theme.text_subtle)
            };
            let mut spans = vec![
                Span::styled(marker, theme.secondary),
                Span::styled(format!("{:<label_width$}  ", row.label), label_style),
            ];
            spans.extend(self.value(&row.value, focused));
            Line::from(spans)
        }));
        lines.push(Line::raw(""));
        lines.push(Line::styled(self.keys.to_string(), theme.text_subtle));
        if let Some(error) = self.error {
            lines.push(Line::styled(error.to_string(), theme.error));
        }
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(theme.primary)
            .title(Line::styled(format!(" {} ", self.title), theme.text_strong))
            .padding(Padding::new(2, 2, 1, 1))
            .style(Style::new().bg(theme.background));
        Clear.render(boxed, buf);
        Paragraph::new(lines).block(block).render(boxed, buf);
    }
}
