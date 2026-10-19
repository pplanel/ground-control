//! A project in a few lines: its name in a gradient, where its logo will
//! go, and beside it what its README says it is.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};
use unicode_truncate::UnicodeTruncateStr;
use unicode_width::UnicodeWidthStr;

use crate::gradient;
use crate::prose;
use crate::theme::Theme;

/// The most lines the text takes; what is longer is cut, ending in `…`.
pub const MAX_LINES: usize = 4;

/// Below this many columns for the text beside the name, the name goes
/// above it instead.
const TEXT_MIN: u16 = 32;

/// The columns between the name and the text.
const GAP: u16 = 3;

/// The name, in a gradient, and beside it a text in markdown, up to
/// [`MAX_LINES`] lines; on a narrow screen the name goes above it.
///
/// ```text
/// ground-control   A terminal command center shaped like a chat lobby.
///                  Every project is a room, its control room: …
/// ```
#[derive(Debug, Clone, Copy)]
pub struct Intro<'a> {
    name: &'a str,
    text: &'a str,
    theme: &'a Theme,
}

impl<'a> Intro<'a> {
    /// `name` introduced by `text`, in markdown, in `theme`.
    pub fn new(name: &'a str, text: &'a str, theme: &'a Theme) -> Self {
        Self { name, text, theme }
    }

    /// How many rows it takes at `width` columns.
    ///
    /// ```
    /// use gc_ui::{Theme, intro::Intro};
    ///
    /// let theme = Theme::default();
    /// let intro = Intro::new("airshell", "SSH between nearby Macs.", &theme);
    /// assert_eq!(intro.height(100), 1);
    /// assert_eq!(intro.height(30), 2, "the name above, the text below");
    /// ```
    pub fn height(&self, width: u16) -> u16 {
        let (beside, text_width) = self.split(width);
        let lines = self.lines(text_width).len();
        u16::try_from(lines).unwrap_or(u16::MAX) + u16::from(!beside)
    }

    /// Whether the text goes beside the name, and how wide it is.
    fn split(&self, width: u16) -> (bool, u16) {
        let name = u16::try_from(self.name.width()).unwrap_or(u16::MAX);
        let beside = width.saturating_sub(name.saturating_add(GAP));
        if beside >= TEXT_MIN {
            (true, beside)
        } else {
            (false, width)
        }
    }

    /// The text wrapped to `width`, cut to [`MAX_LINES`].
    fn lines(&self, width: u16) -> Vec<Line<'static>> {
        let mut lines = prose::lines(self.text, width, self.theme);
        if lines.len() > MAX_LINES {
            lines.truncate(MAX_LINES);
            if let Some(last) = lines.last_mut() {
                *last = ellipsized(last, usize::from(width));
            }
        }
        lines
    }
}

/// `line` with `…` at its end, cut so that it fits in `width`.
fn ellipsized(line: &Line<'static>, width: usize) -> Line<'static> {
    let mut room = width.saturating_sub(1);
    let mut spans = Vec::new();
    for span in &line.spans {
        if room == 0 {
            break;
        }
        let content = span.content.unicode_truncate(room).0.to_string();
        room = room.saturating_sub(content.width());
        spans.push(Span::styled(content, span.style));
    }
    let style = spans.last().map(|s| s.style).unwrap_or_default();
    spans.push(Span::styled("…", style));
    Line::from(spans)
}

impl Widget for Intro<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let name: Vec<Span> = gradient::spans(self.name, self.theme.secondary, self.theme.primary)
            .into_iter()
            .map(|s| s.patch_style(Modifier::BOLD))
            .collect();
        let (beside, text_width) = self.split(area.width);
        Line::from(name).render(area, buf);
        let text = if beside {
            Rect {
                x: area.right() - text_width,
                width: text_width,
                ..area
            }
        } else {
            Rect {
                y: area.y.saturating_add(1),
                height: area.height.saturating_sub(1),
                ..area
            }
        };
        Paragraph::new(self.lines(text_width)).render(text, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(name: &str, text: &str, width: u16, height: u16) -> Vec<String> {
        let theme = Theme::default();
        let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
        Intro::new(name, text, &theme).render(buf.area, &mut buf);
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }

    #[test]
    fn the_text_goes_beside_the_name_and_is_cut_after_four_lines() {
        let text = "one two three four five six seven eight nine ten eleven twelve \
                    thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty";
        let theme = Theme::default();
        let intro = Intro::new("gc", text, &theme);
        assert_eq!(intro.height(5 + 32), 4);
        let lines = drawn("gc", text, 5 + 32, 4);
        assert_eq!(lines[0], "gc   one two three four five six");
        assert!(lines[3].ends_with('…'), "{lines:?}");
        assert!(lines[3].width() <= 37);
    }

    #[test]
    fn a_narrow_screen_puts_the_name_above() {
        let lines = drawn("airshell", "SSH between nearby Macs.", 30, 2);
        assert_eq!(lines, ["airshell", "SSH between nearby Macs."]);
    }
}
