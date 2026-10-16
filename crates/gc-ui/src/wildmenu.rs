//! The wildmenu: what Tab can complete to, on the bottom line.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

use crate::theme::Theme;

/// Candidates side by side, the current one highlighted, as vim's
/// wildmenu shows them. When they don't all fit, the line starts late
/// enough to keep the current one in view.
#[derive(Debug, Clone, Copy)]
pub struct Wildmenu<'a> {
    labels: &'a [&'a str],
    current: usize,
    theme: &'a Theme,
}

impl<'a> Wildmenu<'a> {
    /// A wildmenu of `labels` with `current` highlighted, in `theme`.
    pub fn new(labels: &'a [&'a str], current: usize, theme: &'a Theme) -> Self {
        Self {
            labels,
            current,
            theme,
        }
    }
}

/// Columns between candidates.
const GAP: usize = 2;

impl Widget for Wildmenu<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let width = |label: &str| Span::raw(format!(" {label} ")).width();
        // The first candidate shown: as early as the current one allows.
        let mut first = 0;
        let span_of = |from: usize, to: usize| -> usize {
            self.labels[from..=to]
                .iter()
                .map(|l| width(l) + GAP)
                .sum::<usize>()
                - GAP
        };
        while first < self.current && span_of(first, self.current) > usize::from(area.width) {
            first += 1;
        }
        let mut spans = Vec::new();
        for (i, label) in self.labels.iter().enumerate().skip(first) {
            if i > first {
                spans.push(Span::raw(" ".repeat(GAP)));
            }
            let style = if i == self.current {
                Style::new()
                    .fg(self.theme.text_strong)
                    .bg(self.theme.selection)
            } else {
                Style::new().fg(self.theme.text_subtle)
            };
            spans.push(Span::styled(format!(" {label} "), style));
        }
        Line::from(spans).render(area, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(labels: &[&str], current: usize, width: u16) -> String {
        let theme = Theme::default();
        let mut buf = Buffer::empty(Rect::new(0, 0, width, 1));
        Wildmenu::new(labels, current, &theme).render(buf.area, &mut buf);
        buf.content()
            .iter()
            .map(|c| c.symbol())
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    #[test]
    fn candidates_sit_side_by_side() {
        assert_eq!(line(&["@liet", "@rooms"], 0, 40), " @liet    @rooms");
    }

    #[test]
    fn a_late_current_candidate_stays_in_view() {
        let labels = ["@aaaaaaaa", "@bbbbbbbb", "@cccccccc"];
        assert_eq!(line(&labels, 2, 26), " @bbbbbbbb    @cccccccc");
    }
}
