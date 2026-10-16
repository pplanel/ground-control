//! A list of pairs: a strong left column and a quiet right one.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};
use unicode_width::UnicodeWidthStr;

use crate::text::truncate;
use crate::theme::Theme;

/// One pair, such as keys and what they do (`gar`, `re-run CI`), or a
/// connector and what it brings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pair {
    /// The left column, strong.
    pub key: String,
    /// The right column, quiet.
    pub value: String,
}

/// Pairs one per line, the left column padded to the widest, the right
/// one cut to fit.
///
/// ```text
/// gar        re-run CI
/// /approve   approve the selected request
/// ```
#[derive(Debug, Clone, Copy)]
pub struct Pairs<'a> {
    pairs: &'a [Pair],
    theme: &'a Theme,
}

impl<'a> Pairs<'a> {
    /// A list of `pairs` in `theme`.
    pub fn new(pairs: &'a [Pair], theme: &'a Theme) -> Self {
        Self { pairs, theme }
    }
}

impl Widget for Pairs<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let left = self.pairs.iter().map(|p| p.key.width()).max().unwrap_or(0);
        let room = usize::from(area.width).saturating_sub(left + 2);
        let lines: Vec<Line> = self
            .pairs
            .iter()
            .map(|pair| {
                Line::from(vec![
                    Span::styled(format!("{:<left$}  ", pair.key), self.theme.text_strong),
                    Span::styled(truncate(&pair.value, room), self.theme.text_subtle),
                ])
            })
            .collect();
        Paragraph::new(lines).render(area, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_left_column_lines_up_and_the_right_one_is_cut() {
        let pairs = [
            ("gar", "re-run CI"),
            ("/approve", "approve the selected request"),
        ]
        .map(|(key, value)| Pair {
            key: key.into(),
            value: value.into(),
        });
        let theme = Theme::default();
        let mut buf = Buffer::empty(Rect::new(0, 0, 24, 2));
        Pairs::new(&pairs, &theme).render(buf.area, &mut buf);
        let line = |y: u16| {
            (0..24)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
        };
        assert_eq!(line(0).trim_end(), "gar       re-run CI");
        assert_eq!(line(1), "/approve  approve the s…");
    }
}
