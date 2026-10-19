//! Markdown as the feed and the reader draw it: what agents write, with
//! its emphasis, code, lists, quotes and tables, laid out to a width.
//!
//! A text is read in two steps. Parsing turns it into blocks that don't
//! depend on the width: paragraphs as runs of styled words, code as its
//! lines, tables as cells. Laying out wraps those blocks to the columns
//! there are. Line breaks inside a paragraph are kept, as a chat keeps
//! them, rather than joined as a web page would.
//!
//! A text with no markdown in it is left to the caller, which draws it as
//! it always has: [`lines`] returns `None` for it.

use std::mem;

use pulldown_cmark::{Alignment, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::theme::Theme;

/// How a text is meant to be read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Format {
    /// As it is: line breaks and spaces kept, nothing marked up.
    #[default]
    Plain,
    /// As markdown, the way agents write.
    Markdown,
}

/// The columns between two table columns.
const COLUMN_GAP: &str = " │ ";

/// The narrowest a table column gets before the table is shown as its
/// raw lines instead.
const NARROWEST_COLUMN: usize = 3;

/// The columns a tab stands for in a code block.
const TAB: &str = "    ";

/// `text` as markdown, wrapped to lines of at most `width` columns, where
/// the first line starts after something `head` columns wide (an author).
/// Lines carry their own indentation, such as a list's, but not the
/// caller's. `base` is the style of ordinary text.
///
/// `None` when `text` has no markdown in it, so plain text is drawn as it
/// always was.
///
/// ```
/// use gc_ui::markdown::lines;
/// use gc_ui::Theme;
/// use ratatui::style::Style;
///
/// let theme = Theme::default();
/// let shown = lines("**Done**: `cargo test` passes.", 0, 40, &theme, Style::new()).unwrap();
/// assert_eq!(shown[0].to_string(), "Done: cargo test passes.");
/// assert_eq!(lines("just words", 0, 40, &theme, Style::new()), None);
/// ```
pub fn lines(
    text: &str,
    head: usize,
    width: usize,
    theme: &Theme,
    base: Style,
) -> Option<Vec<Line<'static>>> {
    let events: Vec<Event> = Parser::new_ext(text, options()).collect();
    if events.iter().all(plain) {
        return None;
    }
    let blocks = Builder::new(theme, base).build(events);
    Some(layout(&blocks, head, width, theme))
}

/// The markdown agents write: CommonMark with GitHub's tables,
/// strikethrough and task lists.
fn options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS
}

/// Whether `event` is one plain text is made of: paragraphs of words, line
/// breaks, and what looks like HTML, which is shown as written anyway.
fn plain(event: &Event) -> bool {
    matches!(
        event,
        Event::Start(Tag::Paragraph | Tag::HtmlBlock)
            | Event::End(TagEnd::Paragraph | TagEnd::HtmlBlock)
            | Event::Text(_)
            | Event::SoftBreak
            | Event::HardBreak
            | Event::Html(_)
            | Event::InlineHtml(_)
    )
}

/// One line's worth of styled text.
type Spans = Vec<Span<'static>>;

/// What starts a block's lines: its first line's (a list bullet, a quote's
/// bar) and the others'.
#[derive(Debug, Clone, Default)]
struct Prefix {
    /// Before the first line.
    first: Spans,
    /// Before every other line.
    rest: Spans,
}

/// A part of a text, parsed but not yet laid out to a width.
#[derive(Debug)]
enum Block {
    /// Text that wraps at words: a paragraph, a heading, an item. Each of
    /// its lines starts a new line, as the text broke there.
    Text {
        /// What starts its lines.
        prefix: Prefix,
        /// Its lines.
        lines: Vec<Spans>,
    },
    /// Lines shown as they are and cut where too wide: a code block.
    Verbatim {
        /// What starts its lines.
        prefix: Prefix,
        /// Its lines.
        lines: Vec<String>,
        /// Their style.
        style: Style,
    },
    /// A table, its head first.
    Table {
        /// What starts its lines.
        prefix: Prefix,
        /// How each column lines up.
        aligns: Vec<Alignment>,
        /// Rows of cells.
        rows: Vec<Vec<Spans>>,
        /// How many of the rows are its head.
        head: usize,
    },
    /// A line across: a thematic break.
    Rule {
        /// What starts it.
        prefix: Prefix,
    },
    /// An empty line between two blocks.
    Blank {
        /// What starts it, such as a quote's bar.
        prefix: Spans,
    },
}

