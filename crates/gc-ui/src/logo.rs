//! The GROUND/CONTROL wordmark.
//!
//! [`Logo`] draws the compact form: two rows of diagonals, the version, the
//! word GROUND in half-block letters on a pink-to-purple gradient, CONTROL
//! letter-spaced under it on the same gradient (so each letter takes its
//! column's color), and a closing row of diagonals. [`small`] is the
//! one-line form for tight spaces.
//!
//! Letters follow the grammar of Crush's letterforms: three rows built as a
//! left column, a middle column repeated `m` times and a right column. With
//! `m = 2` each letter is four columns wide and GROUND fills 29 columns.

use std::iter::{once, repeat_n};

use ratatui::buffer::Buffer;
use ratatui::layout::{Rect, Size};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};
use unicode_width::UnicodeWidthStr;

use crate::gradient;
use crate::text::truncate;
use crate::theme::Theme;

const DIAGONAL: &str = "╱";
const WORD: &str = "GROUND";
const SUBTITLE: &str = "CONTROL";
const SMALL: (&str, &str) = ("Ground", "Control");
/// Inner width of each letter; letters are `M + 2` columns wide.
const M: usize = 2;

/// The compact wordmark as a widget, sized by [`Logo::size`].
///
/// ```
/// use gc_ui::{Theme, logo::Logo};
///
/// let theme = Theme::default();
/// let logo = Logo::new(&theme, "0.1.0");
/// assert_eq!((logo.size().width, logo.size().height), (29, 8));
/// ```
#[derive(Debug, Clone)]
pub struct Logo {
    lines: Vec<Line<'static>>,
}

impl Logo {
    /// The wordmark in `theme`'s colors, showing `version` top right.
    pub fn new(theme: &Theme, version: &str) -> Self {
        Self {
            lines: compact(theme, version),
        }
    }

    /// The area the wordmark needs.
    pub fn size(&self) -> Size {
        let width = self.lines.iter().map(Line::width).max().unwrap_or(0);
        Size::new(width as u16, self.lines.len() as u16)
    }
}

impl Widget for &Logo {
    fn render(self, area: Rect, buf: &mut Buffer) {
        Paragraph::new(self.lines.clone()).render(area, buf);
    }
}

/// One column of a letter: top, middle and bottom cells.
type Column = [char; 3];

/// The three rows of `letter`, `m + 2` columns wide.
fn glyph(letter: char, m: usize) -> [String; 3] {
    let mid = |c: Column, n: usize| repeat_n(c, n);
    let columns: Vec<Column> = match letter {
        'D' => once(['█', '█', '▀'])
            .chain(mid(['▀', ' ', '▀'], m))
            .chain(once(['▄', '█', ' ']))
            .collect(),
        'G' => once(['▄', '█', ' '])
            .chain(mid(['▀', ' ', '▀'], m.saturating_sub(1)))
            .chain([['▀', '▀', '▀'], ['▀', '█', '▀']])
            .collect(),
        'N' => once(['█', '█', '▀'])
            .chain(mid(['▀', ' ', ' '], m))
            .chain(once(['▄', '█', '▀']))
            .collect(),
        'O' => once(['▄', '█', ' '])
            .chain(mid(['▀', ' ', '▀'], m))
            .chain(once(['▄', '█', ' ']))
            .collect(),
        'R' => once(['█', '█', '▀'])
            .chain(mid(['▀', '▀', ' '], m))
            .chain(once(['▄', '▄', '▀']))
            .collect(),
        'U' => once(['█', '█', ' '])
            .chain(mid([' ', ' ', '▀'], m))
            .chain(once(['█', '█', ' ']))
            .collect(),
        other => panic!("no letterform for {other:?}"),
    };
    [0, 1, 2].map(|row| columns.iter().map(|c| c[row]).collect())
}

/// `word` in half-block letters, one space apart.
fn word_rows(word: &str) -> [String; 3] {
    let glyphs: Vec<[String; 3]> = word.chars().map(|c| glyph(c, M)).collect();
    [0, 1, 2].map(|row| {
        glyphs
            .iter()
            .map(|g| g[row].as_str())
            .collect::<Vec<_>>()
            .join(" ")
    })
}

/// `text` letter-spaced as widely as fits in `width`, centered.
fn letter_spaced(text: &str, width: usize) -> String {
    let letters: Vec<String> = text.chars().map(String::from).collect();
    let gap = width.saturating_sub(letters.len()) / letters.len().saturating_sub(1).max(1);
    let spaced = letters.join(&" ".repeat(gap));
    let left = width.saturating_sub(spaced.width()) / 2;
    let right = width.saturating_sub(left + spaced.width());
    format!("{}{spaced}{}", " ".repeat(left), " ".repeat(right))
}

fn compact(theme: &Theme, version: &str) -> Vec<Line<'static>> {
    let mut rows: Vec<String> = word_rows(WORD).into();
    let width = rows[0].width();
    rows.push(letter_spaced(SUBTITLE, width));

    let field = || {
        Line::from(Span::styled(
            DIAGONAL.repeat(width),
            Style::new().fg(theme.primary),
        ))
    };
    let version = truncate(version, width);
    let meta = Line::from(vec![
        Span::raw(" ".repeat(width.saturating_sub(version.width()))),
        Span::styled(version, Style::new().fg(theme.primary)),
    ]);

    let mut lines = vec![field(), field(), meta];
    lines.extend(
        rows.iter()
            .map(|r| Line::from(gradient::spans(r, theme.secondary, theme.primary))),
    );
    lines.push(field());
    lines
}

/// The one-line wordmark, "Ground Control" then diagonals to `width`.
///
/// ```
/// use gc_ui::{Theme, logo::small};
///
/// let line = small(&Theme::default(), 29);
/// assert_eq!(line.to_string(), "Ground Control ╱╱╱╱╱╱╱╱╱╱╱╱╱╱");
/// ```
pub fn small(theme: &Theme, width: usize) -> Line<'static> {
    let (plain, name) = SMALL;
    let mut spans = vec![
        Span::styled(plain, Style::new().fg(theme.secondary)),
        Span::raw(" "),
    ];
    spans.extend(gradient::spans(name, theme.secondary, theme.primary));
    let remaining = width.saturating_sub(Line::from(spans.clone()).width() + 1);
    if remaining > 0 {
        spans.push(Span::raw(" "));
        spans.push(Span::styled(
            DIAGONAL.repeat(remaining),
            Style::new().fg(theme.primary),
        ));
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn compact_rows() {
        let text: Vec<String> = compact(&Theme::default(), "0.1.0")
            .iter()
            .map(Line::to_string)
            .collect();
        assert_eq!(
            text,
            [
                "╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱",
                "╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱",
                "                        0.1.0",
                "▄▀▀▀ █▀▀▄ ▄▀▀▄ █  █ █▀▀▄ █▀▀▄",
                "█ ▀█ █▀▀▄ █  █ █  █ █  █ █  █",
                " ▀▀▀ ▀  ▀  ▀▀   ▀▀  ▀  ▀ ▀▀▀ ",
                "  C   O   N   T   R   O   L  ",
                "╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱╱",
            ]
        );
    }

    #[test]
    fn subtitle_letters_take_their_column_color() {
        let lines = compact(&Theme::default(), "0.1.0");
        for (above, below) in lines[3].spans.iter().zip(&lines[6].spans) {
            assert_eq!(above.style.fg, below.style.fg);
        }
    }
}
