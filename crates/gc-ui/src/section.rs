//! Section headings: a title and a rule to the edge, as Crush draws them.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;
use unicode_width::UnicodeWidthStr;

use crate::theme::Theme;

const RULE: &str = "─";

/// A one-line heading such as `Rooms ─────────`.
#[derive(Debug, Clone, Copy)]
pub struct Section<'a> {
    title: &'a str,
    theme: &'a Theme,
}

impl<'a> Section<'a> {
    /// A heading titled `title`.
    pub fn new(title: &'a str, theme: &'a Theme) -> Self {
        Self { title, theme }
    }
}

impl Widget for Section<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let fill = (area.width as usize).saturating_sub(self.title.width() + 1);
        let mut spans = vec![Span::styled(self.title, self.theme.text_subtle)];
        if fill > 0 {
            spans.push(Span::raw(" "));
            spans.push(Span::styled(RULE.repeat(fill), self.theme.separator));
        }
        Line::from(spans).render(area, buf);
    }
}