impl Block {
    /// Whether it should start on a line of its own rather than after the
    /// author: anything that doesn't read as a sentence.
    fn stands_apart(&self) -> bool {
        !matches!(self, Block::Text { .. })
    }
}

/// A block holding others.
#[derive(Debug)]
enum Container {
    /// A block quote, and whether a line of it has been drawn: the empty
    /// line setting it apart from what came before has no bar yet.
    Quote { begun: bool },
    /// A list: the next item's number, if it is numbered, and how many
    /// items it has had so far.
    List { next: Option<u64>, items: usize },
    /// A list item: its marker until its first line takes it, and how wide
    /// the marker is, which is how far its other lines are indented.
    Item {
        marker: Option<String>,
        width: usize,
    },
}

/// The block being read.
#[derive(Debug)]
enum Leaf {
    /// Wrapping text.
    Text { prefix: Prefix, lines: Vec<Spans> },
    /// A code block's text so far.
    Code { prefix: Prefix, text: String },
    /// A table so far.
    Table {
        prefix: Prefix,
        aligns: Vec<Alignment>,
        rows: Vec<Vec<Spans>>,
        head: usize,
        row: Vec<Spans>,
        cell: Spans,
    },
}

/// Turns parser events into [`Block`]s.
struct Builder<'t> {
    theme: &'t Theme,
    blocks: Vec<Block>,
    containers: Vec<Container>,
    /// Inline styles in effect, innermost last; the first is the base.
    styles: Vec<Style>,
    leaf: Option<Leaf>,
    /// Whether the next block is set apart from the last by an empty line.
    gap: bool,
    /// The links being read: where each goes and its text so far.
    links: Vec<(String, String)>,
}

impl<'t> Builder<'t> {
    fn new(theme: &'t Theme, base: Style) -> Self {
        Self {
            theme,
            blocks: Vec::new(),
            containers: Vec::new(),
            styles: vec![base],
            leaf: None,
            gap: false,
            links: Vec::new(),
        }
    }

    fn style(&self) -> Style {
        self.styles.last().copied().unwrap_or_default()
    }

    fn push_style(&mut self, patch: Style) {
        self.styles.push(self.style().patch(patch));
    }

    fn pop_style(&mut self) {
        if self.styles.len() > 1 {
            self.styles.pop();
        }
    }

    fn build(mut self, events: Vec<Event>) -> Vec<Block> {
        for event in events {
            self.event(event);
        }
        self.finish();
        self.blocks
    }

