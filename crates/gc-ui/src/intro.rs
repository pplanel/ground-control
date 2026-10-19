//! A project in a few lines: its logo, or its name as a wordmark, and
//! beside it what its README says it is.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};
use unicode_truncate::UnicodeTruncateStr;
use unicode_width::UnicodeWidthStr;

use crate::gradient;
use crate::logo::Wordmark;
use crate::picture::Picture;
use crate::prose;
use crate::theme::Theme;

/// The most lines the text takes beside a mark shorter than this, or
/// under one; what is longer is cut, ending in `…`. Beside a taller
/// logo, the text may be as tall as it.
pub const MAX_LINES: usize = 4;

/// Below this many columns for the text beside the mark, the mark goes
/// above it instead.
const TEXT_MIN: u16 = 32;

/// The columns between the mark and the text.
const GAP: u16 = 3;

/// The project's mark, its logo or its name, and beside it a text in
/// markdown; on a narrow screen the mark goes above it.
///
/// Without a logo, the name is a wordmark in half-block letters on a
/// gradient where it fits with the text beside it (or alone, without a
/// text), and one line on the same gradient where it doesn't.
///
/// ```text
/// ▄▀▀▄ ▀██▀ █▀▀▄   SSH between nearby Macs, over AWDL: no network, no
/// █▀▀█  ██  █▀▀▄   setup, …
/// ▀  ▀ ▀▀▀▀ ▀  ▀
/// ```
#[derive(Debug, Clone)]
pub struct Intro<'a> {
    name: &'a str,
    text: &'a str,
    theme: &'a Theme,
    logo: Option<&'a Picture>,
    colors: (Color, Color),
}

/// What stands for the project, left of or above the text.
enum Mark<'a> {
    /// Its logo.
    Logo(&'a Picture),
    /// Its name in big letters.
    Wordmark(Wordmark),
    /// Its name, one line.
    Name,
}

impl<'a> Intro<'a> {
    /// `name` introduced by `text`, in markdown, in `theme`, the name on
    /// the theme's gradient.
    pub fn new(name: &'a str, text: &'a str, theme: &'a Theme) -> Self {
        Self {
            name,
            text,
            theme,
            logo: None,
            colors: (theme.secondary, theme.primary),
        }
    }

    /// The same, the project's logo standing for it, if it has one.
    pub fn logo(mut self, logo: Option<&'a Picture>) -> Self {
        self.logo = logo;
        self
    }

    /// The same, the name on a gradient from the first color to the
    /// second, such as the project's own ([`gradient::pair`]).
    pub fn colors(mut self, colors: (Color, Color)) -> Self {
        self.colors = colors;
        self
    }

    /// How many rows it takes at `width` columns.
    ///
    /// ```
    /// use gc_ui::{Theme, intro::Intro};
    ///
    /// let theme = Theme::default();
    /// let intro = Intro::new("airshell", "SSH between nearby Macs.", &theme);
    /// assert_eq!(intro.height(100), 3, "the wordmark, the text beside it");
    /// assert_eq!(intro.height(60), 1, "the name in a line, the text beside it");
    /// assert_eq!(intro.height(30), 2, "the name above, the text below");
    /// ```
    pub fn height(&self, width: u16) -> u16 {
        let mark = self.mark(width);
        let (_, mark_height) = self.size(&mark);
        let (beside, text_width) = self.split(&mark, width);
        let lines =
            u16::try_from(self.lines(text_width, beside, mark_height).len()).unwrap_or(u16::MAX);
        if beside {
            mark_height.max(lines)
        } else {
            mark_height.saturating_add(lines)
        }
    }

