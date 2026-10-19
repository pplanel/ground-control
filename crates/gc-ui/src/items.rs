//! A list of items, one per line, each marked by how much it asks of
//! you.

use gc_domain::page::Level;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};

use crate::marker::Marker;
use crate::text::truncate;
use crate::theme::Theme;

/// One item as the list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemRow {
    /// How much it asks of you, which picks its mark.
    pub level: Level,
    /// What it says.
    pub text: String,
}

/// Items one per line, each after its level's mark, cut to fit.
///
/// ```text
/// ✗ release.yml failed on main
/// ? deploy airshell #39 to production?
/// · staging is a week behind
/// ```
#[derive(Debug, Clone, Copy)]
pub struct ItemList<'a> {
    rows: &'a [ItemRow],
    theme: &'a Theme,
}

impl<'a> ItemList<'a> {
    /// A list of `rows` in `theme`.
    pub fn new(rows: &'a [ItemRow], theme: &'a Theme) -> Self {
        Self { rows, theme }
    }
}

impl Widget for ItemList<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let room = usize::from(area.width).saturating_sub(2);
        let lines: Vec<Line> = self
            .rows
            .iter()
            .map(|row| {
                Line::from(vec![
                    row.level.span(self.theme),
                    Span::styled(format!(" {}", truncate(&row.text, room)), self.theme.text),
                ])
            })
            .collect();
        Paragraph::new(lines).render(area, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_item_follows_its_mark_and_is_cut_to_fit() {
        let rows = [
            (Level::Alert, "release.yml failed on main"),
            (Level::Info, "fine"),
        ]
        .map(|(level, text)| ItemRow {
            level,
            text: text.into(),
        });
        let theme = Theme::default();
        let mut buf = Buffer::empty(Rect::new(0, 0, 16, 2));
        ItemList::new(&rows, &theme).render(buf.area, &mut buf);
        let line = |y: u16| {
            (0..16)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
        };
        let alert = Level::Alert.glyph(&theme);
        assert_eq!(line(0), format!("{alert} release.yml f…"));
        assert!(line(1).trim_end().ends_with(" fine"));
    }
}