    fn event(&mut self, event: Event) {
        let theme = self.theme;
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => {
                if let Some(Leaf::Code { text: code, .. }) = &mut self.leaf {
                    code.push_str(&text);
                } else {
                    self.text(&text, self.style());
                }
            }
            Event::Code(code) => {
                let style = self
                    .style()
                    .patch(Style::new().fg(theme.code).bg(theme.separator));
                self.text(&code, style);
            }
            Event::Html(html) | Event::InlineHtml(html) => self.text(&html, self.style()),
            Event::InlineMath(math) | Event::DisplayMath(math) => self.text(&math, self.style()),
            Event::FootnoteReference(name) => self.text(&format!("[^{name}]"), self.style()),
            Event::SoftBreak | Event::HardBreak => self.text("\n", self.style()),
            Event::Rule => {
                self.close_leaf();
                let prefix = self.open_block();
                self.blocks.push(Block::Rule { prefix });
                self.gap = true;
            }
            Event::TaskListMarker(done) => {
                let mark = if done { "[x] " } else { "[ ] " };
                self.text(mark, Style::new().fg(theme.text_subtle));
            }
        }
    }

    fn start(&mut self, tag: Tag) {
        let theme = self.theme;
        match tag {
            Tag::Paragraph | Tag::HtmlBlock => {
                self.close_leaf();
                self.open_text();
            }
            Tag::Heading { level, .. } => {
                self.close_leaf();
                self.open_text();
                let mut style = Style::new().fg(theme.heading).add_modifier(Modifier::BOLD);
                if level == HeadingLevel::H1 {
                    style = style.add_modifier(Modifier::UNDERLINED);
                }
                self.push_style(style);
            }
            Tag::BlockQuote(_) => {
                self.close_leaf();
                self.containers.push(Container::Quote { begun: false });
                self.push_style(Style::new().add_modifier(Modifier::ITALIC));
            }
            Tag::CodeBlock(_) => {
                self.close_leaf();
                let mut prefix = self.open_block();
                let bar = Span::styled("▎ ", Style::new().fg(theme.separator));
                prefix.first.push(bar.clone());
                prefix.rest.push(bar);
                self.leaf = Some(Leaf::Code {
                    prefix,
                    text: String::new(),
                });
            }
            Tag::List(start) => {
                self.close_leaf();
                // A list inside an item follows the item's text closely.
                if self.in_item() {
                    self.gap = false;
                }
                self.containers.push(Container::List {
                    next: start,
                    items: 0,
                });
            }
            Tag::Item => {
                self.close_leaf();
                let depth = self
                    .containers
                    .iter()
                    .filter(|c| matches!(c, Container::List { .. }))
                    .count();
                let marker = match self.containers.last_mut() {
                    Some(Container::List { next, items }) => {
                        // Items of a list follow each other closely.
                        if *items > 0 {
                            self.gap = false;
                        }
                        *items += 1;
                        match next {
                            Some(n) => {
                                let marker = format!("{n}. ");
                                *n += 1;
                                marker
                            }
                            None => bullet(depth).to_string(),
                        }
                    }
                    _ => bullet(depth).to_string(),
                };
                let width = marker.width();
                self.containers.push(Container::Item {
                    marker: Some(marker),
                    width,
                });
            }
            Tag::Table(aligns) => {
                self.close_leaf();
                let prefix = self.open_block();
                self.leaf = Some(Leaf::Table {
                    prefix,
                    aligns,
                    rows: Vec::new(),
                    head: 0,
                    row: Vec::new(),
                    cell: Vec::new(),
                });
            }
            Tag::TableHead | Tag::TableRow => {
                if let Some(Leaf::Table { row, .. }) = &mut self.leaf {
                    row.clear();
                }
            }
            Tag::TableCell => {
                if let Some(Leaf::Table { cell, .. }) = &mut self.leaf {
                    cell.clear();
                }
            }
            Tag::Emphasis => self.push_style(Style::new().add_modifier(Modifier::ITALIC)),
            Tag::Strong => self.push_style(
                Style::new()
                    .fg(theme.text_strong)
                    .add_modifier(Modifier::BOLD),
            ),
            Tag::Strikethrough => self.push_style(Style::new().add_modifier(Modifier::CROSSED_OUT)),
            Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                self.links.push((dest_url.to_string(), String::new()));
                self.push_style(
                    Style::new()
                        .fg(theme.link)
                        .add_modifier(Modifier::UNDERLINED),
                );
            }
            // Superscripts, footnotes and the like aren't turned on; what
            // they hold reads as ordinary text.
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::HtmlBlock | TagEnd::CodeBlock | TagEnd::Table => {
                self.close_leaf();
            }
            TagEnd::Heading(_) => {
                self.pop_style();
                self.close_leaf();
            }
            TagEnd::BlockQuote(_) => {
                self.close_leaf();
                self.pop_style();
                self.containers.pop();
                self.gap = true;
            }
            TagEnd::List(_) => {
                self.close_leaf();
                self.containers.pop();
                self.gap = true;
            }
            TagEnd::Item => {
                self.close_leaf();
                self.containers.pop();
            }
            TagEnd::TableHead | TagEnd::TableRow => {
                if let Some(Leaf::Table {
                    rows, row, head, ..
                }) = &mut self.leaf
                {
                    rows.push(mem::take(row));
                    if tag == TagEnd::TableHead {
                        *head = rows.len();
                    }
                }
            }
            TagEnd::TableCell => {
                if let Some(Leaf::Table { row, cell, .. }) = &mut self.leaf {
                    row.push(mem::take(cell));
                }
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => self.pop_style(),
            TagEnd::Link | TagEnd::Image => {
                self.pop_style();
                if let Some((url, text)) = self.links.pop()
                    && !url.is_empty()
                    && url != text
                    && url.strip_prefix("mailto:") != Some(text.as_str())
                {
                    let subtle = Style::new().fg(self.theme.text_subtle);
                    self.text(&format!(" ({url})"), subtle);
                }
            }
            _ => {}
        }
    }

    /// Whether what is read now is inside a list item.
    fn in_item(&self) -> bool {
        self.containers
            .iter()
            .any(|c| matches!(c, Container::Item { .. }))
    }

    /// Starts a block: sets it apart from the last with an empty line when
    /// it should be, and says what starts its lines. The innermost item's
    /// marker goes to the first block that asks.
    fn open_block(&mut self) -> Prefix {
        let subtle = Style::new().fg(self.theme.text_subtle);
        if mem::take(&mut self.gap) && !self.blocks.is_empty() {
            let prefix = self
                .containers
                .iter()
                .filter(|c| matches!(c, Container::Quote { begun: true }))
                .map(|_| Span::styled("│", subtle))
                .collect();
            self.blocks.push(Block::Blank { prefix });
        }
        let mut prefix = Prefix::default();
        for container in &mut self.containers {
            match container {
                Container::Quote { begun } => {
                    *begun = true;
                    prefix.first.push(Span::styled("│ ", subtle));
                    prefix.rest.push(Span::styled("│ ", subtle));
                }
                Container::List { .. } => {}
                Container::Item { marker, width } => {
                    let indent = Span::raw(" ".repeat(*width));
                    match marker.take() {
                        Some(marker) => prefix.first.push(Span::styled(marker, subtle)),
                        None => prefix.first.push(indent.clone()),
                    }
                    prefix.rest.push(indent);
                }
            }
        }
        prefix
    }

    fn open_text(&mut self) {
        let prefix = self.open_block();
        self.leaf = Some(Leaf::Text {
            prefix,
            lines: vec![Vec::new()],
        });
    }

    /// Adds `text` in `style` to what is being read, starting a paragraph
    /// if nothing is: a tight list's items hold their text bare.
    fn text(&mut self, text: &str, style: Style) {
        if let Some((_, link)) = self.links.last_mut() {
            link.push_str(text);
        }
        if self.leaf.is_none() {
            self.open_text();
        }
        match &mut self.leaf {
            Some(Leaf::Text { lines, .. }) => {
                for (i, part) in text.split('\n').enumerate() {
                    if i > 0 {
                        lines.push(Vec::new());
                    }
                    if let Some(line) = lines.last_mut() {
                        push(line, part, style);
                    }
                }
            }
            Some(Leaf::Code { text: code, .. }) => code.push_str(text),
            Some(Leaf::Table { cell, .. }) => push(cell, &text.replace('\n', " "), style),
            None => {}
        }
    }

    /// Ends the block being read, if any.
    fn close_leaf(&mut self) {
        let Some(leaf) = self.leaf.take() else {
            return;
        };
        let block = match leaf {
            Leaf::Text { prefix, mut lines } => {
                while lines.len() > 1 && lines.last().is_some_and(|l| width(l) == 0) {
                    lines.pop();
                }
                Block::Text { prefix, lines }
            }
            Leaf::Code { prefix, text } => Block::Verbatim {
                prefix,
                lines: text
                    .strip_suffix('\n')
                    .unwrap_or(&text)
                    .split('\n')
                    .map(|l| l.replace('\t', TAB))
                    .collect(),
                style: Style::new().fg(self.theme.hint),
            },
            Leaf::Table {
                prefix,
                aligns,
                rows,
                head,
                ..
            } => Block::Table {
                prefix,
                aligns,
                rows,
                head,
            },
        };
        self.blocks.push(block);
        self.gap = true;
    }

    fn finish(&mut self) {
        self.close_leaf();
    }
}

