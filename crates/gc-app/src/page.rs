//! Pages: what a tab's body is, and the one place it is laid out.
//!
//! Every tab of a room gives a [`Page`]: blocks in its main region, and
//! optionally a sidebar on either side. Presenters build pages from the
//! world; this module lays them out and draws them, the same way for
//! every tab, so "content with a bar beside it" is said once. The room's
//! shell (its header, its tab bar, the command bar) stays fixed around
//! the page.
//!
//! How regions give way as the screen narrows ([`place`]):
//!
//! - a sidebar shows beside the main region from its [`Side::from`]
//!   width on; below it, a right sidebar goes;
//! - below a left sidebar's width there is room for one region only, so
//!   the focused one fills the screen, as on a phone, and moving focus
//!   left or right swaps them: the left sidebar never becomes
//!   unreachable;
//! - a right sidebar that takes focus, such as a connector's buttons,
//!   fills the screen the same way while it has focus and doesn't fit
//!   beside the main region;
//! - regions sit two columns apart.
//!
//! Within a region, blocks stack from the top, a blank line between
//! them. A block is as tall as what it holds (a text, as it wraps at the
//! region's width), or fills what is left; a block that doesn't fit is
//! left out, and the first one is cut instead.
//!
//! Pages here are view models, drawn with `gc_ui`'s widgets. What a
//! connector's page holds arrives as data ([`gc_domain::page`]), and the
//! presenters turn it into these.
//!
//! The lobby isn't a tab, but its columns give way by the same rules, so
//! it is placed here too.

use gc_domain::page::Row;
use gc_ui::Theme;
use gc_ui::buttons::{Button, Buttons};
use gc_ui::cards::{Card, CardGrid};
use gc_ui::feed::{Feed, FeedRow};
use gc_ui::fields::{self, Fields};
use gc_ui::intro::Intro;
use gc_ui::items::{ItemList, ItemRow};
use gc_ui::members::{MemberList, MemberRow};
use gc_ui::pairs::{Pair, Pairs};
use gc_ui::picture::Picture;
use gc_ui::prose::{self, Prose};
use gc_ui::section::Section;
use gc_ui::state::{StatePanel, StateRow};
use gc_ui::table::DataTable;
use gc_ui::tabs::TabBar;
use gc_ui::verbatim::{self, Verbatim};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::Line;

/// Below this width a left sidebar and the main region don't fit side by
/// side, and one region shows at a time.
pub(crate) const SINGLE_BELOW: u16 = 60;

/// A room's left sidebar, such as its members.
pub(crate) const LEFT: Side = Side {
    width: 24,
    from: SINGLE_BELOW,
};

/// A room's right sidebar, such as its state or a connector's actions.
pub(crate) const RIGHT: Side = Side {
    width: 28,
    from: 100,
};

/// The inspector, on the right: what is selected, in detail. It shows
/// only on screens wide enough for it beside a left sidebar
/// ([`crate::inspector::WIDE`]), and opens over the page below that.
pub(crate) const INSPECTOR: Side = Side {
    width: 36,
    from: RIGHT.from,
};

/// The columns between two regions.
const SPACING: u16 = 2;

/// A region of a page that takes focus. A right sidebar takes it only
/// when it has something to focus, such as buttons; otherwise it only
/// shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Region {
    /// The sidebar on the left.
    Left,
    /// The page's content.
    #[default]
    Main,
    /// The sidebar on the right.
    Right,
}

/// How wide a sidebar is, and from what screen width it fits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Side {
    /// Its width, in columns.
    pub(crate) width: u16,
    /// Below this width it doesn't fit beside the main region.
    pub(crate) from: u16,
}

/// Where a page's regions go; those not on screen are `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Placed {
    /// The left sidebar.
    pub(crate) left: Option<Rect>,
    /// The main region.
    pub(crate) main: Option<Rect>,
    /// The right sidebar.
    pub(crate) right: Option<Rect>,
}

