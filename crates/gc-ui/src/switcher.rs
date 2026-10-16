//! The room switcher: type to find a room, Enter to go.

use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph, Widget};
use unicode_width::UnicodeWidthStr;

use crate::text::truncate;
use crate::theme::Theme;

/// The most rooms the switcher lists at once.
const SHOWN: usize = 12;
/// How wide the box is, unless the screen is narrower.
const WIDTH: u16 = 56;

/// One room the switcher offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitcherRow {
    /// Its name, such as `claude-mesh` or `@Liet`.
    pub label: String,
    /// What it is, quietly: `project`, `view`, `direct`, `new direct`.
    pub kind: String,
}

/// A centered box: a `❯` prompt with what is typed, then the rooms that
/// match, best first, the selected one lit. It clears what is under it.
#[derive(Debug, Clone, Copy)]
pub struct Switcher<'a> {
    query: &'a str,
    rows: &'a [SwitcherRow],
    selected: usize,
    theme: &'a Theme,
}

impl<'a> Switcher<'a> {
    /// A switcher showing `rows` for `query`, `selected` lit, in `theme`.
    pub fn new(query: &'a str, rows: &'a [SwitcherRow], selected: usize, theme: &'a Theme) -> Self {
        Self {
            query,
            rows,
            selected,
            theme,
        }
    }
}

impl Widget for Switcher<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let theme = self.theme;
        let shown = self.rows.len().clamp(1, SHOWN);
        let height = u16::try_from(shown).unwrap_or(u16::MAX) + 6;
        let [column] = Layout::horizontal([Constraint::Length(WIDTH.min(area.width))])
            .flex(Flex::Center)
            .areas(area);
        let [boxed] = Layout::vertical([Constraint::Length(height.min(area.height))])
            .flex(Flex::Center)
            .areas(column);
        let inner_width = usize::from(boxed.width.saturating_sub(6));

        // Keep the selection in view when it is past the first page.
        let first = self.selected.saturating_sub(SHOWN - 1);
        let mut lines = vec![
            Line::from(vec![
                Span::styled("❯ ", theme.secondary),
                Span::styled(self.query.to_string(), theme.text_strong),
                Span::styled(" ", Style::new().add_modifier(Modifier::REVERSED)),
            ]),
            Line::raw(""),
        ];
        if self.rows.is_empty() {
            lines.push(Line::styled("no room matches", theme.offline));
        }
        for (i, row) in self.rows.iter().enumerate().skip(first).take(SHOWN) {
            let kind_width = row.kind.width();
            let label = truncate(&row.label, inner_width.saturating_sub(kind_width + 2));
            let gap = inner_width.saturating_sub(label.width() + kind_width);
            let style = if i == self.selected {
                Style::new()
                    .fg(theme.text_strong)
                    .bg(theme.selection)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::new().fg(theme.text)
            };
            lines.push(Line::from(vec![
                Span::styled(label, style),
                Span::styled(" ".repeat(gap), style),
                Span::styled(row.kind.clone(), style.fg(theme.text_subtle)),
            ]));
        }
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(theme.primary)
            .title(Line::styled(" rooms ", theme.text_subtle))
            .title_bottom(Line::styled(" enter go · esc close ", theme.text_subtle).right_aligned())
            .padding(Padding::new(2, 2, 1, 1))
            .style(Style::new().bg(theme.background));
        Clear.render(boxed, buf);
        Paragraph::new(lines).block(block).render(boxed, buf);
    }
}
