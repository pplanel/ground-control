//! What waits for a decision, as cards that fit a narrow column.

use gc_domain::message::PermissionState;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{List, ListItem, Widget};
use unicode_width::UnicodeWidthStr;

use crate::feed::Author;
use crate::marker::Marker;
use crate::text::{truncate, wrap_after};
use crate::theme::Theme;

/// How far the request's details sit under its first line.
const INDENT: usize = 2;

/// One undecided permission request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeedsRow {
    /// How long it has waited: `now`, `4m`, `2h`.
    pub time: String,
    /// The room it was asked in.
    pub room: String,
    /// The agent asking.
    pub author: Author,
    /// The tool it wants, such as `Bash`.
    pub tool: String,
    /// What exactly.
    pub summary: String,
}

/// Requests oldest first (the longest waiting on top), one card each:
///
/// ```text
/// ? tail-fix · claude-mesh     2m
///   Bash cargo test -p claude-mesh
///   sync::tail
/// ```
#[derive(Debug, Clone, Copy)]
pub struct NeedsList<'a> {
    rows: &'a [NeedsRow],
    theme: &'a Theme,
}

impl<'a> NeedsList<'a> {
    /// Cards for `rows`, oldest first, in `theme`.
    pub fn new(rows: &'a [NeedsRow], theme: &'a Theme) -> Self {
        Self { rows, theme }
    }

    fn card(&self, row: &NeedsRow, width: usize) -> ListItem<'static> {
        let theme = self.theme;
        let lead = format!("{} · ", row.author.name);
        let room_room = width.saturating_sub(2 + lead.width() + 1 + row.time.width());
        let room = truncate(&row.room, room_room);
        let gap = width.saturating_sub(2 + lead.width() + room.width() + row.time.width());
        let title = Line::from(vec![
            PermissionState::Pending.span(theme),
            Span::raw(" "),
            row.author.span(theme),
            Span::styled(" · ", theme.text_subtle),
            Span::styled(room, theme.text),
            Span::raw(" ".repeat(gap)),
            Span::styled(row.time.clone(), theme.text_subtle),
        ]);

        let pad = || Span::raw(" ".repeat(INDENT));
        let lines = wrap_after(
            row.tool.width() + 1,
            &row.summary,
            width.saturating_sub(INDENT),
        );
        let mut first = vec![
            pad(),
            Span::styled(row.tool.clone(), theme.text_strong),
            Span::raw(" "),
        ];
        first.push(Span::styled(
            lines.first().cloned().unwrap_or_default(),
            theme.text,
        ));
        let details = std::iter::once(Line::from(first)).chain(
            lines
                .iter()
                .skip(1)
                .map(|l| Line::from(vec![pad(), Span::styled(l.clone(), theme.text)])),
        );

        ListItem::new(Text::from_iter(
            std::iter::once(title)
                .chain(details)
                .chain([Line::default()]),
        ))
    }
}

impl Widget for NeedsList<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let width = area.width as usize;
        if self.rows.is_empty() {
            Line::styled("Nothing waits for you", self.theme.text_subtle).render(area, buf);
            return;
        }
        let items: Vec<ListItem> = self.rows.iter().map(|row| self.card(row, width)).collect();
        Widget::render(List::new(items), area, buf);
    }
}
