//! A text shown as it is, such as a command or what it printed: its own
//! line breaks and indentation kept, wrapped to fit rather than cut, and
//! nothing read as markup. Taller than where it is drawn, it shows its
//! top, or its end (output says the most at its end), and says how much
//! is above or below.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Widget};
use textwrap::{Options, WordSplitter};

use crate::theme::Theme;

/// How many columns a tab takes.
const TAB: &str = "    ";

/// `text` wrapped to `width` columns, its own line breaks and indentation
/// kept and words too long for a line broken.
///
/// ```
/// use gc_ui::verbatim::lines;
///
/// assert_eq!(lines("cargo test\n  -p gc-app", 40), ["cargo test", "  -p gc-app"]);
/// assert_eq!(lines("abcdefgh", 3), ["abc", "def", "gh"]);
/// ```
pub fn lines(text: &str, width: u16) -> Vec<String> {
    let options = Options::new(usize::from(width.max(1)))
        .word_splitter(WordSplitter::NoHyphenation)
        .break_words(true);
    text.replace('\t', TAB)
        .lines()
        .flat_map(|line| {
            if line.trim().is_empty() {
                vec![String::new()]
            } else {
                textwrap::wrap(line, &options)
                    .into_iter()
                    .map(|l| l.into_owned())
                    .collect()
            }
        })
        .collect()
}

/// A text as it is, wrapped to its area.
#[derive(Debug, Clone, Copy)]
pub struct Verbatim<'a> {
    text: &'a str,
    style: Style,
    tail: bool,
    scroll: usize,
    theme: &'a Theme,
}

impl<'a> Verbatim<'a> {
    /// `text` in `style`, from its top, in `theme`.
    pub fn new(text: &'a str, style: Style, theme: &'a Theme) -> Self {
        Self {
            text,
            style,
            tail: false,
            scroll: 0,
            theme,
        }
    }

    /// Shows its end when it is taller than its area, `scroll` lines up
    /// from there.
    pub fn tail(mut self, scroll: usize) -> Self {
        self.tail = true;
        self.scroll = scroll;
        self
    }
}

/// The lines of `all` that fit `rows` rows, from the end `scroll` lines
/// up when `tail`, else from the top: how many are left out above, how
/// many are shown, and how many are left out below. A row goes to saying
/// so on each side something is left out.
fn window(all: usize, rows: usize, tail: bool, scroll: usize) -> (usize, usize, usize) {
    if all <= rows {
        return (0, all, 0);
    }
    let top = rows.saturating_sub(1);
    let below = if tail { scroll } else { all };
    let shown = rows.saturating_sub(1 + usize::from(below > 0));
    if below + shown >= all {
        // Scrolled up to the top, or not from the end at all.
        return (0, top, all - top);
    }
    (all - below - shown, shown, below)
}

impl Widget for Verbatim<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let all = lines(self.text, area.width);
        let rows = usize::from(area.height);
        let (above, shown, below) = window(all.len(), rows, self.tail, self.scroll);
        let note = |n: usize, arrow: &str| {
            let s = if n == 1 { "" } else { "s" };
            Line::styled(format!("{arrow} {n} more line{s}"), self.theme.text_subtle)
        };
        let mut out = Vec::with_capacity(rows);
        if above > 0 {
            out.push(note(above, "↑"));
        }
        out.extend(
            all.into_iter()
                .skip(above)
                .take(shown)
                .map(|l| Line::styled(l, self.style)),
        );
        if below > 0 {
            out.push(note(below, "↓"));
        }
        Paragraph::new(out).render(area, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(text: &str, height: u16, tail: Option<usize>) -> Vec<String> {
        let theme = Theme::default();
        let mut buf = Buffer::empty(Rect::new(0, 0, 16, height));
        let widget = Verbatim::new(text, Style::new(), &theme);
        let widget = match tail {
            Some(scroll) => widget.tail(scroll),
            None => widget,
        };
        widget.render(buf.area, &mut buf);
        (0..height)
            .map(|y| {
                (0..16)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }

    const TEN: &str = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10";

    #[test]
    fn a_text_that_fits_shows_whole() {
        assert_eq!(drawn("a\n\n  b", 4, None), ["a", "", "  b", ""]);
    }

    #[test]
    fn from_the_top_it_says_what_is_below() {
        assert_eq!(drawn(TEN, 4, None), ["1", "2", "3", "↓ 7 more lines"]);
    }

    #[test]
    fn from_the_end_it_says_what_is_above_and_scrolls_up() {
        assert_eq!(drawn(TEN, 4, Some(0)), ["↑ 7 more lines", "8", "9", "10"]);
        assert_eq!(
            drawn(TEN, 4, Some(2)),
            ["↑ 6 more lines", "7", "8", "↓ 2 more lines"]
        );
        assert_eq!(
            drawn(TEN, 4, Some(99)),
            ["1", "2", "3", "↓ 7 more lines"],
            "no further than the top"
        );
    }
}
