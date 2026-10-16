//! A box for reading a long text whole, over the screen: a message the
//! feed had to cut, or anything else too long for where it is shown.

use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Flex, Layout, Margin, Rect};
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph, Widget};
use textwrap::{Options, WordSplitter};

use crate::theme::Theme;

/// The widest the box gets: wider lines are hard to read.
const MAX_WIDTH: u16 = 100;

/// Border and padding, in columns and rows, around the text.
const FRAME_COLUMNS: u16 = 6;
const FRAME_ROWS: u16 = 2;

/// A titled box over `area` showing `text` wrapped to its width, from line
/// `scroll` down. It clears what is under it, so it reads as a layer.
#[derive(Debug, Clone, Copy)]
pub struct Reader<'a> {
    title: &'a str,
    text: &'a str,
    scroll: usize,
    theme: &'a Theme,
}

impl<'a> Reader<'a> {
    /// `text` under `title`, from its first line, in `theme`.
    pub fn new(title: &'a str, text: &'a str, theme: &'a Theme) -> Self {
        Self {
            title,
            text,
            scroll: 0,
            theme,
        }
    }

    /// Starts at wrapped line `scroll`; past the end it shows the last page.
    pub fn scroll(mut self, scroll: usize) -> Self {
        self.scroll = scroll;
        self
    }
}

/// Where the box sits over `area`: nearly all of it, centered, at most
/// [`MAX_WIDTH`] wide.
fn boxed(area: Rect) -> Rect {
    let inner = area.inner(Margin::new(2, 1));
    let [column] = Layout::horizontal([Constraint::Length(inner.width.min(MAX_WIDTH))])
        .flex(Flex::Center)
        .areas(inner);
    column
}

/// How many rows of text the box over `area` shows at once.
pub fn page(area: Rect) -> usize {
    usize::from(boxed(area).height.saturating_sub(FRAME_ROWS))
}

/// `text` as the box over `area` lays it out: wrapped to its width, its
/// own line breaks and indentation kept.
fn lines(text: &str, area: Rect) -> Vec<String> {
    let width = boxed(area).width.saturating_sub(FRAME_COLUMNS).max(1);
    let options = Options::new(usize::from(width)).word_splitter(WordSplitter::NoHyphenation);
    textwrap::wrap(text, options)
        .into_iter()
        .map(|l| l.into_owned())
        .collect()
}

/// The furthest `text` scrolls in the box over `area`: where its last line
/// is at the bottom.
///
/// ```
/// use gc_ui::reader::max_scroll;
/// use ratatui::layout::Rect;
///
/// let text = (1..=30).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
/// // 10 rows of screen: a margin, the border, and 6 rows of text.
/// assert_eq!(max_scroll(&text, Rect::new(0, 0, 40, 10)), 24);
/// assert_eq!(max_scroll("short", Rect::new(0, 0, 40, 10)), 0);
/// ```
pub fn max_scroll(text: &str, area: Rect) -> usize {
    lines(text, area).len().saturating_sub(page(area))
}

impl Widget for Reader<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let theme = self.theme;
        let boxed = boxed(area);
        let lines = lines(self.text, area);
        let page = page(area);
        let top = self.scroll.min(lines.len().saturating_sub(page));
        let shown: Vec<Line> = lines
            .iter()
            .skip(top)
            .take(page)
            .map(|l| Line::styled(l.clone(), theme.text))
            .collect();
        // Where you are, once there is more than one page.
        let position = (lines.len() > page).then(|| {
            Line::styled(
                format!(
                    " {}–{} of {} ",
                    top + 1,
                    (top + page).min(lines.len()),
                    lines.len()
                ),
                theme.text_subtle,
            )
        });
        let mut block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(theme.separator)
            .title(Line::styled(format!(" {} ", self.title), theme.text_subtle))
            .title_bottom(
                Line::styled(" j/k scroll · esc to close ", theme.text_subtle).right_aligned(),
            )
            .padding(Padding::horizontal(2))
            .style(Style::new().bg(theme.background));
        if let Some(position) = position {
            block = block.title_bottom(position);
        }
        Clear.render(boxed, buf);
        Paragraph::new(shown).block(block).render(boxed, buf);
    }
}
