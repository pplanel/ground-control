//! The machines, whether they answer, and the agents on each.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, Widget};

use gc_domain::member::Presence;

use crate::marker::Marker;
use crate::theme::Theme;

/// One machine as the list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostRow {
    /// Its name, such as `arrakis`.
    pub name: String,
    /// Whether it is reachable.
    pub online: bool,
    /// The agents running on it, with what each is doing.
    pub agents: Vec<(String, Presence)>,
}

impl HostRow {
    /// Lines it takes: its own, and one for its agents if it has any.
    pub fn height(&self) -> u16 {
        if self.agents.is_empty() { 1 } else { 2 }
    }
}

/// Machines one per line, with the online icon, or the offline icon and
/// the word `offline`; under each, its agents with their presence.
///
/// ```text
/// ● arrakis
///   ● Liet ◐ rooms
/// ○ imperium offline
///   ○ Thufir
/// ```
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
                let mut lines = vec![line];
                if !row.agents.is_empty() {
                    let mut agents = vec![Span::raw(" ")];
                    for (name, presence) in &row.agents {
                        agents.extend([
                            Span::raw(" "),
                            presence.span(theme),
                            Span::raw(" "),
                            Span::styled(name.clone(), theme.text),
                        ]);
                    }
                    lines.push(Line::from(agents));
                }
                ListItem::new(lines)
            })
            .collect();
        Widget::render(List::new(items), area, buf);
    }
}
