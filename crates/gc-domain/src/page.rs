//! Pages: what connectors show in rooms, as data.
//!
//! A project's room has a tab for each plugged connector with pages about
//! projects, showing one of its pages at a time: GitHub its issues and
//! workflows, Linear its issues, and so on. A connector declares its
//! pages ([`PageSpec`]): their names, what they are about, and the
//! regions they have besides the main one, such as a sidebar with the
//! connector's actions. What a page shows about a subject comes by event
//! ([`DomainEvent::Page`]), whole each time, as blocks per region
//! ([`PageContent`]); the world keeps the latest per subject and page.
//!
//! Blocks are a closed set Ground Control knows how to draw ([`Block`]):
//! a table, a text in markdown, a list, labelled values, actions. Their
//! values are signal [`Value`]s, so a status reads the same in a table as
//! on a card. How wide a sidebar is, and when it gives way on a narrow
//! screen, is the app's to decide.
//!
//! # Why data, and not something that draws
//!
//! A connector says what a page holds; it never draws it. Connectors live
//! in `gc-backend`, which must not know the terminal's widgets; a page may
//! also be shown elsewhere, such as in a Matrix room; and a connector on
//! another machine or in another process can only send data. So a
//! connector that needs something no block shows asks Ground Control for
//! a new block, rather than drawing its own; cards, forms and terminals
//! are to come that way.
//!
//! [`DomainEvent::Page`]: crate::event::DomainEvent::Page

use crate::id::{ActionId, PageId};
use crate::signal::{SubjectKind, Value};

/// One row of a table, a value per column.
pub type Row = Vec<Value>;

/// A page as a connector declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageSpec {
    /// Its name, such as `github.workflows`.
    pub id: PageId,
    /// How tabs label it, such as `Workflows`.
    pub label: String,
    /// What kind of thing it is about; rooms show the pages about their
    /// subject.
    pub about: SubjectKind,
    /// Keys the connector suggests for going to it (`g a w`), from the
    /// lobby or a room. Keys belong to the user, so a suggestion that
    /// clashes is left out.
    pub keys: Option<String>,
    /// A sidebar on the left, if the page has one.
    pub left: Option<Sidebar>,
    /// A sidebar on the right, if the page has one.
    pub right: Option<Sidebar>,
}

/// A page's sidebar, as declared.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sidebar {
    /// What it always shows, whatever the subject, such as the
    /// connector's actions; what is reported for it follows.
    pub blocks: Vec<Block>,
}

/// What a page shows about one subject: blocks per region, top to
/// bottom. Blocks for a sidebar the page doesn't declare aren't shown.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct PageContent {
    /// The main region's blocks.
    pub main: Vec<Block>,
    /// The left sidebar's blocks, after those it always shows.
    pub left: Vec<Block>,
    /// The right sidebar's blocks, after those it always shows.
    pub right: Vec<Block>,
}

impl PageContent {
    /// A page of one table in its main region.
    ///
    /// ```
    /// use gc_domain::page::{Block, PageContent};
    /// use gc_domain::signal::Value;
    ///
    /// let page = PageContent::table(&["secret"], vec![vec![Value::Text("DEPLOY_KEY".into())]]);
    /// assert!(matches!(&page.main[..], [Block::Table { .. }]));
    /// ```
    pub fn table(columns: &[&str], rows: Vec<Row>) -> Self {
        Self {
            main: vec![Block::Table {
                columns: columns.iter().map(ToString::to_string).collect(),
                rows,
            }],
            ..Self::default()
        }
    }
}

/// Something a page shows: one of the kinds Ground Control knows how to
/// draw. A connector that needs another asks for it here.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Block {
    /// Rows under headings, each cell drawn by what its value means.
    Table {
        /// The columns' headings.
        columns: Vec<String>,
        /// The rows, in order.
        rows: Vec<Row>,
    },
    /// A text in markdown, such as a description.
    Text {
        /// A heading above it, if any.
        title: Option<String>,
        /// The text, in markdown.
        markdown: String,
    },
    /// Items one per line, each marked by its level.
    List {
        /// A heading above it, if any.
        title: Option<String>,
        /// The items, in order.
        items: Vec<Item>,
    },
    /// Labelled values, as a room's state shows them.
    Pairs {
        /// A heading above it, if any.
        title: Option<String>,
        /// The values, in order.
        pairs: Vec<Pair>,
    },
    /// Actions, by id, shown with their keys or command and what they do.
    /// Those not plugged are left out.
    Actions {
        /// A heading above it, if any.
        title: Option<String>,
        /// The actions, in order.
        actions: Vec<ActionId>,
    },
}

/// One item of a [`Block::List`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Item {
    /// How much it asks of you.
    pub level: Level,
    /// What it says.
    pub text: String,
}

/// How much a list item asks of you, which picks its mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Level {
    /// Worth knowing.
    #[default]
    Info,
    /// Waiting for you to decide.
    Decision,
    /// Wrong, worth acting on.
    Alert,
}

/// One labelled value of a [`Block::Pairs`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pair {
    /// What the value is, such as `cycle`.
    pub label: String,
    /// The value.
    pub value: Value,
}
