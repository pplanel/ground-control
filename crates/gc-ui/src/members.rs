//! A room's members, with what each agent is doing.

use gc_domain::member::{Presence, Provider};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{List, ListItem, ListState, StatefulWidget, Widget};
use unicode_width::UnicodeWidthStr;

use crate::feed::{Author, AuthorKind};
use crate::marker::Marker;
use crate::text::truncate;
use crate::theme::Theme;

/// One member as the list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberRow {
    /// Name and kind, which picks the name's color.
    pub author: Author,
    /// What an agent is doing; `None` for people.
    pub presence: Option<Presence>,
    /// Whose agent, shown before the name; `None` for people and unknown
    /// agents.
    pub provider: Option<Provider>,
    /// A quiet second line: an agent's role and machine, a person's handle.
    pub detail: String,
}

/// Members two lines each: presence and name, then the detail. The
/// selected one is highlighted while the list has focus.
#[derive(Debug, Clone, Copy)]
pub struct MemberList<'a> {
    rows: &'a [MemberRow],
    selected: Option<usize>,
    focused: bool,
    theme: &'a Theme,
}

impl<'a> MemberList<'a> {
    /// A list of `rows` in `theme`, nothing selected.
    pub fn new(rows: &'a [MemberRow], theme: &'a Theme) -> Self {
        Self {
            rows,
            selected: None,
            focused: false,
            theme,
        }
    }

    /// Selects the row at `index`.
    pub fn selected(mut self, index: Option<usize>) -> Self {
        self.selected = index;
        self
    }

    /// Whether the list has focus, which shows the selection.
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    fn item(&self, row: &MemberRow, width: usize) -> ListItem<'static> {
        let theme = self.theme;
        let marker = match (&row.presence, row.author.kind) {
            (Some(presence), _) => presence.span(theme),
            (None, AuthorKind::Human) => Span::styled(theme.icons.direct, theme.text_subtle),
            (None, AuthorKind::Agent) => Span::styled(theme.icons.idle, theme.offline),
        };
        // Agents say whose they are before the name.
        let provider = (row.author.kind == AuthorKind::Agent).then(|| {
            Span::styled(
                format!("{} ", theme.icons.provider(row.provider)),
                theme.text_subtle,
            )
        });
        let before = 3 + provider.as_ref().map_or(0, Span::width);
        let name = Span::styled(
            truncate(&row.author.name, width.saturating_sub(before)),
            row.author.span(theme).style,
        );
        let detail = truncate(&row.detail, width.saturating_sub(3));
        let mut first = vec![Span::raw(" "), marker, Span::raw(" ")];
        first.extend(provider);
        first.push(name);
        ListItem::new(Text::from(vec![
            Line::from(first),
            Line::from(vec![
                Span::raw(" ".repeat(3)),
                Span::styled(detail, theme.text_subtle),
            ]),
        ]))
    }
}

impl Widget for MemberList<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if self.rows.is_empty() {
            Line::styled(" Nobody here", self.theme.text_subtle).render(area, buf);
            return;
        }
        let width = area.width as usize;
        let items: Vec<ListItem> = self.rows.iter().map(|row| self.item(row, width)).collect();
        let highlight = if self.focused {
            Style::new().bg(self.theme.selection)
        } else {
            Style::new()
        };
        let mut state = ListState::default().with_selected(self.selected);
        StatefulWidget::render(
            List::new(items).highlight_style(highlight),
            area,
            buf,
            &mut state,
        );
    }
}

/// The widest name, for callers that size the column to fit.
pub fn widest(rows: &[MemberRow]) -> usize {
    rows.iter()
        .map(|r| r.author.name.width().max(r.detail.width()))
        .max()
        .unwrap_or(0)
}
