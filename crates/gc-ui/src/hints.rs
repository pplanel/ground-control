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

/// Hints right-aligned, `keys label` separated by a quiet `·`. Hints come
/// most important first, and those that don't fit are left out whole,
/// never cut; the last one (the way to every key, `? keys`) always stays.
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
        let Some((last, rest)) = self.hints.split_last() else {
            return;
        };
        let spans = |hint: &Hint| {
            [
                Span::styled(hint.keys.clone(), self.theme.text),
                Span::styled(format!(" {}", hint.label), self.theme.text_subtle),
            ]
        };
        let separator = Span::styled(" · ", self.theme.separator);
        let tail = spans(last);
        let mut room = usize::from(area.width).saturating_sub(tail.iter().map(Span::width).sum());
        let mut line = Vec::new();
        for hint in rest {
            let next = spans(hint);
            let width = next.iter().map(Span::width).sum::<usize>() + separator.width();
            if width > room {
                break;
            }
            room -= width;
            line.extend(next);
            line.push(separator.clone());
        }
        line.extend(tail);
        Line::from(line).right_aligned().render(area, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hints_that_dont_fit_are_left_out_whole() {
        let hints = [("j", "move"), ("enter", "open"), ("?", "keys")].map(|(keys, label)| Hint {
            keys: keys.into(),
            label,
        });
        let theme = Theme::default();
        let line = |width| {
            let mut buf = Buffer::empty(Rect::new(0, 0, width, 1));
            HintBar::new(&hints, &theme).render(buf.area, &mut buf);
            buf.content().iter().map(|c| c.symbol()).collect::<String>()
        };
        assert_eq!(line(30), "  j move · enter open · ? keys");
        assert_eq!(line(20), "     j move · ? keys", "? keys always stays");
    }
}
