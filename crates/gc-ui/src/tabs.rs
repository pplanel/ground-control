//! The tab bar at the top of a room.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use crate::theme::Theme;

/// Tab labels side by side, the current one bright on the selection
/// color, the rest quiet.
///
/// ```text
///  Chat  · Issues · Workflows · Linear
/// ```
#[derive(Debug, Clone, Copy)]
pub struct TabBar<'a> {
    labels: &'a [String],
    current: usize,
    theme: &'a Theme,
}

impl<'a> TabBar<'a> {
    /// A bar of `labels` with `current` lit, in `theme`.
    pub fn new(labels: &'a [String], current: usize, theme: &'a Theme) -> Self {
        Self {
            labels,
            current,
            theme,
        }
    }
}

impl Widget for TabBar<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let theme = self.theme;
        let mut spans = Vec::new();
        for (i, label) in self.labels.iter().enumerate() {
            if i > 0 {
                spans.push(Span::styled("·", theme.separator));
            }
            let style = if i == self.current {
                Style::new()
                    .fg(theme.text_strong)
                    .bg(theme.selection)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::new().fg(theme.text_subtle)
            };
            spans.push(Span::styled(format!(" {label} "), style));
        }
        Line::from(spans).render(area, buf);
    }
}
