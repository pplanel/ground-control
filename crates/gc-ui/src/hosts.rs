//! The machines and whether they answer.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, Widget};

use crate::theme::Theme;

/// One machine as the list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostRow {
    /// Its name, such as `arrakis`.
    pub name: String,
    /// Whether it is reachable.
    pub online: bool,
}

/// Machines one per line, with the online icon, or the offline icon and
/// the word `offline`.
#[derive(Debug, Clone, Copy)]
pub struct HostList<'a> {
    rows: &'a [HostRow],
    theme: &'a Theme,
}

impl<'a> HostList<'a> {
    /// A list of `rows` in `theme`.
    pub fn new(rows: &'a [HostRow], theme: &'a Theme) -> Self {
        Self { rows, theme }
    }
}

impl Widget for HostList<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let theme = self.theme;
        let items: Vec<ListItem> = self
            .rows
            .iter()
            .map(|row| {
                let line = if row.online {
                    Line::from(vec![
                        Span::styled(theme.icons.online, theme.success),
                        Span::raw(" "),
                        Span::styled(row.name.clone(), theme.text),
                    ])
                } else {
                    Line::from(vec![
                        Span::styled(theme.icons.offline, theme.offline),
                        Span::raw(" "),
                        Span::styled(row.name.clone(), theme.text_subtle),
                        Span::styled(" offline", theme.text_subtle),
                    ])
                };
                ListItem::new(line)
            })
            .collect();
        Widget::render(List::new(items), area, buf);
    }
}