/// Lays out a main region with a `left` and a `right` sidebar, if any, in
/// `area`, by the rules in the module docs; `focus` picks the region that
/// shows when only one fits.
pub(crate) fn place(area: Rect, left: Option<Side>, right: Option<Side>, focus: Region) -> Placed {
    let fits = |side: Option<Side>| side.is_some_and(|s| area.width >= s.from);
    if focus == Region::Right && right.is_some() && !fits(right) {
        return Placed {
            right: Some(area),
            ..Placed::default()
        };
    }
    if left.is_some() && !fits(left) {
        // One region at a time, the whole width.
        return if focus == Region::Left {
            Placed {
                left: Some(area),
                ..Placed::default()
            }
        } else {
            Placed {
                main: Some(area),
                ..Placed::default()
            }
        };
    }
    let right = right.filter(|_| fits(right));
    let columns = [
        left.map(|s| Constraint::Length(s.width)),
        Some(Constraint::Fill(1)),
        right.map(|s| Constraint::Length(s.width)),
    ];
    let rects = Layout::horizontal(columns.into_iter().flatten())
        .spacing(SPACING)
        .split(area);
    let mut rects = rects.iter().copied();
    Placed {
        left: left.and_then(|_| rects.next()),
        main: rects.next(),
        right: right.and_then(|_| rects.next()),
    }
}

/// A tab's body: blocks in regions.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Page {
    /// The main region's blocks, top to bottom.
    pub(crate) main: Vec<Block>,
    /// The sidebar on the left, if the page has one.
    pub(crate) left: Option<Sidebar>,
    /// The sidebar on the right, if the page has one.
    pub(crate) right: Option<Sidebar>,
}

/// A sidebar: its blocks, and how wide it is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Sidebar {
    /// Its width, and from when it fits.
    pub(crate) side: Side,
    /// Its blocks, top to bottom.
    pub(crate) blocks: Vec<Block>,
}

/// Something a page shows, under a title or not.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Block {
    /// The section heading above it, if any.
    pub(crate) title: Option<String>,
    /// What it shows.
    pub(crate) body: Body,
    /// How tall it is.
    pub(crate) height: Height,
}

/// How tall a block is, under its title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Height {
    /// This many rows.
    Rows(u16),
    /// As many rows as it takes at its region's width, such as a text's.
    Fit,
    /// The same, up to this many rows, cut beyond: a long command, say,
    /// leaves room for its output.
    FitUpTo(u16),
    /// What is left of its region.
    Fill,
}

/// What a block shows: the view models of the widgets pages are made of.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Body {
    /// One line of text.
    Note {
        /// What it says.
        text: String,
        /// How it looks.
        style: Style,
    },
    /// Labelled values, as a room's state.
    State(Vec<StateRow>),
    /// Labelled values that wrap rather than cut, for one thing in
    /// detail.
    Fields(Vec<StateRow>),
    /// A text as it is, such as a command or its output: wrapped, its
    /// line breaks kept, nothing read as markup.
    Verbatim {
        /// The text.
        text: String,
        /// How it looks.
        style: Style,
        /// When it is taller than its block: `None` shows its top;
        /// `Some(n)` its end, `n` lines up from there.
        tail: Option<usize>,
    },
    /// Pairs of a strong key and a quiet value, such as actions.
    Pairs(Vec<Pair>),
    /// Actions as buttons, one per line, a blank line between them.
    Buttons(Vec<Button>),
    /// A text in markdown, wrapped to its region.
    Text(String),
    /// Items one per line, each marked by its level.
    List(Vec<ItemRow>),
    /// Members, two lines each.
    Members {
        /// The members.
        rows: Vec<MemberRow>,
        /// Which one is selected.
        selected: Option<usize>,
        /// Whether the list has focus.
        focused: bool,
    },
    /// A project in a few lines: its logo or its name, and what it says
    /// it is, in markdown.
    Intro {
        /// The project's name.
        name: String,
        /// What it says it is; empty when it doesn't say.
        text: String,
        /// Its logo, if it has one.
        logo: Option<Picture>,
        /// The gradient its name is drawn on, from and to.
        colors: (Color, Color),
    },
    /// Cards in a grid, such as a project's overview.
    Cards(Vec<Card>),
    /// A feed of messages.
    Feed {
        /// The messages, oldest first.
        rows: Vec<FeedRow>,
        /// Which one is selected.
        selected: Option<usize>,
        /// Whether the feed has focus.
        focused: bool,
    },
    /// Tabs to choose from, such as a connector's pages.
    Tabs {
        /// Their labels.
        labels: Vec<String>,
        /// Which one is up.
        current: usize,
    },
    /// A table of values under headings.
    Table {
        /// Its headings.
        columns: Vec<String>,
        /// Its rows.
        rows: Vec<Row>,
        /// Which row is selected.
        selected: Option<usize>,
        /// Whether the table has focus.
        focused: bool,
    },
}