    /// What stands for the project at `width` columns: its logo, else
    /// the wordmark if it fits, else the name.
    fn mark(&self, width: u16) -> Mark<'a> {
        if let Some(logo) = self.logo {
            return Mark::Logo(logo);
        }
        let room = if self.text.is_empty() {
            width
        } else {
            width.saturating_sub(GAP + TEXT_MIN)
        };
        match Wordmark::new(self.name, self.colors) {
            Some(wordmark) if wordmark.size().width <= room => Mark::Wordmark(wordmark),
            _ => Mark::Name,
        }
    }

    /// The columns and rows `mark` takes.
    fn size(&self, mark: &Mark) -> (u16, u16) {
        match mark {
            Mark::Logo(logo) => (logo.size().width, logo.size().height),
            Mark::Wordmark(wordmark) => (wordmark.size().width, wordmark.size().height),
            Mark::Name => (u16::try_from(self.name.width()).unwrap_or(u16::MAX), 1),
        }
    }

    /// Whether the text goes beside `mark`, and how wide it is.
    fn split(&self, mark: &Mark, width: u16) -> (bool, u16) {
        let (mark_width, _) = self.size(mark);
        let beside = width.saturating_sub(mark_width.saturating_add(GAP));
        if beside >= TEXT_MIN {
            (true, beside)
        } else {
            (false, width)
        }
    }

    /// The text wrapped to `width`, cut to [`MAX_LINES`], or beside a
    /// mark taller than that, to its height.
    fn lines(&self, width: u16, beside: bool, mark_height: u16) -> Vec<Line<'static>> {
        if self.text.is_empty() {
            return Vec::new();
        }
        let most = if beside {
            MAX_LINES.max(usize::from(mark_height))
        } else {
            MAX_LINES
        };
        let mut lines = prose::lines(self.text, width, self.theme);
        if lines.len() > most {
            lines.truncate(most);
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
        let mark = self.mark(area.width);
        let (mark_width, mark_height) = self.size(&mark);
        let at = Rect {
            width: mark_width.min(area.width),
            height: mark_height.min(area.height),
            ..area
        };
        match &mark {
            Mark::Logo(logo) => logo.render(at, buf),
            Mark::Wordmark(wordmark) => wordmark.render(at, buf),
            Mark::Name => {
                let (from, to) = self.colors;
                let name: Vec<Span> = gradient::spans(self.name, from, to)
                    .into_iter()
                    .map(|s| s.patch_style(Modifier::BOLD))
                    .collect();
                Line::from(name).render(at, buf);
            }
        }
        let (beside, text_width) = self.split(&mark, area.width);
        let text = if beside {
            Rect {
                x: area.right() - text_width,
                width: text_width,
                ..area
            }
        } else {
            Rect {
                y: area.y.saturating_add(mark_height),
                height: area.height.saturating_sub(mark_height),
                ..area
            }
        };
        Paragraph::new(self.lines(text_width, beside, mark_height)).render(text, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(name: &str, text: &str, width: u16, height: u16) -> Vec<String> {
        let theme = Theme::default();
        let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
        Intro::new(name, text, &theme).render(buf.area, &mut buf);
        rows(&buf)
    }

    fn rows(buf: &Buffer) -> Vec<String> {
        let Rect { width, height, .. } = buf.area;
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

    #[test]
    fn without_a_logo_the_name_is_a_wordmark_where_it_fits() {
        let lines = drawn("air", "SSH between nearby Macs.", 50, 3);
        assert_eq!(
            lines,
            [
                "▄▀▀▄ ▀██▀ █▀▀▄   SSH between nearby Macs.",
                "█▀▀█  ██  █▀▀▄",
                "▀  ▀ ▀▀▀▀ ▀  ▀",
            ]
        );
        assert_eq!(drawn("air", "", 14, 3)[0], "▄▀▀▄ ▀██▀ █▀▀▄", "alone");
    }

    #[test]
    fn beside_a_tall_logo_the_text_is_as_tall_as_it() {
        let square = gc_domain::project::Logo::new(1, 1, vec![9, 9, 9, 255]).expect("a pixel");
        let logo = crate::picture::Graphics::default()
            .picture(&square, ratatui::layout::Size::new(16, 8))
            .expect("a picture");
        let theme = Theme::default();
        let words = vec!["word"; 80].join(" ");
        let intro = Intro::new("x", &words, &theme).logo(Some(&logo));
        assert_eq!(intro.height(16 + 3 + 40), 8);
        assert_eq!(intro.height(30), 8 + 4, "under it, four lines");
        let mut buf = Buffer::empty(Rect::new(0, 0, 59, 8));
        intro.render(buf.area, &mut buf);
        let rows = rows(&buf);
        assert!(rows[0].ends_with("word word"), "{rows:?}");
        assert!(rows[7].ends_with('…'), "{rows:?}");
        assert_eq!(buf[(0, 0)].fg, ratatui::style::Color::Rgb(9, 9, 9));
    }
}
