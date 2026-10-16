//! A connector's table, as a room tab shows it.

use gc_domain::signal::Value;
use gc_domain::tab::Row;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Row as TableRow, StatefulWidget, Table, TableState, Widget};
use unicode_width::UnicodeWidthStr;

use crate::marker::Marker;
use crate::theme::Theme;

/// The widest a column gets before it's cut, unless it is the last.
const COLUMN_MAX: usize = 36;

/// Rows under quiet headings; each cell drawn by what its value means: a
/// status with its tone's marker and color, text and counts plain. The
/// selected row is highlighted while the table has focus.
#[derive(Debug, Clone, Copy)]
pub struct DataTable<'a> {
    columns: &'a [String],
    rows: &'a [Row],
    selected: Option<usize>,
    focused: bool,
    theme: &'a Theme,
}

impl<'a> DataTable<'a> {
    /// A table of `rows` under `columns`, in `theme`.
    pub fn new(columns: &'a [String], rows: &'a [Row], theme: &'a Theme) -> Self {
        Self {
            columns,
            rows,
            selected: None,
            focused: false,
            theme,
        }
    }

    /// Which row is selected.
    pub fn selected(mut self, row: Option<usize>) -> Self {
        self.selected = row;
        self
    }

    /// Whether the table has focus, which shows the selection.
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    fn cell(&self, value: &Value) -> Line<'static> {
        let theme = self.theme;
        match value {
            Value::Status { tone, text } => Line::from(vec![
                tone.span(theme),
                Span::styled(format!(" {text}"), tone.style(theme)),
            ]),
            Value::Count(n) => Line::styled(n.to_string(), theme.text),
            Value::Text(text) => Line::styled(text.clone(), theme.text),
        }
    }

    /// Each column as wide as its widest heading or cell, up to a limit;
    /// the last takes what is left.
    fn widths(&self) -> Vec<Constraint> {
        let last = self.columns.len().saturating_sub(1);
        (0..self.columns.len())
            .map(|i| {
                if i == last {
                    return Constraint::Fill(1);
                }
                let widest = self
                    .rows
                    .iter()
                    .filter_map(|row| row.get(i))
                    .map(|v| self.cell(v).width())
                    .chain([self.columns[i].width()])
                    .max()
                    .unwrap_or(0)
                    .min(COLUMN_MAX);
                Constraint::Length(u16::try_from(widest).unwrap_or(u16::MAX))
            })
            .collect()
    }
}

impl Widget for DataTable<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let theme = self.theme;
        if self.rows.is_empty() {
            Line::styled("nothing here", theme.offline).render(area, buf);
            return;
        }
        let header = TableRow::new(
            self.columns
                .iter()
                .map(|c| Cell::from(Span::styled(c.clone(), theme.text_subtle))),
        );
        let rows = self
            .rows
            .iter()
            .map(|row| TableRow::new(row.iter().map(|v| Cell::from(self.cell(v)))));
        let highlight = if self.focused {
            Style::new()
                .bg(theme.selection)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::new()
        };
        let table = Table::new(rows, self.widths())
            .header(header)
            .column_spacing(2)
            .row_highlight_style(highlight);
        StatefulWidget::render(
            table,
            area,
            buf,
            &mut TableState::default().with_selected(self.selected),
        );
    }
}