impl Block {
    /// A block showing `body`, untitled, as tall as what it holds: a line
    /// for a note or tabs, a row per value, pair or item, two per member
    /// or button (bar the last one's blank line), a text, an intro,
    /// fields or a verbatim text as it wraps; a feed, cards or a table
    /// fill their region.
    pub(crate) fn new(body: Body) -> Self {
        let rows = |n: usize| Height::Rows(u16::try_from(n).unwrap_or(u16::MAX));
        let height = match &body {
            Body::Note { .. } | Body::Tabs { .. } => rows(1),
            Body::State(state) => rows(state.len()),
            Body::Pairs(pairs) => rows(pairs.len()),
            Body::Buttons(buttons) => Height::Rows(Buttons::height(buttons.len())),
            Body::List(items) => rows(items.len()),
            Body::Text(_) | Body::Intro { .. } | Body::Fields(_) | Body::Verbatim { .. } => {
                Height::Fit
            }
            Body::Members { rows: members, .. } => rows(members.len() * 2),
            Body::Cards(_) | Body::Feed { .. } | Body::Table { .. } => Height::Fill,
        };
        Self {
            title: None,
            body,
            height,
        }
    }

    /// The same, under the heading `title`.
    pub(crate) fn titled(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// The same, as tall as it wraps up to `most` rows.
    pub(crate) fn up_to(mut self, most: u16) -> Self {
        self.height = Height::FitUpTo(most);
        self
    }

    /// The same, filling what is left of its region.
    pub(crate) fn fill(mut self) -> Self {
        self.height = Height::Fill;
        self
    }
}

/// Draws `page` into `area`, `focus` picking the region that shows when
/// only one fits.
pub(crate) fn render(page: &Page, focus: Region, theme: &Theme, frame: &mut Frame, area: Rect) {
    let side = |sidebar: &Option<Sidebar>| sidebar.as_ref().map(|s| s.side);
    let placed = place(area, side(&page.left), side(&page.right), focus);
    let regions = [
        (placed.left, page.left.as_ref().map(|s| s.blocks.as_slice())),
        (placed.main, Some(page.main.as_slice())),
        (
            placed.right,
            page.right.as_ref().map(|s| s.blocks.as_slice()),
        ),
    ];
    for (area, blocks) in regions {
        if let (Some(area), Some(blocks)) = (area, blocks) {
            stack(blocks, theme, frame, area);
        }
    }
}

/// Draws `blocks` top to bottom in `area`, a blank line between them;
/// those that don't fit are left out, and the first is cut instead.
pub(crate) fn stack(blocks: &[Block], theme: &Theme, frame: &mut Frame, area: Rect) {
    let mut rest = area;
    for (i, block) in blocks.iter().enumerate() {
        let first = i == 0;
        let gap = u16::from(!first);
        let title = u16::from(block.title.is_some());
        let left = rest.height.saturating_sub(gap + title);
        let height = match block.height {
            Height::Fit => Height::Rows(fit(&block.body, rest.width, theme)),
            Height::FitUpTo(most) => Height::Rows(fit(&block.body, rest.width, theme).min(most)),
            height => height,
        };
        let rows = match height {
            Height::Rows(n) if first => n.min(left),
            Height::Rows(n) if n <= left && rest.height >= gap + title => n,
            Height::Fill if left > 0 || (first && rest.height >= title) => left,
            Height::Rows(_) | Height::Fit | Height::FitUpTo(_) | Height::Fill => continue,
        };
        let [_, heading, body, below] = Layout::vertical([
            Constraint::Length(gap),
            Constraint::Length(title),
            Constraint::Length(rows),
            Constraint::Fill(1),
        ])
        .areas(rest);
        if let Some(title) = &block.title {
            frame.render_widget(Section::new(title, theme), heading);
        }
        draw(&block.body, theme, frame, body);
        rest = below;
    }
}

/// The rows `body` takes `width` columns wide, as it wraps: a text, an
/// intro, fields or a verbatim text; one for anything else.
fn fit(body: &Body, width: u16, theme: &Theme) -> u16 {
    let rows = |n: usize| u16::try_from(n).unwrap_or(u16::MAX);
    match body {
        Body::Text(text) => rows(prose::lines(text, width, theme).len()),
        Body::Intro { .. } => intro(body, theme).map_or(1, |i| i.height(width)),
        Body::Fields(values) => fields::height(values, width),
        Body::Verbatim { text, .. } => rows(verbatim::lines(text, width).len()),
        _ => 1,
    }
}

/// The widget an intro `body` is drawn with.
fn intro<'a>(body: &'a Body, theme: &'a Theme) -> Option<Intro<'a>> {
    let Body::Intro {
        name,
        text,
        logo,
        colors,
    } = body
    else {
        return None;
    };
    Some(
        Intro::new(name, text, theme)
            .logo(logo.as_ref())
            .colors(*colors),
    )
}

/// Draws `body` into `area`.
fn draw(body: &Body, theme: &Theme, frame: &mut Frame, area: Rect) {
    match body {
        Body::Note { text, style } => {
            frame.render_widget(Line::styled(text.as_str(), *style), area);
        }
        Body::State(rows) => frame.render_widget(StatePanel::new(rows, theme), area),
        Body::Fields(rows) => frame.render_widget(Fields::new(rows, theme), area),
        Body::Verbatim { text, style, tail } => {
            let shown = Verbatim::new(text, *style, theme);
            let shown = match tail {
                Some(scroll) => shown.tail(*scroll),
                None => shown,
            };
            frame.render_widget(shown, area);
        }
        Body::Pairs(pairs) => frame.render_widget(Pairs::new(pairs, theme), area),
        Body::Buttons(buttons) => frame.render_widget(Buttons::new(buttons, theme), area),
        Body::Text(text) => frame.render_widget(Prose::new(text, theme), area),
        Body::List(items) => frame.render_widget(ItemList::new(items, theme), area),
        Body::Members {
            rows,
            selected,
            focused,
        } => frame.render_widget(
            MemberList::new(rows, theme)
                .selected(*selected)
                .focused(*focused),
            area,
        ),
        Body::Intro { .. } => {
            if let Some(intro) = intro(body, theme) {
                frame.render_widget(intro, area);
            }
        }
        Body::Cards(cards) => frame.render_widget(CardGrid::new(cards, theme), area),
        Body::Feed {
            rows,
            selected,
            focused,
        } => frame.render_widget(
            Feed::new(rows, theme).selected(*selected).focused(*focused),
            area,
        ),
        Body::Tabs { labels, current } => {
            frame.render_widget(TabBar::new(labels, *current, theme), area);
        }
        Body::Table {
            columns,
            rows,
            selected,
            focused,
        } => frame.render_widget(
            DataTable::new(columns, rows, theme)
                .selected(*selected)
                .focused(*focused),
            area,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lobby's sidebars: the navigator, and the wordmark with the
    /// hosts.
    const NAVIGATOR: Side = Side {
        width: 26,
        from: SINGLE_BELOW,
    };
    const WORDMARK: Side = Side {
        width: 31,
        from: 100,
    };

    fn at(width: u16, focus: Region) -> Placed {
        place(
            Rect::new(0, 0, width, 30),
            Some(NAVIGATOR),
            Some(WORDMARK),
            focus,
        )
    }

    fn widths(placed: Placed) -> [Option<u16>; 3] {
        [placed.left, placed.main, placed.right].map(|r| r.map(|r| r.width))
    }

    #[test]
    fn sidebars_take_their_width_and_the_main_region_the_rest() {
        assert_eq!(
            widths(at(160, Region::Main)),
            [Some(26), Some(160 - 26 - 31 - 4), Some(31)]
        );
    }

    #[test]
    fn a_right_sidebar_goes_below_its_width() {
        assert_eq!(widths(at(100, Region::Main))[2], Some(31));
        assert_eq!(
            widths(at(99, Region::Main)),
            [Some(26), Some(71), None],
            "the main region takes its place"
        );
        assert_eq!(
            widths(at(77, Region::Main)),
            [Some(26), Some(49), None],
            "a 77-column pane keeps the left sidebar"
        );
    }

    #[test]
    fn below_a_left_sidebars_width_the_focused_region_fills_the_screen() {
        assert_eq!(widths(at(50, Region::Left)), [Some(50), None, None]);
        assert_eq!(widths(at(50, Region::Main)), [None, Some(50), None]);
    }

    #[test]
    fn a_right_sidebar_with_focus_fills_a_narrow_screen() {
        let narrow = Rect::new(0, 0, 80, 10);
        let placed = place(narrow, None, Some(RIGHT), Region::Right);
        assert_eq!(widths(placed), [None, None, Some(80)]);
        let wide = place(Rect::new(0, 0, 120, 10), None, Some(RIGHT), Region::Right);
        assert_eq!(
            widths(wide),
            [None, Some(90), Some(28)],
            "beside the main region where it fits"
        );
        let placed = place(narrow, None, Some(RIGHT), Region::Main);
        assert_eq!(widths(placed), [None, Some(80), None], "gone without focus");
    }

    #[test]
    fn without_a_left_sidebar_the_main_region_always_shows() {
        let area = Rect::new(0, 0, 40, 10);
        let placed = place(area, None, Some(RIGHT), Region::Left);
        assert_eq!(widths(placed), [None, Some(40), None]);
        let wide = place(Rect::new(0, 0, 120, 10), None, Some(RIGHT), Region::Main);
        assert_eq!(widths(wide), [None, Some(90), Some(28)]);
    }

    /// The rows `blocks` stack into in a region `height` rows tall, as
    /// text.
    fn stacked(blocks: &[Block], height: u16) -> Vec<String> {
        let theme = Theme::default();
        let backend = ratatui::backend::TestBackend::new(12, height);
        let mut terminal = ratatui::Terminal::new(backend).expect("a test terminal");
        terminal
            .draw(|frame| stack(blocks, &theme, frame, frame.area()))
            .expect("drawn");
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|y| {
                (0..12)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }

    fn note(text: &str) -> Block {
        Block::new(Body::Note {
            text: text.into(),
            style: Style::new(),
        })
    }

    #[test]
    fn blocks_stack_a_blank_line_apart_and_those_that_dont_fit_are_left_out() {
        let blocks = [
            note("one").titled("A"),
            Block::new(Body::Pairs(vec![
                Pair {
                    key: "k".into(),
                    value: "v".into(),
                };
                3
            ]))
            .titled("Long"),
            note("two"),
        ];
        assert_eq!(
            stacked(&blocks, 5),
            ["A ──────────", "one", "", "two", ""],
            "the pairs need five rows and are left out; the note after them fits"
        );
    }

    #[test]
    fn a_text_is_as_tall_as_it_wraps() {
        let blocks = [
            Block::new(Body::Text("one two three".into())).titled("About"),
            note("after"),
        ];
        assert_eq!(
            stacked(&blocks, 6),
            ["About ──────", "one two", "three", "", "after", ""]
        );
    }
}
