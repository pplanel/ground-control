//! Projects: the subjects of rooms.

use std::path::PathBuf;

use jiff::Timestamp;

use crate::id::ProjectId;

/// A project. Each one has a room keyed by its id. What integrations know
/// about it (CI, pull requests, issues) are their signals, not fields
/// here; its working copy is the project's own.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Project {
    /// Its identifier.
    pub id: ProjectId,
    /// The branch checked out in its main working copy, if known.
    pub branch: Option<String>,
    /// Where its main working copy is, if known.
    pub path: Option<PathBuf>,
    /// Its repository as `owner/name`, such as `pplanel/ground-control`,
    /// if known.
    pub repository: Option<String>,
    /// How its working copy stands, if known.
    pub git: Option<WorkingCopy>,
    /// What it is, in a few lines of markdown, such as the first
    /// paragraph of its README; `None` when it doesn't say.
    pub description: Option<String>,
    /// The last commits on its branch, newest first.
    pub commits: Vec<Commit>,
}

impl Project {
    /// A project known only by `id`.
    ///
    /// ```
    /// use gc_domain::id::ProjectId;
    /// use gc_domain::project::Project;
    ///
    /// let project = Project::new(ProjectId::new("ground-control"));
    /// assert_eq!((project.branch, project.path, project.git), (None, None, None));
    /// assert!(project.commits.is_empty());
    /// ```
    pub fn new(id: ProjectId) -> Self {
        Self {
            id,
            branch: None,
            path: None,
            repository: None,
            git: None,
            description: None,
            commits: Vec::new(),
        }
    }
}

/// How a working copy stands: against its upstream, what is changed in
/// it, and the other working copies agents use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct WorkingCopy {
    /// Commits ahead of and behind its upstream; `None` without one.
    pub upstream: Option<Divergence>,
    /// Files changed, staged or not, and untracked ones.
    pub dirty: u32,
    /// Linked worktrees besides the main one, such as agents'.
    pub worktrees: u32,
}

/// How far a branch and its upstream have gone apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Divergence {
    /// Commits here and not upstream.
    pub ahead: u32,
    /// Commits upstream and not here.
    pub behind: u32,
}

/// A commit, as a project's overview lists it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Commit {
    /// Its hash, abbreviated, such as `82aaab5`.
    pub id: String,
    /// The first line of its message.
    pub subject: String,
    /// When it was committed.
    pub at: Timestamp,
}
