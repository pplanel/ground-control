//! Rooms that aren't projects: views across projects, and direct
//! conversations.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, Widget};
use unicode_width::UnicodeWidthStr;

use crate::text::truncate;
use crate::theme::Theme;

/// One room as the list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomRow {
    /// The room's name: a view's title, or the other person in a direct one.
    pub name: String,
    /// What kind of room.
    pub kind: RoomKind,
    /// Entries not seen yet.
    pub unread: usize,
    /// Entries waiting for a decision.
    pub needs_you: usize,
}

/// Which room a [`RoomRow`] is, for its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomKind {
    /// The Alerts view: what calls for attention in every project.
    Alerts,
    /// A conversation with one other member.
    Direct,
}

impl RoomKind {
    fn glyph(self, theme: &Theme) -> &'static str {
        match self {
            Self::Alerts => theme.icons.alerts,
            Self::Direct => theme.icons.direct,
        }
    }
}

/// Rooms one per line: a marker, the name, and badges on the right.
///
/// Entries waiting for a decision show as `!n` in the attention color;
/// unseen ones show as a quiet count and make the name stand out.
#[derive(Debug, Clone, Copy)]
pub struct RoomList<'a> {
    rows: &'a [RoomRow],
    theme: &'a Theme,
}

impl<'a> RoomList<'a> {
    /// A list of `rows` in `theme`.
    pub fn new(rows: &'a [RoomRow], theme: &'a Theme) -> Self {
        Self { rows, theme }
    }

    fn line(&self, row: &RoomRow, width: usize) -> Line<'static> {
        let theme = self.theme;
        let mut badges = Vec::new();
        if row.needs_you > 0 {
            let style = Style::new()
                .fg(theme.attention)
                .add_modifier(Modifier::BOLD);
            badges.push(Span::styled(format!("!{}", row.needs_you), style));
        }
        if row.unread > 0 {
            if !badges.is_empty() {
                badges.push(Span::raw(" "));
            }
            badges.push(Span::styled(row.unread.to_string(), theme.text_subtle));
        }
        let badges_width = Line::from(badges.clone()).width();
        let name = truncate(
            &row.name,
            width.saturating_sub(2 + badges_width + usize::from(badges_width > 0)),
        );
        let name_style = if row.unread > 0 || row.needs_you > 0 {
            theme.text_strong
        } else {
            theme.text
        };
        let gap = width.saturating_sub(2 + name.width() + badges_width);

        let mut spans = vec![
            Span::styled(row.kind.glyph(theme), theme.text_subtle),
            Span::raw(" "),
            Span::styled(name, name_style),
            Span::raw(" ".repeat(gap)),
        ];
        spans.extend(badges);
        Line::from(spans)
    }
}

impl Widget for RoomList<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let width = area.width as usize;
        let items: Vec<ListItem> = self
            .rows
            .iter()
            .map(|row| ListItem::new(self.line(row, width)))
            .collect();
        Widget::render(List::new(items), area, buf);
    }
}
