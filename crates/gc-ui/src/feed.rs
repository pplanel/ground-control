//! A feed of messages, newest at the bottom, as a chat shows it.

use gc_domain::message::{PermissionState, Source};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{List, ListDirection, ListItem, ListState, StatefulWidget, Widget};
use unicode_width::UnicodeWidthStr;

use crate::markdown::{self, Format};
use crate::marker::Marker;
use crate::text::{truncate, wrap_after};
use crate::theme::Theme;

/// The widest a room name gets in the feed's room column.
const ROOM_COLUMN_MAX: usize = 16;

/// One message as the feed shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedRow {
    /// When, already relative to now: `now`, `4m`, `2h`, `3d`.
    pub time: String,
    /// The room it came from, for feeds that mix rooms.
    pub room: Option<String>,
    /// What it says.
    pub line: FeedLine,
}

/// The body of a feed row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedLine {
    /// A member said something.
    Chat {
        /// Who.
        author: Author,
        /// What, in markdown: drawn with its emphasis, code, lists and
        /// tables rather than their marks.
        text: String,
    },
    /// Something happened around the project.
    Event {
        /// Where it comes from.
        source: Source,
        /// What happened.
        text: String,
    },
    /// What a member is writing, not a message yet: an agent's reply as
    /// it streams in. Drawn faint, after everything else.
    Typing {
        /// Who.
        author: Author,
        /// What so far.
        text: String,
    },
    /// An agent asks before going on.
    Permission {
        /// The agent asking.
        author: Author,
        /// The tool it wants, such as `Bash`.
        tool: String,
        /// What exactly.
        summary: String,
        /// Whether someone decided.
        state: PermissionState,
    },
}

/// Who wrote a message, as far as drawing goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Author {
    /// The name to show.
    pub name: String,
    /// Person or agent; they read in different colors.
    pub kind: AuthorKind,
}

/// Whether an author is a person or an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorKind {
    /// A person.
    Human,
    /// An agent.
    Agent,
}

impl Author {
    /// The name in its kind's color.
    pub(crate) fn span(&self, theme: &Theme) -> Span<'static> {
        let color = match self.kind {
            AuthorKind::Human => theme.text_strong,
            AuthorKind::Agent => theme.secondary,
        };
        Span::styled(self.name.clone(), Style::new().fg(color))
    }
}

/// Messages oldest to newest, drawn from the bottom up so the newest sits
/// just above whatever comes below, and older ones scroll off the top.
///
/// Each row starts with the time and, when rows carry one, the room; the
/// text wraps under itself, never under the time. The selected row is
/// highlighted while the feed has focus, and the feed scrolls to keep it in
/// view.
#[derive(Debug, Clone, Copy)]
pub struct Feed<'a> {
    rows: &'a [FeedRow],
    selected: Option<usize>,
    focused: bool,
    theme: &'a Theme,
}

impl<'a> Feed<'a> {
    /// A feed of `rows`, oldest first, in `theme`.
    pub fn new(rows: &'a [FeedRow], theme: &'a Theme) -> Self {
        Self {
            rows,
            selected: None,
            focused: false,
            theme,
        }
    }

    /// Selects the row at `index`, counted from the oldest.
    pub fn selected(mut self, index: Option<usize>) -> Self {
        self.selected = index;
        self
    }

    /// Whether the feed has focus, which shows the selection.
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    fn room_column(&self) -> usize {
        self.rows
            .iter()
            .filter_map(|r| r.room.as_deref())
            .map(UnicodeWidthStr::width)
            .max()
            .unwrap_or(0)
            .min(ROOM_COLUMN_MAX)
    }

    fn item(
        &self,
        row: &FeedRow,
        width: usize,
        room_column: usize,
        height: usize,
    ) -> ListItem<'static> {
        let theme = self.theme;
        let mut prefix = vec![Span::styled(format!("{:>3} ", row.time), theme.text_subtle)];
        if room_column > 0 {
            let room = truncate(row.room.as_deref().unwrap_or_default(), room_column);
            prefix.push(Span::styled(format!("{room:<room_column$} "), theme.text));
        }
        let indent = Line::from(prefix.clone()).width();
        let (head, body, body_style, format) = self.parts(&row.line);
        let head_width = Line::from(head.clone()).width();
        let room = width.saturating_sub(indent);
        let lines: Vec<Line<'static>> = match format {
            Format::Markdown => markdown::lines(&body, head_width, room, theme, body_style),
            Format::Plain => None,
        }
        .unwrap_or_else(|| {
            wrap_after(head_width, &body, room)
                .into_iter()
                .map(|line| Line::from(Span::styled(line, body_style)))
                .collect()
        });

        let mut first = prefix;
        first.extend(head);
        match lines.first() {
            Some(line) => first.extend(line.spans.iter().cloned()),
            None => first.push(Span::styled(String::new(), body_style)),
        }
        // A row taller than the feed can't be drawn at all, and would blank
        // the feed when it scrolls into view: it shows what fits, and says
        // how much more there is.
        let fits = height.saturating_sub(2).max(1);
        let cut = lines.len() > fits;
        let rest = lines
            .iter()
            .skip(1)
            .take(if cut {
                fits.saturating_sub(1)
            } else {
                usize::MAX
            })
            .map(|line| {
                Line::from_iter(
                    std::iter::once(Span::raw(" ".repeat(indent)))
                        .chain(line.spans.iter().cloned()),
                )
            })
            .chain(cut.then(|| {
                Line::from(vec![
                    Span::raw(" ".repeat(indent)),
                    Span::styled(
                        format!("… {} more lines · enter to read", lines.len() - fits),
                        theme.text_subtle,
                    ),
                ])
            }));
        // A request waiting is a card: it says how to answer it.
        let keys = matches!(
            row.line,
            FeedLine::Permission {
                state: PermissionState::Pending,
                ..
            }
        )
        .then(|| {
            Line::from(vec![
                Span::raw(" ".repeat(indent)),
                Span::styled("a", theme.text_strong),
                Span::styled(" approve", theme.text_subtle),
                Span::styled(" · ", theme.separator),
                Span::styled("d", theme.text_strong),
                Span::styled(" deny", theme.text_subtle),
            ])
        });
        ListItem::new(Text::from_iter(
            std::iter::once(Line::from(first)).chain(rest).chain(keys),
        ))
    }

    /// The styled lead of a row (author, marker), its wrappable text, the
    /// text's style, and how the text reads: a chat message as markdown.
    fn parts(&self, line: &FeedLine) -> (Vec<Span<'static>>, String, Style, Format) {
        let theme = self.theme;
        match line {
            FeedLine::Chat { author, text } => (
                vec![author.span(theme), Span::raw(" ")],
                text.clone(),
                Style::new().fg(theme.text),
                Format::Markdown,
            ),
            FeedLine::Typing { author, text } => (
                vec![author.span(theme), Span::raw(" ")],
                format!("{text}▍"),
                Style::new()
                    .fg(theme.text_subtle)
                    .add_modifier(Modifier::ITALIC),
                Format::Plain,
            ),
            FeedLine::Event { source, text } => (
                vec![source.span(theme), Span::raw(" ")],
                text.clone(),
                Style::new().fg(theme.text_subtle),
                Format::Plain,
            ),
            FeedLine::Permission {
                author,
                tool,
                summary,
                state,
            } => (
                vec![
                    state.span(theme),
                    Span::raw(" "),
                    author.span(theme),
                    Span::raw(" "),
                    Span::styled(tool.clone(), theme.text_strong),
                    Span::raw(" "),
                ],
                summary.clone(),
                Style::new().fg(theme.text),
                Format::Plain,
            ),
        }
    }
}