/// A list's bullet at `depth`, counted from 1.
fn bullet(depth: usize) -> &'static str {
    match depth {
        0 | 1 => "• ",
        2 => "◦ ",
        _ => "▪ ",
    }
}

/// Adds `text` in `style` to `line`, joining the last span when it has the
/// same style.
fn push(line: &mut Spans, text: &str, style: Style) {
    if text.is_empty() {
        return;
    }
    match line.last_mut() {
        Some(last) if last.style == style => last.content.to_mut().push_str(text),
        _ => line.push(Span::styled(text.to_string(), style)),
    }
}

/// How many columns `spans` take.
fn width(spans: &[Span]) -> usize {
    spans.iter().map(|s| s.content.width()).sum()
}

/// `blocks` laid out to `width` columns, the first line `head` columns
/// shorter.
fn layout(blocks: &[Block], head: usize, width: usize, theme: &Theme) -> Vec<Line<'static>> {
    let mut out: Vec<Spans> = Vec::new();
    for block in blocks {
        // What isn't a sentence starts under the author, not beside it.
        if out.is_empty() && head > 0 && block.stands_apart() {
            out.push(Vec::new());
        }
        let head = if out.is_empty() { head } else { 0 };
        let lines = match block {
            Block::Text { prefix, lines } => {
                let first = width
                    .saturating_sub(head)
                    .saturating_sub(self::width(&prefix.first));
                let rest = width.saturating_sub(self::width(&prefix.rest));
                prefixed(prefix, wrap(lines, first, rest))
            }
            Block::Verbatim {
                prefix,
                lines,
                style,
            } => {
                let first = width.saturating_sub(self::width(&prefix.first));
                let rest = width.saturating_sub(self::width(&prefix.rest));
                let mut chopped = Vec::new();
                for line in lines {
                    let limit = if chopped.is_empty() { first } else { rest };
                    chopped.extend(chop(line, *style, limit, rest));
                }
                prefixed(prefix, chopped)
            }
            Block::Table {
                prefix,
                aligns,
                rows,
                head,
            } => {
                let room = width.saturating_sub(self::width(&prefix.rest));
                let lines = table(rows, aligns, *head, room, theme).unwrap_or_else(|| {
                    // Too narrow for columns: the rows as written.
                    let raw: Vec<Spans> = rows.iter().map(|row| raw_row(row, theme)).collect();
                    wrap(&raw, room, room)
                });
                prefixed(prefix, lines)
            }
            Block::Rule { prefix } => {
                let room = width.saturating_sub(self::width(&prefix.first));
                let rule = Span::styled("─".repeat(room), Style::new().fg(theme.separator));
                prefixed(prefix, vec![vec![rule]])
            }
            Block::Blank { prefix } => vec![prefix.clone()],
        };
        out.extend(lines);
    }
    out.into_iter().map(Line::from).collect()
}

