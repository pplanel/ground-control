//! How a plugged connector looks to the app.

use crate::action::{ActionSpec, Capabilities};
use crate::card::CardSpec;
use crate::id::ActionId;
use crate::page::PageSpec;
use crate::signal::SignalSpec;

/// A connector as the app sees it: its name, the actions it offers, the
/// signals and pages it keeps, the cards it suggests, and what it can do
/// beyond them. The app registers it when the connector is plugged.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Plug {
    /// Its name, such as `github`.
    pub name: String,
    /// How screens title it, such as `GitHub`; its name when empty.
    pub title: String,
    /// Its actions, with their full ids (`github.ci.rerun`).
    pub actions: Vec<ActionSpec>,
    /// Those of its actions that act on one of its agents, such as
    /// ending a session: an agent's details list them.
    pub agent_actions: Vec<ActionId>,
    /// Its signals, with their full ids (`github.ci`).
    pub signals: Vec<SignalSpec>,
    /// Its pages, with their full ids (`github.workflows`).
    pub pages: Vec<PageSpec>,
    /// Cards it suggests for projects' overviews, over what it publishes,
    /// such as its issues' first rows; shown while it is plugged.
    pub cards: Vec<CardSpec>,
    /// What it can do beyond its actions.
    pub capabilities: Capabilities,
}
