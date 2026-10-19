//! Wordmarks: GROUND/CONTROL, and a project's name when it has no logo.
//!
//! [`Logo`] draws the compact form: two rows of diagonals, the version, the
//! word GROUND in half-block letters on a pink-to-purple gradient, CONTROL
//! letter-spaced under it on the same gradient (so each letter takes its
//! column's color), and a closing row of diagonals. [`small`] is the
//! one-line form for tight spaces. [`Wordmark`] draws any name in the same
//! letters, on a gradient of its own.
//!
//! Letters follow the grammar of Crush's letterforms: three rows built as a
//! left column, a middle column repeated `m` times and a right column. With
//! `m = 2` each letter is four columns wide and GROUND fills 29 columns.
//! Each is drawn as five rows of pixels, two to a row of half blocks.

use std::iter::repeat_n;

use ratatui::buffer::Buffer;
use ratatui::layout::{Rect, Size};
use ratatui::style::{Color, Style};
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

/// A letterform: five rows of pixels (`#` lit), and the column that is
/// repeated to widen it, if it widens. Letters are written four columns
/// wide, as they are at `m = 2`, or three when their middle is one
/// column repeated.
struct Form {
    rows: [&'static str; 5],
    stretch: Option<usize>,
}

/// A letterform that widens with `m`, repeating its second column.
const fn wide(rows: [&'static str; 5]) -> Form {
    Form {
        rows,
        stretch: Some(1),
    }
}

/// A letterform as wide as it is drawn, whatever `m`.
const fn fixed(rows: [&'static str; 5]) -> Form {
    Form {
        rows,
        stretch: None,
    }
}

/// The letterform of `c`, upper case for a letter: letters, digits,
/// space, `-`, `_` and `.` have one.
fn form(c: char) -> Option<Form> {
    let form = match c.to_ascii_uppercase() {
        'A' => wide([".##.", "#..#", "####", "#..#", "#..#"]),
        'B' => wide(["###.", "#..#", "###.", "#..#", "###."]),
        'C' => wide([".###", "#...", "#...", "#...", ".###"]),
        'D' => wide(["###.", "#..#", "#..#", "#..#", "###."]),
        'E' => wide(["####", "#...", "###.", "#...", "####"]),
        'F' => wide(["####", "#...", "###.", "#...", "#..."]),
        'G' => wide([".###", "#...", "#.##", "#..#", ".###"]),
        'H' => wide(["#..#", "#..#", "####", "#..#", "#..#"]),
        'I' => wide(["###", ".#.", ".#.", ".#.", "###"]),
        'J' => wide(["...#", "...#", "...#", "#..#", ".##."]),
        'K' => wide(["#..#", "#.#.", "##..", "#.#.", "#..#"]),
        'L' => wide(["#...", "#...", "#...", "#...", "####"]),
        'M' => fixed(["#...#", "##.##", "#.#.#", "#...#", "#...#"]),
        'N' => wide(["###.", "#..#", "#..#", "#..#", "#..#"]),
        'O' => wide([".##.", "#..#", "#..#", "#..#", ".##."]),
        'P' => wide(["###.", "#..#", "###.", "#...", "#..."]),
        'Q' => wide([".##.", "#..#", "#..#", "#.#.", ".#.#"]),
        'R' => wide(["###.", "#..#", "###.", "#..#", "#..#"]),
        'S' => wide([".###", "#...", ".##.", "...#", "###."]),
        'T' => wide(["###", ".#.", ".#.", ".#.", ".#."]),
        'U' => wide(["#..#", "#..#", "#..#", "#..#", ".##."]),
        'V' => wide(["#.#", "#.#", "#.#", ".#.", ".#."]),
        'W' => fixed(["#...#", "#...#", "#.#.#", "##.##", "#...#"]),
        'X' => wide(["#..#", "#..#", ".##.", "#..#", "#..#"]),
        'Y' => wide(["#.#", "#.#", ".#.", ".#.", ".#."]),
        'Z' => wide(["####", "...#", ".##.", "#...", "####"]),
        '0' => wide(["####", "#..#", "#..#", "#..#", "####"]),
        '1' => wide(["##.", ".#.", ".#.", ".#.", "###"]),
        '2' => wide(["###.", "...#", ".##.", "#...", "####"]),
        '3' => wide(["###.", "...#", ".##.", "...#", "###."]),
        '4' => wide(["#..#", "#..#", "####", "...#", "...#"]),
        '5' => wide(["####", "#...", "###.", "...#", "###."]),
        '6' => wide([".##.", "#...", "###.", "#..#", ".##."]),
        '7' => wide(["####", "...#", "..#.", ".#..", ".#.."]),
        '8' => wide([".##.", "#..#", ".##.", "#..#", ".##."]),
        '9' => wide([".##.", "#..#", ".###", "...#", ".##."]),
        '-' => fixed(["...", "...", "###", "...", "..."]),
        '_' => fixed(["...", "...", "...", "...", "###"]),
        '.' => fixed([".", ".", ".", ".", "#"]),
        ' ' => fixed(["..", "..", "..", "..", ".."]),
        _ => return None,
    };
    Some(form)
}

/// The three rows of `letter` in half blocks, `m + 2` columns wide for
/// a letter that widens; `None` without a letterform.
fn glyph(letter: char, m: usize) -> Option<[String; 3]> {
    let form = form(letter)?;
    let pixels: Vec<Vec<bool>> = form
        .rows
        .iter()
        .map(|row| row.chars().map(|c| c == '#').collect())
        .collect();
    let width = pixels[0].len();
    let columns: Vec<usize> = match form.stretch {
        Some(at) => (0..at)
            .chain(repeat_n(at, (m + 2).saturating_sub(width - 1)))
            .chain(at + 1..width)
            .collect(),
        None => (0..width).collect(),
    };
    let lit = |y: usize, x: usize| pixels.get(y).is_some_and(|row| row[x]);
    Some([0, 1, 2].map(|row| {
        columns
            .iter()
            .map(|&x| match (lit(2 * row, x), lit(2 * row + 1, x)) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            })
            .collect()
    }))
}

/// `word` in half-block letters, one space apart; `None` if a character
/// has no letterform.
fn word_rows(word: &str) -> Option<[String; 3]> {
    let glyphs: Vec<[String; 3]> = word.chars().map(|c| glyph(c, M)).collect::<Option<_>>()?;
    Some([0, 1, 2].map(|row| {
        glyphs
            .iter()
            .map(|g| g[row].as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }))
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
    let mut rows: Vec<String> = word_rows(WORD).expect("GROUND has letterforms").into();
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

/// A name in half-block letters on a gradient, three rows tall: a
/// project's wordmark when it has no logo.
///
/// ```
/// use gc_ui::logo::Wordmark;
/// use ratatui::style::Color;
///
/// let colors = (Color::Rgb(0xFF, 0x60, 0xFF), Color::Rgb(0x6B, 0x50, 0xFF));
/// let mark = Wordmark::new("gc", colors).expect("letters");
/// assert_eq!((mark.size().width, mark.size().height), (9, 3));
/// assert!(Wordmark::new("café", colors).is_none(), "no letterform for é");
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Wordmark {
    lines: Vec<Line<'static>>,
}

impl Wordmark {
    /// `name` in capitals, colored from `from` to `to` across; `None`
    /// when a character of it has no letterform (letters, digits, space,
    /// `-`, `_` and `.` have one) or it is empty.
    pub fn new(name: &str, (from, to): (Color, Color)) -> Option<Self> {
        if name.is_empty() {
            return None;
        }
        let rows = word_rows(name)?;
        Some(Self {
            lines: rows
                .iter()
                .map(|r| Line::from(gradient::spans(r, from, to)))
                .collect(),
        })
    }

    /// The area it needs.
    pub fn size(&self) -> Size {
        let width = self.lines.iter().map(Line::width).max().unwrap_or(0);
        Size::new(
            u16::try_from(width).unwrap_or(u16::MAX),
            u16::try_from(self.lines.len()).unwrap_or(u16::MAX),
        )
    }
}

impl Widget for &Wordmark {
    fn render(self, area: Rect, buf: &mut Buffer) {
        Paragraph::new(self.lines.clone()).render(area, buf);
    }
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

    fn rows(word: &str) -> Vec<String> {
        word_rows(word).expect("letters").into()
    }

    #[test]
    fn any_name_is_spelled_in_the_same_letters() {
        assert_eq!(
            rows("air-shell 2"),
            [
                "▄▀▀▄ ▀██▀ █▀▀▄     ▄▀▀▀ █  █ █▀▀▀ █    █       ▀▀▀▄",
                "█▀▀█  ██  █▀▀▄ ▀▀▀  ▀▀▄ █▀▀█ █▀▀  █    █       ▄▀▀ ",
                "▀  ▀ ▀▀▀▀ ▀  ▀     ▀▀▀  ▀  ▀ ▀▀▀▀ ▀▀▀▀ ▀▀▀▀    ▀▀▀▀",
            ]
        );
        assert_eq!(rows("mw"), ["█▄ ▄█ █   █", "█ ▀ █ █▄▀▄█", "▀   ▀ ▀   ▀"]);
        assert!(word_rows("née").is_none());
    }

    #[test]
    fn subtitle_letters_take_their_column_color() {
        let lines = compact(&Theme::default(), "0.1.0");
        for (above, below) in lines[3].spans.iter().zip(&lines[6].spans) {
            assert_eq!(above.style.fg, below.style.fg);
        }
    }
}
