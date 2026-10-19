//! Projects: the subjects of rooms.

use std::path::PathBuf;
use std::sync::Arc;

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
    /// Its logo, if it has one, such as `logo.svg` in its working copy.
    pub logo: Option<Logo>,
    /// The logo file chosen for it, such as in its settings: it wins
    /// over those found in its working copy. A relative path is from
    /// the working copy. `None` to look for one.
    pub logo_file: Option<PathBuf>,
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
            logo: None,
            logo_file: None,
        }
    }
}

/// A picture, decoded: its size in pixels and its pixels, RGBA, row by
/// row. Shared, so passing a project around doesn't copy it.
///
/// ```
/// use gc_domain::project::Logo;
///
/// let red = Logo::new(1, 1, vec![255, 0, 0, 255]).expect("one pixel");
/// assert_eq!((red.width(), red.height()), (1, 1));
/// assert!(Logo::new(2, 2, vec![0; 4]).is_none(), "too few pixels");
/// ```
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Logo(Arc<Pixels>);

/// A logo's size and pixels, behind one pointer so a project stays small.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Pixels {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl Logo {
    /// A `width` by `height` picture of the pixels `rgba`, four bytes
    /// each; `None` unless there are exactly that many.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Option<Self> {
        let expected = u64::from(width) * u64::from(height) * 4;
        (u64::try_from(rgba.len()).ok() == Some(expected) && expected > 0).then(|| {
            Self(Arc::new(Pixels {
                width,
                height,
                rgba,
            }))
        })
    }

    /// Its width in pixels.
    pub fn width(&self) -> u32 {
        self.0.width
    }

    /// Its height in pixels.
    pub fn height(&self) -> u32 {
        self.0.height
    }

    /// Its pixels, RGBA, row by row.
    pub fn rgba(&self) -> &[u8] {
        &self.0.rgba
    }
}

/// Its size, not its pixels.
impl std::fmt::Debug for Logo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Logo({}x{})", self.width(), self.height())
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
