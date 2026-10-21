//! Rooms that aren't projects: views across projects, and direct
//! conversations.

use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use crate::text::truncate;
use crate::theme::Theme;

/// One room as the navigator shows it: an icon, the name, and badges on
/// the right. Entries waiting for a decision show as `!n` in the attention
/// color; unseen ones show as a quiet count and make the name stand out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomRow {
    /// The room's name: a view's title, or the other person in a direct one.
    pub name: String,
    /// Which room, for its icon.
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
    /// A group room of chosen members.
    Group,
}

impl RoomKind {
    fn glyph(self, theme: &Theme) -> &'static str {
        match self {
            Self::Alerts => theme.icons.alerts,
            Self::Direct => theme.icons.direct,
            Self::Group => theme.icons.group,
        }
    }
}

impl RoomRow {
    /// The row's line at `width`.
    pub(crate) fn line(&self, width: usize, theme: &Theme) -> Line<'static> {
        let badges = crate::badges::spans(self.needs_you, self.unread, theme);
        let badges_width = Line::from(badges.clone()).width();
        let name = truncate(
            &self.name,
            width.saturating_sub(2 + badges_width + usize::from(badges_width > 0)),
        );
        let name_style = if self.unread > 0 || self.needs_you > 0 {
            theme.text_strong
        } else {
            theme.text
        };
        let gap = width.saturating_sub(2 + name.width() + badges_width);
        let mut spans = vec![
            Span::styled(self.kind.glyph(theme), theme.text_subtle),
            Span::raw(" "),
            Span::styled(name, name_style),
            Span::raw(" ".repeat(gap)),
        ];
        spans.extend(badges);
        Line::from(spans)
    }
}
