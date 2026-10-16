//! The column of projects and rooms, as one scrolling list.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{List, ListItem, ListState, StatefulWidget, Widget};
use unicode_width::UnicodeWidthStr;

use crate::projects::ProjectCard;
use crate::rooms::RoomRow;
use crate::theme::Theme;

const RULE: &str = "─";

/// Columns between an entry and the edges of its highlight, on each side.
const PADDING: usize = 1;

/// `text` with [`PADDING`] columns before every line; the space after comes
/// from laying the entry out narrower.
fn padded(text: Text<'static>) -> Text<'static> {
    Text::from_iter(text.lines.into_iter().map(|mut line| {
        line.spans.insert(0, Span::raw(" ".repeat(PADDING)));
        line
    }))
}

/// A titled group of entries, such as Projects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavSection {
    /// Its heading.
    pub title: &'static str,
    /// Its entries, in order.
    pub entries: Vec<NavEntry>,
}

/// One selectable entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavEntry {
    /// A project, as a card.
    Project(ProjectCard),
    /// A view or a direct conversation, as a row.
    Room(RoomRow),
}

/// Sections one under the other, each with a heading and its entries.
/// Entries are numbered across sections, headings excluded; the selected
/// one is highlighted while the navigator has focus, and the list scrolls
/// to keep it in view. Empty sections are left out.
#[derive(Debug, Clone, Copy)]
pub struct Navigator<'a> {
    sections: &'a [NavSection],
    selected: Option<usize>,
    focused: bool,
    theme: &'a Theme,
}

impl<'a> Navigator<'a> {
    /// The navigator over `sections`, in `theme`, nothing selected.
    pub fn new(sections: &'a [NavSection], theme: &'a Theme) -> Self {
        Self {
            sections,
            selected: None,
            focused: false,
            theme,
        }
    }

    /// Selects the entry at `index`, counted across sections.
    pub fn selected(mut self, index: Option<usize>) -> Self {
        self.selected = index;
        self
    }

    /// Whether the navigator has focus, which shows the selection.
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    fn heading(&self, title: &str, width: usize) -> ListItem<'static> {
        let fill = width.saturating_sub(title.width() + 1);
        ListItem::new(Line::from(vec![
            Span::styled(title.to_string(), self.theme.text_subtle),
            Span::raw(" "),
            Span::styled(RULE.repeat(fill), self.theme.separator),
        ]))
    }
}

impl Widget for Navigator<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let width = area.width as usize;
        let mut items = Vec::new();
        let mut selected_item = None;
        let mut entry = 0;
        for section in self.sections.iter().filter(|s| !s.entries.is_empty()) {
            if !items.is_empty() {
                items.push(ListItem::new(Line::default()));
            }
            items.push(self.heading(section.title, width));
            for (i, nav) in section.entries.iter().enumerate() {
                // Cards breathe: a blank line between them, as its own item
                // so the selection's background doesn't take it in.
                if matches!(nav, NavEntry::Project(_)) && i > 0 {
                    items.push(ListItem::new(Line::default()));
                }
                let inner = width.saturating_sub(2 * PADDING);
                let text = match nav {
                    NavEntry::Project(card) => card.text(inner, self.theme),
                    NavEntry::Room(row) => Text::from(row.line(inner, self.theme)),
                };
                let text = padded(text);
                if self.selected == Some(entry) {
                    selected_item = Some(items.len());
                }
                items.push(ListItem::new(text));
                entry += 1;
            }
        }
        let highlight = if self.focused {
            Style::new().bg(self.theme.selection)
        } else {
            Style::new()
        };
        let mut state = ListState::default().with_selected(selected_item);
        StatefulWidget::render(
            List::new(items).highlight_style(highlight),
            area,
            buf,
            &mut state,
        );
    }
}