/// `lines` behind `prefix`: its first line behind the first prefix, the
/// others behind the rest.
fn prefixed(prefix: &Prefix, lines: Vec<Spans>) -> Vec<Spans> {
    lines
        .into_iter()
        .enumerate()
        .map(|(i, line)| {
            let mut out = if i == 0 {
                prefix.first.clone()
            } else {
                prefix.rest.clone()
            };
            out.extend(line);
            out
        })
        .collect()
}

/// A word and the space before it, as wrapping sees them.
#[derive(Debug, Default)]
struct Word {
    space: Spans,
    space_width: usize,
    word: Spans,
    width: usize,
}

/// The words of `line`, each with the space before it. Space after the
/// last word is dropped.
fn words(line: &[Span<'static>]) -> Vec<Word> {
    let mut words = Vec::new();
    let mut current = Word::default();
    for span in line {
        let mut rest = span.content.as_ref();
        while let Some(c) = rest.chars().next() {
            let space = c.is_whitespace();
            let end = rest
                .find(|c: char| c.is_whitespace() != space)
                .unwrap_or(rest.len());
            let (piece, tail) = rest.split_at(end);
            rest = tail;
            if space {
                if !current.word.is_empty() {
                    words.push(mem::take(&mut current));
                }
                push(&mut current.space, piece, span.style);
                current.space_width += piece.width();
            } else {
                push(&mut current.word, piece, span.style);
                current.width += piece.width();
            }
        }
    }
    if !current.word.is_empty() {
        words.push(current);
    }
    words
}

/// `lines` wrapped at words: the first line out holds at most `first`
/// columns, the others `rest`. A line that breaks in the text breaks here
/// too; a word longer than a line is split.
fn wrap(lines: &[Spans], first: usize, rest: usize) -> Vec<Spans> {
    let mut out: Vec<Spans> = Vec::new();
    let limit = |started: bool| (if started { rest } else { first }).max(1);
    for line in lines {
        let mut current: Spans = Vec::new();
        let mut used = 0;
        for word in words(line) {
            if used + word.space_width + word.width <= limit(!out.is_empty()) {
                for span in word.space.into_iter().chain(word.word) {
                    push(&mut current, &span.content, span.style);
                }
                used += word.space_width + word.width;
                continue;
            }
            if used > 0 {
                out.push(mem::take(&mut current));
                used = 0;
            }
            if word.width <= limit(!out.is_empty()) {
                current = word.word;
                used = word.width;
                continue;
            }
            // Longer than a line: as much as fits on each.
            for span in word.word {
                for grapheme in span.content.graphemes(true) {
                    let columns = grapheme.width();
                    if used > 0 && used + columns > limit(!out.is_empty()) {
                        out.push(mem::take(&mut current));
                        used = 0;
                    }
                    push(&mut current, grapheme, span.style);
                    used += columns;
                }
            }
        }
        out.push(current);
    }
    out
}

/// `line` in `style` cut into pieces: the first at most `first` columns,
/// the others `rest`. An empty line stays one empty line.
fn chop(line: &str, style: Style, first: usize, rest: usize) -> Vec<Spans> {
    let mut out: Vec<Spans> = Vec::new();
    let mut current: Spans = Vec::new();
    let mut used = 0;
    for grapheme in line.graphemes(true) {
        let limit = (if out.is_empty() { first } else { rest }).max(1);
        let columns = grapheme.width();
        if used > 0 && used + columns > limit {
            out.push(mem::take(&mut current));
            used = 0;
        }
        push(&mut current, grapheme, style);
        used += columns;
    }
    out.push(current);
    out
}

/// A table row as markdown writes it: `a | b | c`.
fn raw_row(row: &[Spans], theme: &Theme) -> Spans {
    let mut out = Vec::new();
    for (i, cell) in row.iter().enumerate() {
        if i > 0 {
            out.push(Span::styled(" | ", Style::new().fg(theme.separator)));
        }
        out.extend(cell.iter().cloned());
    }
    out
}

/// `rows` as columns in at most `room` columns, cells wrapped where a
/// column has to be narrower than its widest cell, the first `head` rows
/// bold and ruled off. `None` when even the narrowest columns don't fit.
fn table(
    rows: &[Vec<Spans>],
    aligns: &[Alignment],
    head: usize,
    room: usize,
    theme: &Theme,
) -> Option<Vec<Spans>> {
    let count = rows.iter().map(Vec::len).max().unwrap_or(0);
    if count == 0 {
        return Some(Vec::new());
    }
    let gaps = COLUMN_GAP.width() * (count - 1);
    let natural: Vec<usize> = (0..count)
        .map(|c| {
            rows.iter()
                .filter_map(|row| row.get(c))
                .map(|cell| width(cell))
                .max()
                .unwrap_or(0)
        })
        .collect();
    let widths = column_widths(&natural, room.checked_sub(gaps)?)?;

    let separator = Style::new().fg(theme.separator);
    let strong = Style::new()
        .fg(theme.text_strong)
        .add_modifier(Modifier::BOLD);
    let mut out = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        let cells: Vec<Vec<Spans>> = (0..count)
            .map(|c| {
                let cell = row.get(c).cloned().unwrap_or_default();
                let cell = if r < head {
                    cell.into_iter()
                        .map(|s| Span::styled(s.content, s.style.patch(strong)))
                        .collect()
                } else {
                    cell
                };
                wrap(&[cell], widths[c], widths[c])
            })
            .collect();
        let height = cells.iter().map(Vec::len).max().unwrap_or(1);
        for y in 0..height {
            let mut line = Vec::new();
            for (c, cell) in cells.iter().enumerate() {
                if c > 0 {
                    line.push(Span::styled(COLUMN_GAP, separator));
                }
                let content = cell.get(y).cloned().unwrap_or_default();
                let last = c + 1 == count;
                line.extend(aligned(
                    content,
                    widths[c],
                    aligns.get(c).copied().unwrap_or(Alignment::None),
                    last,
                ));
            }
            out.push(line);
        }
        if r + 1 == head {
            let rule = widths
                .iter()
                .map(|w| "─".repeat(*w))
                .collect::<Vec<_>>()
                .join("─┼─");
            out.push(vec![Span::styled(rule, separator)]);
        }
    }
    Some(out)
}

