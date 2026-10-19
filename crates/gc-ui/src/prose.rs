//! A text in markdown laid out where it stands, such as a page's
//! description: wrapped to its area's width, cut at its bottom.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Widget};
use textwrap::{Options, WordSplitter};

use crate::markdown;
use crate::theme::Theme;

/// `text`, as markdown, wrapped to `width` columns; a text with no
/// markdown in it keeps its own line breaks.
///
/// ```
/// use gc_ui::Theme;
/// use gc_ui::prose::lines;
///
/// let theme = Theme::default();
/// assert_eq!(lines("**Ready** to ship", 40, &theme)[0].to_string(), "Ready to ship");
/// assert_eq!(lines("one two three", 7, &theme).len(), 2);
/// ```
pub fn lines(text: &str, width: u16, theme: &Theme) -> Vec<Line<'static>> {
    let width = usize::from(width.max(1));
    markdown::lines(text, 0, width, theme, Style::new().fg(theme.text)).unwrap_or_else(|| {
        let options = Options::new(width).word_splitter(WordSplitter::NoHyphenation);
        textwrap::wrap(text, options)
            .into_iter()
            .map(|l| Line::styled(l.into_owned(), theme.text))
            .collect()
    })
}

/// A text in markdown, wrapped to the area it is drawn in.
#[derive(Debug, Clone, Copy)]
pub struct Prose<'a> {
    text: &'a str,
    theme: &'a Theme,
}

impl<'a> Prose<'a> {
    /// `text`, in markdown, in `theme`.
    pub fn new(text: &'a str, theme: &'a Theme) -> Self {
        Self { text, theme }
    }
}

impl Widget for Prose<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        Paragraph::new(lines(self.text, area.width, self.theme)).render(area, buf);
    }
}
