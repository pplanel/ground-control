//! The keys overlay: every binding, in a box over the screen.

use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph, Widget};
use unicode_width::UnicodeWidthStr;

use crate::theme::Theme;

/// One line of help: keys and what they do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpRow {
    /// The keys, as help writes them: `j/Down`, `ctrl-w l`, `:q`.
    pub keys: String,
    /// What they do.
    pub text: String,
}

/// A centered box listing `rows`, keys in a column on the left. It clears
/// what is under it, so it reads as a layer over the screen.
#[derive(Debug, Clone, Copy)]
pub struct KeyHelp<'a> {
    rows: &'a [HelpRow],
    theme: &'a Theme,
    title: &'a str,
    footer: &'a str,
}

impl<'a> KeyHelp<'a> {
    /// The keys overlay for `rows` in `theme`.
    pub fn new(rows: &'a [HelpRow], theme: &'a Theme) -> Self {
        Self {
            rows,
            theme,
            title: "keys",
            footer: "? or esc to close",
        }
    }

    /// The same box for other pairs, titled `title`, with `footer` saying
    /// how to close it.
    pub fn titled(mut self, title: &'a str, footer: &'a str) -> Self {
        self.title = title;
        self.footer = footer;
        self
    }
}

impl Widget for KeyHelp<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let theme = self.theme;
        let keys_width = self.rows.iter().map(|r| r.keys.width()).max().unwrap_or(0);
        let text_width = self.rows.iter().map(|r| r.text.width()).max().unwrap_or(0);
        // Two columns with a gap, plus border and padding on each side.
        let width = (keys_width + 2 + text_width + 6) as u16;
        let height = self.rows.len() as u16 + 4;
        let [column] = Layout::horizontal([Constraint::Length(width)])
            .flex(Flex::Center)
            .areas(area);
        let [boxed] = Layout::vertical([Constraint::Length(height)])
            .flex(Flex::Center)
            .areas(column);

        let lines: Vec<Line> = self
            .rows
            .iter()
            .map(|row| {
                Line::from(vec![
                    Span::styled(format!("{:<keys_width$}  ", row.keys), theme.text_strong),
                    Span::styled(row.text.as_str(), theme.text),
                ])
            })
            .collect();
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(theme.separator)
            .title(Line::styled(format!(" {} ", self.title), theme.text_subtle))
            .title_bottom(
                Line::styled(format!(" {} ", self.footer), theme.text_subtle).right_aligned(),
            )
            .padding(Padding::new(2, 2, 1, 1))
            .style(Style::new().bg(theme.background));
        Clear.render(boxed, buf);
        Paragraph::new(lines).block(block).render(boxed, buf);
    }
}
