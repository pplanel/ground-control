//! A box over the screen, for reading or looking at one thing whole:
//! nearly all of the screen, centered, no wider than reads well, titled,
//! with its keys at the bottom. It clears what is under it, so it reads
//! as a layer. The reader is one; the inspector draws its blocks in one.

use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Flex, Layout, Margin, Rect};
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Clear, Padding, Widget};

use crate::theme::Theme;

/// The widest the box gets: wider lines are hard to read.
const MAX_WIDTH: u16 = 100;

/// Border and padding, in columns, on each side of what the box holds.
const SIDE: u16 = 3;

/// Where the box sits over `area`: nearly all of it, centered, at most
/// 100 columns wide.
///
/// ```
/// use gc_ui::overlay::boxed;
/// use ratatui::layout::Rect;
///
/// assert_eq!(boxed(Rect::new(0, 0, 80, 24)), Rect::new(2, 1, 76, 22));
/// assert_eq!(boxed(Rect::new(0, 0, 200, 24)).width, 100);
/// ```
pub fn boxed(area: Rect) -> Rect {
    let inner = area.inner(Margin::new(2, 1));
    let [column] = Layout::horizontal([Constraint::Length(inner.width.min(MAX_WIDTH))])
        .flex(Flex::Center)
        .areas(inner);
    column
}

/// Where what the box over `area` holds goes: inside its border and
/// padding.
///
/// ```
/// use gc_ui::overlay::inner;
/// use ratatui::layout::Rect;
///
/// assert_eq!(inner(Rect::new(0, 0, 80, 24)), Rect::new(5, 2, 70, 20));
/// ```
pub fn inner(area: Rect) -> Rect {
    boxed(area).inner(Margin::new(SIDE, 1))
}

/// The box over the screen, empty: its border, `title` at the top and
/// `keys` at the bottom right. What it holds is drawn in [`inner`] after
/// it.
#[derive(Debug, Clone, Copy)]
pub struct Overlay<'a> {
    title: &'a str,
    keys: &'a str,
    theme: &'a Theme,
}

impl<'a> Overlay<'a> {
    /// A box titled `title`, saying `keys` at its bottom, in `theme`.
    pub fn new(title: &'a str, keys: &'a str, theme: &'a Theme) -> Self {
        Self { title, keys, theme }
    }

    /// Its border, titles and padding, as a block to draw text in; the
    /// reader adds the place it has scrolled to.
    pub(crate) fn block(self) -> Block<'a> {
        let theme = self.theme;
        Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(theme.separator)
            .title(Line::styled(format!(" {} ", self.title), theme.text_subtle))
            .title_bottom(
                Line::styled(format!(" {} ", self.keys), theme.text_subtle).right_aligned(),
            )
            .padding(Padding::horizontal(SIDE - 1))
            .style(Style::new().bg(theme.background))
    }
}

impl Widget for Overlay<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let boxed = boxed(area);
        Clear.render(boxed, buf);
        self.block().render(boxed, buf);
    }
}
