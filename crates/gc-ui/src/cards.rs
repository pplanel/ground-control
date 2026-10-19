//! Cards in a grid, as a project's overview shows them.
//!
//! Each [`Card`] is a rounded box with its title on the top border, in a
//! gradient, holding parts drawn by kind: labelled values, lines with a
//! mark, a table, a text. [`CardGrid`] lays them out ([`layout`]):
//!
//! - two columns from [`TWO_COLUMNS_FROM`] columns on, one below;
//! - a wide card spans the grid, below everything before it;
//! - any other card goes in the column that ends highest, the left one
//!   on a tie, so short cards pack under each other;
//! - a card that doesn't fit is cut to what is left of its column, if
//!   its borders and a line fit, else left out.

use gc_domain::member::Presence;
use gc_domain::message::Source;
use gc_domain::page::{Level, Row};
use gc_domain::signal::Tone;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Widget};
use unicode_width::UnicodeWidthStr;

use crate::gradient;
use crate::marker::Marker;
use crate::prose::{self, Prose};
use crate::state::{StatePanel, StateRow};
use crate::table::DataTable;
use crate::text::truncate;
use crate::theme::Theme;

/// From this width on, cards go in two columns.
pub const TWO_COLUMNS_FROM: u16 = 80;

/// The columns between two cards side by side.
const GAP: u16 = 1;

/// The rows a card's borders take.
const BORDERS: u16 = 2;

/// The columns a card's borders and padding take.
const FRAME: u16 = 4;

/// A card: a title, and what it shows, part after part.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// Its title, on its top border.
    pub title: String,
    /// Whether it spans the grid's width.
    pub wide: bool,
    /// What it shows, top to bottom, a blank line apart.
    pub parts: Vec<CardPart>,
}

/// One part of a card.
#[derive(Debug, Clone, PartialEq)]
pub enum CardPart {
    /// Labelled values.
    Stat(Vec<StateRow>),
    /// Lines, each with a mark.
    Lines(Vec<CardLine>),
    /// Rows under headings.
    Table {
        /// The headings.
        columns: Vec<String>,
        /// The rows.
        rows: Vec<Row>,
    },
    /// A text in markdown, wrapped to the card.
    Text(String),
}

/// One line of a card: a mark, a strong lead, what it says, and on the
/// right a quiet detail, such as when.
///
/// ```text
/// ? rooms Edit crates/gc-app/src/view.rs                 1m
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CardLine {
    /// The mark it starts with, if any.
    pub mark: Option<Mark>,
    /// Who or what, before the text, such as an author.
    pub lead: Option<String>,
    /// What it says; cut to fit.
    pub text: String,
    /// On the right, quiet, such as how long ago.
    pub detail: Option<String>,
}

/// A line's mark, by what it means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark {
    /// How much it asks of you.
    Level(Level),
    /// What an agent is doing.
    Presence(Presence),
    /// How a status reads.
    Tone(Tone),
    /// Where an event came from.
    Source(Source),
}

impl Mark {
    fn span(&self, theme: &Theme) -> Span<'static> {
        match self {
            Self::Level(level) => level.span(theme),
            Self::Presence(presence) => presence.span(theme),
            Self::Tone(tone) => tone.span(theme),
            Self::Source(source) => source.span(theme),
        }
    }
}

impl CardPart {
    /// How many rows it takes at `width` columns.
    fn height(&self, width: u16, theme: &Theme) -> u16 {
        let rows = match self {
            Self::Stat(rows) => rows.len(),
            Self::Lines(lines) => lines.len(),
            Self::Table { rows, .. } => rows.len().max(1) + 1,
            Self::Text(text) => prose::lines(text, width, theme).len(),
        };
        u16::try_from(rows).unwrap_or(u16::MAX)
    }

    fn render(&self, theme: &Theme, area: Rect, buf: &mut Buffer) {
        match self {
            Self::Stat(rows) => StatePanel::new(rows, theme).render(area, buf),
            Self::Lines(lines) => {
                for (line, y) in lines.iter().zip(area.y..area.bottom()) {
                    render_line(
                        line,
                        theme,
                        Rect {
                            y,
                            height: 1,
                            ..area
                        },
                        buf,
                    );
                }
            }
            Self::Table { columns, rows } => DataTable::new(columns, rows, theme).render(area, buf),
            Self::Text(text) => Prose::new(text, theme).render(area, buf),
        }
    }
}