/// The height a row is cut to in a feed `height` rows tall: a third of it.
/// The list draws only whole rows, so a row nearly as tall as the feed
/// leaves the space above it blank once the rows below take some: older
/// messages seem gone. A cut row opens whole with Enter.
fn tallest(height: u16) -> usize {
    (usize::from(height) / 3).max(5)
}

impl Widget for Feed<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let width = area.width as usize;
        let room_column = self.room_column();
        // Drawn bottom up, so the list holds the newest row first.
        let items: Vec<ListItem> = self
            .rows
            .iter()
            .rev()
            .map(|row| self.item(row, width, room_column, tallest(area.height)))
            .collect();
        let selected = self.selected.map(|i| self.rows.len().saturating_sub(1 + i));
        let highlight = if self.focused {
            Style::new().bg(self.theme.selection)
        } else {
            Style::new()
        };
        let list = List::new(items)
            .direction(ListDirection::BottomToTop)
            .highlight_style(highlight);
        StatefulWidget::render(
            list,
            area,
            buf,
            &mut ListState::default().with_selected(selected),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn chat(text: &str) -> FeedRow {
        FeedRow {
            time: "now".into(),
            room: None,
            line: FeedLine::Chat {
                author: Author {
                    name: "claude".into(),
                    kind: AuthorKind::Agent,
                },
                text: text.into(),
            },
        }
    }

    /// What a feed of `rows` shows in `width` × `height` with `selected`.
    fn shown(rows: &[FeedRow], selected: Option<usize>, width: u16, height: u16) -> String {
        let theme = Theme::default();
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|f| {
                f.render_widget(
                    Feed::new(rows, &theme).selected(selected).focused(true),
                    f.area(),
                )
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_selected_row_is_always_on_screen() {
        let long = "palavra ".repeat(60);
        let mut rows: Vec<FeedRow> = (0..20).map(|i| chat(&format!("msg {i}"))).collect();
        rows.insert(5, chat(&format!("LONGA {long}")));
        rows.push(chat(&format!("ULTIMA {long}")));
        for selected in [0, 4, 5, 6, 12, rows.len() - 1] {
            let screen = shown(&rows, Some(selected), 40, 10);
            let want = match &rows[selected].line {
                FeedLine::Chat { text, .. } => text
                    .split_whitespace()
                    .take(2)
                    .collect::<Vec<_>>()
                    .join(" "),
                _ => unreachable!(),
            };
            assert!(
                screen.contains(&want),
                "row {selected} ({want:?}) not shown:\n{screen}"
            );
        }
    }
    #[test]
    fn a_chat_messages_markdown_is_drawn_under_itself() {
        let screen = shown(
            &[chat("**Done**: `cargo test` passes\n- one\n- two")],
            None,
            30,
            30,
        );
        let lines: Vec<&str> = screen.lines().map(str::trim_end).collect();
        assert_eq!(
            lines[25..],
            [
                "now claude Done: cargo test",
                "    passes",
                "",
                "    • one",
                "    • two",
            ]
        );
    }

    #[test]
    fn older_rows_fill_the_feed_above_a_selected_row_near_the_end() {
        let mut rows: Vec<FeedRow> = (0..30)
            .map(|n| chat(&format!("old {n} {}", "long old reply ".repeat(200))))
            .collect();
        rows.push(chat("the edit"));
        rows.push(chat("pedro's line"));
        rows.push(chat(&"a long reply that wraps ".repeat(60)));
        // Selected: the edit, third from the end.
        let screen = shown(&rows, Some(30), 80, 30);
        assert!(screen.contains("old 29"), "{screen}");
        assert!(screen.contains("the edit"), "{screen}");
    }
}
