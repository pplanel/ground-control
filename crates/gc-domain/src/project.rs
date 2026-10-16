//! Projects: the subjects of rooms.

use crate::id::ProjectId;

/// A project. Each one has a room keyed by its id.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Project {
    /// Its identifier.
    pub id: ProjectId,
    /// The branch checked out in its main working copy, if known.
    pub branch: Option<String>,
    /// The state of its latest CI run on that branch.
    pub ci: CiState,
}

/// The latest CI run's outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum CiState {
    /// No run, or none known.
    #[default]
    Unknown,
    /// A run is in progress.
    Running,
    /// The latest run passed.
    Passing,
    /// The latest run failed.
    Failing,
}