/// Draws `line` in the one-row `area`: its mark, lead and text from the
/// left, its detail on the right.
fn render_line(line: &CardLine, theme: &Theme, area: Rect, buf: &mut Buffer) {
    let width = usize::from(area.width);
    let detail = line.detail.as_deref().unwrap_or_default();
    let mut spans = Vec::new();
    if let Some(mark) = &line.mark {
        spans.push(mark.span(theme));
        spans.push(Span::raw(" "));
    }
    if let Some(lead) = &line.lead {
        spans.push(Span::styled(
            lead.clone(),
            Style::new().fg(theme.text_strong),
        ));
        spans.push(Span::raw(" "));
    }
    let used: usize = spans.iter().map(|s| s.content.width()).sum();
    let beside = if detail.is_empty() {
        0
    } else {
        detail.width() + 1
    };
    let room = width.saturating_sub(used + beside);
    spans.push(Span::styled(truncate(&line.text, room), theme.text));
    Line::from(spans).render(area, buf);
    let detail_width = u16::try_from(detail.width()).unwrap_or(u16::MAX);
    if !detail.is_empty() && detail_width < area.width {
        let at = Rect {
            x: area.right() - detail_width,
            width: detail_width,
            ..area
        };
        Line::styled(detail, theme.text_subtle).render(at, buf);
    }
}

impl Card {
    /// How many rows it takes at `width` columns, borders included.
    pub fn height(&self, width: u16, theme: &Theme) -> u16 {
        let inner = width.saturating_sub(FRAME);
        let parts: u16 = self.parts.iter().map(|p| p.height(inner, theme)).sum();
        let gaps = u16::try_from(self.parts.len().saturating_sub(1)).unwrap_or(u16::MAX);
        parts.saturating_add(gaps).saturating_add(BORDERS)
    }

    fn render(&self, theme: &Theme, area: Rect, buf: &mut Buffer) {
        let mut title = vec![Span::raw(" ")];
        title.extend(
            gradient::spans(&self.title, theme.secondary, theme.primary)
                .into_iter()
                .map(|s| s.patch_style(Modifier::BOLD)),
        );
        title.push(Span::raw(" "));
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(theme.separator))
            .title(Line::from(title));
        let inner = block.inner(area).inner(Margin::new(1, 0));
        block.render(area, buf);
        let mut rest = inner;
        for (i, part) in self.parts.iter().enumerate() {
            let gap = u16::from(i > 0).min(rest.height);
            let height = part.height(inner.width, theme).min(rest.height - gap);
            let [_, here, below] = Layout::vertical([
                Constraint::Length(gap),
                Constraint::Length(height),
                Constraint::Fill(1),
            ])
            .areas(rest);
            part.render(theme, here, buf);
            rest = below;
        }
    }
}

/// Where each of `cards` goes in `area`, by the rules in the module docs;
/// `None` for those left out.
pub fn layout(cards: &[Card], area: Rect, theme: &Theme) -> Vec<Option<Rect>> {
    let count = if area.width >= TWO_COLUMNS_FROM { 2 } else { 1 };
    let columns = Layout::horizontal(vec![Constraint::Fill(1); count])
        .spacing(GAP)
        .split(area);
    // Where each column is free from.
    let mut tops = vec![area.y; count];
    cards
        .iter()
        .map(|card| {
            let (x, width, y) = if card.wide || count == 1 {
                let y = tops.iter().copied().max().unwrap_or(area.y);
                (area.x, area.width, y)
            } else {
                let (i, y) = tops
                    .iter()
                    .copied()
                    .enumerate()
                    .min_by_key(|&(i, y)| (y, i))
                    .unwrap_or((0, area.y));
                (columns[i].x, columns[i].width, y)
            };
            let left = area.bottom().saturating_sub(y);
            let height = card.height(width, theme);
            let height = if height <= left {
                height
            } else if left > BORDERS {
                left
            } else {
                return None;
            };
            let rect = Rect::new(x, y, width, height);
            for (column, top) in columns.iter().zip(tops.iter_mut()) {
                if column.x < rect.right() && rect.x < column.right() {
                    *top = rect.bottom();
                }
            }
            Some(rect)
        })
        .collect()
}

