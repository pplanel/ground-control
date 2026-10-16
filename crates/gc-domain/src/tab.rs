//! Tabs: tables connectors keep about things, shown in rooms.
//!
//! A project's room opens on its chat; beside it, each plugged connector
//! adds the tabs it declares ([`TabSpec`]): GitHub its issues and
//! workflows, Linear its issues, and so on. A tab's content is a table
//! the connector reports ([`DomainEvent::Table`]), whole each time; the
//! world keeps the latest per subject and tab. Cells are signal
//! [`Value`]s, so a status reads the same in a table as on a card.
//!
//! [`DomainEvent::Table`]: crate::event::DomainEvent::Table

use crate::id::TabId;
use crate::signal::{SubjectKind, Value};

/// One row of a tab's table, a value per column.
pub type Row = Vec<Value>;

/// A tab as a connector declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabSpec {
    /// Its name, such as `github.workflows`.
    pub id: TabId,
    /// How the tab bar labels it, such as `Workflows`.
    pub label: String,
    /// What kind of thing it is about; rooms show the tabs about their
    /// subject.
    pub about: SubjectKind,
    /// Its columns' headings.
    pub columns: Vec<String>,
    /// Keys the connector suggests for going to it (`g a w`), from the
    /// lobby or a room. Keys belong to the user, so a suggestion that
    /// clashes is left out.
    pub keys: Option<String>,
}