/// How wide each column is, given how wide each wants to be and `budget`
/// columns for all of them: as wide as they want when they fit; otherwise
/// the narrow ones keep their width and the wide ones share what is left.
/// `None` when the budget can't give each column [`NARROWEST_COLUMN`].
fn column_widths(natural: &[usize], budget: usize) -> Option<Vec<usize>> {
    if natural.iter().sum::<usize>() <= budget {
        return Some(natural.to_vec());
    }
    if budget < NARROWEST_COLUMN * natural.len() {
        return None;
    }
    let mut order: Vec<usize> = (0..natural.len()).collect();
    order.sort_by_key(|&c| natural[c]);
    let mut widths = vec![0; natural.len()];
    let mut left = budget;
    for (i, &c) in order.iter().enumerate() {
        let share = left / (natural.len() - i);
        widths[c] = natural[c].min(share);
        left -= widths[c];
    }
    Some(widths)
}

/// `content` padded to `width` the way `align` says. The last column isn't
/// padded on the right, so lines carry no trailing space.
fn aligned(content: Spans, width: usize, align: Alignment, last: bool) -> Spans {
    let free = width.saturating_sub(self::width(&content));
    let (left, right) = match align {
        Alignment::Right => (free, 0),
        Alignment::Center => (free / 2, free - free / 2),
        Alignment::Left | Alignment::None => (0, free),
    };
    let mut out = Vec::new();
    if left > 0 {
        out.push(Span::raw(" ".repeat(left)));
    }
    out.extend(content);
    if right > 0 && !last {
        out.push(Span::raw(" ".repeat(right)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn theme() -> Theme {
        Theme::default()
    }

    /// `text` as markdown in `width` columns, as plain strings.
    fn shown(text: &str, head: usize, width: usize) -> Vec<String> {
        lines(text, head, width, &theme(), Style::new())
            .expect("markdown")
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    /// The style of the first span of `lines` whose text is `text`.
    fn style_of(lines: &[Line], text: &str) -> Style {
        lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .find(|s| s.content == text)
            .unwrap_or_else(|| panic!("no span {text:?} in {lines:?}"))
            .style
    }

    #[test]
    fn plain_text_is_left_to_the_caller() {
        let theme = theme();
        for text in [
            "Domain crate is in; presenters next.",
            "two\nlines",
            "a paragraph\n\nand another",
            "Vec<String> is fine",
            "",
        ] {
            assert_eq!(lines(text, 0, 40, &theme, Style::new()), None, "{text:?}");
        }
    }

    #[test]
    fn bold_italic_and_code_are_styled_without_their_marks() {
        let theme = theme();
        let out = lines(
            "a **bold** and *slanted* `code`",
            0,
            80,
            &theme,
            Style::new(),
        )
        .unwrap();
        assert_eq!(out[0].to_string(), "a bold and slanted code");
        assert!(style_of(&out, "bold").add_modifier.contains(Modifier::BOLD));
        assert!(
            style_of(&out, "slanted")
                .add_modifier
                .contains(Modifier::ITALIC)
        );
        assert_eq!(style_of(&out, "code").fg, Some(theme.code));
    }

    #[test]
    fn lists_have_bullets_and_numbers_and_indent_what_wraps() {
        assert_eq!(
            shown("- one\n- two words that wrap\n  - nested", 0, 14),
            ["• one", "• two words", "  that wrap", "  ◦ nested"]
        );
        assert_eq!(shown("3. three\n4. four", 0, 20), ["3. three", "4. four"]);
        assert_eq!(
            shown("- [x] done\n- [ ] not", 0, 20),
            ["• [x] done", "• [ ] not"]
        );
    }

    #[test]
    fn blocks_are_set_apart_by_an_empty_line() {
        assert_eq!(
            shown("# Plan\nfirst\n\n- a\n- b\n\nlast", 0, 20),
            ["Plan", "", "first", "", "• a", "• b", "", "last"]
        );
    }

    #[test]
    fn line_breaks_in_a_paragraph_are_kept() {
        assert_eq!(shown("**one**\ntwo", 0, 20), ["one", "two"]);
    }

    #[test]
    fn code_blocks_keep_their_lines_behind_a_bar_and_cut_long_ones() {
        assert_eq!(
            shown("```rust\nfn main() {\n\tgo();\n}\n```", 0, 10),
            ["▎ fn main(", "▎ ) {", "▎     go()", "▎ ;", "▎ }"]
        );
    }

    #[test]
    fn a_code_block_first_starts_under_the_author() {
        assert_eq!(shown("```\nx\n```", 7, 20), ["", "▎ x"]);
    }

    #[test]
    fn quotes_have_a_bar() {
        assert_eq!(
            shown("> said\n>\n> twice", 0, 20),
            ["│ said", "│", "│ twice"]
        );
        assert_eq!(shown("before\n\n> after", 0, 20), ["before", "", "│ after"]);
    }

    #[test]
    fn links_show_where_they_go_when_their_text_doesnt() {
        assert_eq!(
            shown("see [the docs](https://x.dev) or <https://y.dev>", 0, 80),
            ["see the docs (https://x.dev) or https://y.dev"]
        );
    }

    #[test]
    fn tables_line_up_in_columns() {
        let text = "| name | state |\n|---|--:|\n| arrakis | up |\n| caladan | down |";
        assert_eq!(
            shown(text, 0, 40),
            [
                "name    │ state",
                "────────┼──────",
                "arrakis │    up",
                "caladan │  down",
            ]
        );
    }

    #[test]
    fn a_table_too_wide_wraps_its_widest_cells() {
        let text = "| a | b |\n|---|---|\n| x | a long cell that wraps |";
        let out = shown(text, 0, 16);
        assert_eq!(
            out,
            [
                "a │ b",
                "──┼─────────────",
                "x │ a long cell",
                "  │ that wraps",
            ]
        );
        assert!(out.iter().all(|l| l.width() <= 16), "{out:?}");
    }

    #[test]
    fn a_table_with_no_room_for_columns_shows_its_rows_as_written() {
        let text = "| a | b | c |\n|---|---|---|\n| 1 | 2 | 3 |";
        assert_eq!(shown(text, 0, 8), ["a | b |", "c", "1 | 2 |", "3"]);
    }

    #[test]
    fn wrapping_keeps_styles_and_fits_any_width() {
        let text = "Some **bold words** and `inline code` in a sentence long enough to wrap.";
        let theme = theme();
        for width in 1..60 {
            let out = lines(text, 3, width, &theme, Style::new()).unwrap();
            for (i, line) in out.iter().enumerate() {
                let room = if i == 0 {
                    width.saturating_sub(3)
                } else {
                    width
                };
                assert!(line.width() <= room.max(1), "{width}: {out:?}");
            }
            let joined: String = out
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(" ");
            assert_eq!(
                joined.split_whitespace().collect::<String>(),
                text.replace(['*', '`'], "")
                    .split_whitespace()
                    .collect::<String>(),
                "{width}"
            );
        }
        let out = lines(text, 0, 40, &theme, Style::new()).unwrap();
        assert!(
            style_of(&out, "bold words")
                .add_modifier
                .contains(Modifier::BOLD)
        );
    }

    #[test]
    fn nothing_overflows_at_any_width() {
        let text = "# Heading with words\n\n\
                    > a quote with **bold** and `code` in it\n\n\
                    1. first item, long enough to wrap\n   - nested `x`\n\n\
                    | column one | two |\n|:-:|---|\n| a wide cell here | b |\n\n\
                    ```\nlet a_long_identifier = 1;\n```\n\n---\n\nend";
        let theme = theme();
        for width in 0..80 {
            let out = lines(text, 5, width, &theme, Style::new()).unwrap();
            // Below that, a quote's bar and a list's marker alone fill it.
            if width >= 8 {
                for (i, line) in out.iter().enumerate() {
                    let room = if i == 0 { width - 5 } else { width };
                    assert!(line.width() <= room, "{width}: {line}");
                }
            }
        }
    }

    #[test]
    fn the_first_line_leaves_room_for_the_author() {
        assert_eq!(shown("**aaa** bbb ccc", 6, 10), ["aaa", "bbb ccc"]);
    }
}
