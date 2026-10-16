//! The hint bar: the few keys worth knowing, on the bottom line.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use crate::theme::Theme;

/// One hint: keys and what they do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    /// The keys, as help writes them: `j/Down`, `ctrl-h`.
    pub keys: String,
    /// What they do, in a word or two.
    pub label: &'static str,
}

/// Hints right-aligned, `keys label` separated by a quiet `·`.
#[derive(Debug, Clone, Copy)]
pub struct HintBar<'a> {
    hints: &'a [Hint],
    theme: &'a Theme,
}

impl<'a> HintBar<'a> {
    /// A bar of `hints` in `theme`.
    pub fn new(hints: &'a [Hint], theme: &'a Theme) -> Self {
        Self { hints, theme }
    }
}

impl Widget for HintBar<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let mut spans = Vec::new();
        for (i, hint) in self.hints.iter().enumerate() {
            if i > 0 {
                spans.push(Span::styled(" · ", self.theme.separator));
            }
            spans.push(Span::styled(hint.keys.clone(), self.theme.text));
            spans.push(Span::styled(
                format!(" {}", hint.label),
                self.theme.text_subtle,
            ));
        }
        Line::from(spans).right_aligned().render(area, buf);
    }
}
