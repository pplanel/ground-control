//! Cards: what a project's overview shows, as data.
//!
//! The overview is a grid of cards, each a small query over what the
//! world knows about the project: what waits for you, who is working,
//! how its code stands, what was said last, a connector's page. A card
//! is a [`CardSpec`]: a title, where its data comes from ([`Source`]),
//! how it is drawn ([`View`]) and how much of it shows.
//!
//! Connectors never write to the overview. They publish facts about a
//! subject (signals, pages) as they always do, and a card reads them;
//! so the same issues show on the connector's tab and on a card, and a
//! card whose connector isn't plugged has nothing to read.
//!
//! Who decides which cards show, in order:
//!
//! 1. Ground Control's defaults ([`defaults`]);
//! 2. connectors suggest cards over what they publish, shown while they
//!    are plugged ([`Plug::cards`]), as they suggest keys;
//! 3. settings, to come, will replace or reorder the whole list, globally
//!    or per project. So the overview takes the list resolved, and a card
//!    is plain data a settings file can name.
//!
//! [`Plug::cards`]: crate::plug::Plug::cards

use crate::id::{PageId, SignalId};

/// A card as declared: what it reads and how it shows it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CardSpec {
    /// Its title, such as `Needs you`.
    pub title: String,
    /// Where its data comes from.
    pub source: Source,
    /// How it is drawn.
    pub view: View,
    /// How many items it shows at most, such as a table's first five
    /// rows; all that fit when `None`.
    pub limit: Option<usize>,
    /// Whether it spans the grid's width rather than one column.
    pub wide: bool,
}

impl CardSpec {
    /// A card titled `title`, reading `source`, drawn as `view`, one
    /// column wide and showing all that fits.
    ///
    /// ```
    /// use gc_domain::card::{CardSpec, Source, View};
    /// use gc_domain::id::PageId;
    ///
    /// let card = CardSpec::new("Issues", Source::Page(PageId::new("linear.issues")), View::Table)
    ///     .limit(5);
    /// assert_eq!((card.limit, card.wide), (Some(5), false));
    /// ```
    pub fn new(title: impl Into<String>, source: Source, view: View) -> Self {
        Self {
            title: title.into(),
            source,
            view,
            limit: None,
            wide: false,
        }
    }

    /// The same, showing `limit` items at most.
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }

    /// The same, spanning the grid's width.
    pub fn wide(mut self) -> Self {
        self.wide = true;
        self
    }
}

/// Where a card's data comes from.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    /// What Ground Control itself knows about the project.
    Core(Core),
    /// A connector's signal about the project, such as `github.ci`.
    Signal(SignalId),
    /// A connector's page about the project, such as `github.issues`: its
    /// first table's rows, or the block of its main region the view
    /// draws (a list, labelled values, a text).
    Page(PageId),
}

/// What Ground Control knows about a project by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Core {
    /// What waits for you: permission requests, questions, signals gone
    /// bad.
    Needs,
    /// The agents at work in its room, and what each is doing.
    Working,
    /// Its working copy: branch, commits ahead and behind, files changed,
    /// worktrees, its status signals and its last commits.
    Code,
    /// The last messages in its room.
    Recent,
    /// What its agents have cost on this machine, at API prices: in
    /// all, the last days, by model and by feature.
    Cost,
}

/// How a card is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum View {
    /// Labelled values.
    Stat,
    /// Items one per line, each with its mark.
    List,
    /// Rows under headings.
    Table,
    /// A text in markdown.
    Text,
}

/// Ground Control's own cards, in order: what needs you (across the
/// grid, and only while something does), who is working, the code, what
/// was said last, and what it cost.
///
/// ```
/// use gc_domain::card::{Core, Source, defaults};
///
/// let cards = defaults();
/// assert_eq!(cards[0].source, Source::Core(Core::Needs));
/// assert!(cards[0].wide);
/// ```
pub fn defaults() -> Vec<CardSpec> {
    vec![
        CardSpec::new("Needs you", Source::Core(Core::Needs), View::List).wide(),
        CardSpec::new("Working now", Source::Core(Core::Working), View::List),
        CardSpec::new("Code", Source::Core(Core::Code), View::Stat).limit(3),
        CardSpec::new("Recent", Source::Core(Core::Recent), View::List).limit(5),
        CardSpec::new("Cost", Source::Core(Core::Cost), View::Stat).limit(3),
    ]
}