/// Cards laid out in a grid ([`layout`]) and drawn.
#[derive(Debug, Clone, Copy)]
pub struct CardGrid<'a> {
    cards: &'a [Card],
    theme: &'a Theme,
}

impl<'a> CardGrid<'a> {
    /// A grid of `cards` in `theme`.
    pub fn new(cards: &'a [Card], theme: &'a Theme) -> Self {
        Self { cards, theme }
    }
}

impl Widget for CardGrid<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let placed = layout(self.cards, area, self.theme);
        for (card, rect) in self.cards.iter().zip(placed) {
            if let Some(rect) = rect {
                card.render(self.theme, rect, buf);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A card titled `title` of `lines` lines, wide or not.
    fn card(title: &str, lines: usize, wide: bool) -> Card {
        Card {
            title: title.into(),
            wide,
            parts: vec![CardPart::Lines(vec![
                CardLine {
                    text: "x".into(),
                    ..CardLine::default()
                };
                lines
            ])],
        }
    }

    fn placed(cards: &[Card], width: u16, height: u16) -> Vec<Option<(u16, u16, u16, u16)>> {
        layout(cards, Rect::new(0, 0, width, height), &Theme::default())
            .into_iter()
            .map(|r| r.map(|r| (r.x, r.y, r.width, r.height)))
            .collect()
    }

    #[test]
    fn wide_screens_have_two_columns_and_cards_pack_under_the_shorter() {
        let cards = [
            card("a", 2, false),
            card("b", 5, false),
            card("c", 1, false),
            card("d", 1, false),
        ];
        assert_eq!(
            placed(&cards, 101, 40),
            [
                Some((0, 0, 50, 4)),
                Some((51, 0, 50, 7)),
                Some((0, 4, 50, 3)),
                Some((0, 7, 50, 3)),
            ],
            "c and d go under a, which ends higher than b; on a tie, left"
        );
    }

    #[test]
    fn narrow_screens_stack_the_cards() {
        let cards = [card("a", 2, false), card("b", 1, false)];
        assert_eq!(
            placed(&cards, TWO_COLUMNS_FROM - 1, 40),
            [Some((0, 0, 79, 4)), Some((0, 4, 79, 3))]
        );
    }

    #[test]
    fn a_wide_card_spans_the_grid_below_everything_before_it() {
        let cards = [
            card("needs", 1, true),
            card("a", 3, false),
            card("b", 1, false),
            card("wide", 1, true),
        ];
        assert_eq!(
            placed(&cards, 100, 40),
            [
                Some((0, 0, 100, 3)),
                Some((0, 3, 50, 5)),
                Some((51, 3, 49, 3)),
                Some((0, 8, 100, 3)),
            ]
        );
    }

    #[test]
    fn a_card_that_doesnt_fit_is_cut_or_left_out() {
        let cards = [
            card("a", 3, false),
            card("b", 5, false),
            card("c", 1, false),
        ];
        assert_eq!(
            placed(&cards, 60, 9),
            [Some((0, 0, 60, 5)), Some((0, 5, 60, 4)), None],
            "b is cut to what is left; c has no room"
        );
    }

    #[test]
    fn a_card_is_titled_on_its_rounded_border_and_lines_keep_their_detail() {
        let cards = [Card {
            title: "Recent".into(),
            wide: false,
            parts: vec![CardPart::Lines(vec![CardLine {
                mark: None,
                lead: Some("Liet".into()),
                text: "Domain crate is in; presenters next.".into(),
                detail: Some("4m".into()),
            }])],
        }];
        let theme = Theme::default();
        let mut buf = Buffer::empty(Rect::new(0, 0, 30, 3));
        CardGrid::new(&cards, &theme).render(buf.area, &mut buf);
        let line = |y: u16| {
            (0..30)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
        };
        assert_eq!(line(0), "╭ Recent ────────────────────╮");
        assert_eq!(line(1), "│ Liet Domain crate is i… 4m │");
        assert_eq!(line(2), "╰────────────────────────────╯");
    }
}
