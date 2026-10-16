//! Projects: the subjects of rooms.

use crate::id::ProjectId;

/// A project. Each one has a room keyed by its id. What integrations know
/// about it (CI, pull requests, issues) are their signals, not fields
/// here.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Project {
    /// Its identifier.
    pub id: ProjectId,
    /// The branch checked out in its main working copy, if known.
    pub branch: Option<String>,
}
