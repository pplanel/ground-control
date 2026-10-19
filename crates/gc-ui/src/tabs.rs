//! The tab bar at the top of a room.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;
use unicode_width::UnicodeWidthStr;

use crate::theme::Theme;

/// How far a tab's pages are indented under the tabs.
const INDENT: &str = "    ";

/// What sets the page keys apart from the last page, so they don't read
/// as one more.
const GAP: &str = "      ";

/// Tab labels side by side over a rule, the current one open downward
/// like a folder's tab. When the current tab's body is several pages,
/// they show on their own row under the rule, indented and quieter, the
/// one shown marked; a tab of one page has no such row.
///
/// ```text
///   Overview    Agents  ╭ Linear ╮  Settings
/// ──────────────────────╯        ╰─────────────────
///     ▸ Issues    Cycles    Projects      [ ] page
/// ```
#[derive(Debug, Clone, Copy)]
pub struct TabBar<'a> {
    labels: &'a [String],
    current: usize,
    pages: &'a [String],
    page: usize,
    theme: &'a Theme,
}

impl<'a> TabBar<'a> {
    /// A bar of `labels` with `current` open, in `theme`.
    pub fn new(labels: &'a [String], current: usize, theme: &'a Theme) -> Self {
        Self {
            labels,
            current,
            pages: &[],
            page: 0,
            theme,
        }
    }

    /// The same, with the open tab's `pages` under it and `page` the one
    /// shown. Fewer than two pages show nothing.
    #[must_use]
    pub fn pages(mut self, pages: &'a [String], page: usize) -> Self {
        self.pages = pages;
        self.page = page;
        self
    }

    /// How many rows the bar takes: the tabs and their rule, and a row
    /// for the open tab's pages when it has more than one.
    pub fn height(&self) -> u16 {
        if self.pages.len() > 1 { 3 } else { 2 }
    }

    /// The tabs' row and, under it, the rule, open below the current tab.
    fn tabs(&self) -> (Line<'static>, Line<'static>) {
        let theme = self.theme;
        let mut tabs = Vec::new();
        let mut rule = Vec::new();
        for (i, label) in self.labels.iter().enumerate() {
            let inner = label.width() + 2;
            if i == self.current {
                let edge = Style::new().fg(theme.primary);
                tabs.push(Span::styled("╭", edge));
                tabs.push(Span::styled(
                    format!(" {label} "),
                    Style::new()
                        .fg(theme.text_strong)
                        .add_modifier(Modifier::BOLD),
                ));
                tabs.push(Span::styled("╮", edge));
                rule.push(Span::styled("╯", edge));
                rule.push(Span::raw(" ".repeat(inner)));
                rule.push(Span::styled("╰", edge));
            } else {
                tabs.push(Span::styled(
                    format!("  {label}  "),
                    Style::new().fg(theme.text_subtle),
                ));
                rule.push(Span::styled("─".repeat(inner + 2), theme.separator));
            }
        }
        (Line::from(tabs), Line::from(rule))
    }

    /// The open tab's pages, the one shown marked, then the keys that
    /// move between them, styled as the hints are.
    fn page_row(&self) -> Line<'static> {
        let theme = self.theme;
        let mut spans = vec![Span::raw(INDENT)];
        for (i, page) in self.pages.iter().enumerate() {
            if i > 0 {
                spans.push(Span::raw("  "));
            }
            if i == self.page {
                spans.push(Span::styled("▸ ", theme.primary));
                spans.push(Span::styled(page.clone(), theme.text_strong));
            } else {
                spans.push(Span::styled(format!("  {page}"), theme.text_subtle));
            }
        }
        spans.push(Span::raw(GAP));
        spans.push(Span::styled("[ ]", theme.text));
        spans.push(Span::styled(" page", theme.text_subtle));
        Line::from(spans)
    }
}

impl Widget for TabBar<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let (tabs, mut rule) = self.tabs();
        // The rule runs on to the edge.
        let drawn = rule.width();
        let rest = usize::from(area.width).saturating_sub(drawn);
        rule.spans
            .push(Span::styled("─".repeat(rest), self.theme.separator));
        let mut rows = vec![tabs, rule];
        if self.pages.len() > 1 {
            rows.push(self.page_row());
        }
        for (y, row) in (area.y..area.bottom()).zip(rows) {
            row.render(
                Rect {
                    y,
                    height: 1,
                    ..area
                },
                buf,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(bar: TabBar, width: u16) -> Vec<String> {
        let mut buf = Buffer::empty(Rect::new(0, 0, width, bar.height()));
        bar.render(buf.area, &mut buf);
        (0..buf.area.height)
            .map(|y| {
                (0..width)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }

    fn labels(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_tab_of_several_pages_opens_onto_a_row_of_them() {
        let theme = Theme::default();
        let tabs = labels(&["Overview", "Agents", "Linear", "Settings"]);
        let pages = labels(&["Issues", "Cycles", "Projects"]);
        let bar = TabBar::new(&tabs, 2, &theme).pages(&pages, 1);
        assert_eq!(bar.height(), 3);
        assert_eq!(
            rows(bar, 50),
            [
                "  Overview    Agents  ╭ Linear ╮  Settings",
                "──────────────────────╯        ╰──────────────────",
                "      Issues  ▸ Cycles    Projects      [ ] page",
            ]
        );
    }

    #[test]
    fn a_tab_of_one_page_has_no_row_for_pages() {
        let theme = Theme::default();
        let tabs = labels(&["Overview", "Agents", "Linear"]);
        for pages in [labels(&[]), labels(&["Issues"])] {
            let bar = TabBar::new(&tabs, 0, &theme).pages(&pages, 0);
            assert_eq!(bar.height(), 2);
            assert_eq!(
                rows(bar, 40),
                [
                    "╭ Overview ╮  Agents    Linear",
                    "╯          ╰────────────────────────────",
                ]
            );
        }
    }

    #[test]
    fn the_open_tab_and_the_shown_page_stand_out() {
        let theme = Theme::default();
        let tabs = labels(&["Agents", "Linear"]);
        let pages = labels(&["Issues", "Cycles"]);
        let bar = TabBar::new(&tabs, 1, &theme).pages(&pages, 0);
        let mut buf = Buffer::empty(Rect::new(0, 0, 40, 3));
        bar.render(buf.area, &mut buf);
        // "  Agents  ╭ Linear ╮": the L of the open tab, then the agents'.
        assert_eq!(buf[(12, 0)].fg, theme.text_strong);
        assert!(buf[(12, 0)].modifier.contains(Modifier::BOLD));
        assert_eq!(buf[(2, 0)].fg, theme.text_subtle);
        assert_eq!(buf[(10, 0)].fg, theme.primary, "the tab's edge");
        // "    ▸ Issues    Cycles": the shown page, then the other.
        assert_eq!(buf[(6, 2)].fg, theme.text_strong);
        assert_eq!(buf[(16, 2)].fg, theme.text_subtle);
        // "      [ ] page": the keys as the hints show them.
        assert_eq!(buf[(28, 2)].fg, theme.text);
        assert_eq!(buf[(32, 2)].fg, theme.text_subtle);
    }
}
