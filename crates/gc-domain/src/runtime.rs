//! What agents are running: a session's runtime (model, mode, context,
//! tokens, its process), the subagents and background work it started
//! ([`Task`]s), the processes under it, and the worktrees of a project.
//!
//! Sources know these to different degrees. A session Ground Control
//! holds speaks stream-json and tells nearly everything as it happens; a
//! session in its own terminal tells only what its hooks say. So a
//! [`Runtime`] says how much is [`Known`], and anything a source can't
//! tell is `None`, never a guess: a screen shows "unknown" rather than a
//! zero.
//!
//! Each fact arrives whole (a task, a session's processes, a project's
//! worktrees) with when it was true, and the world keeps the latest, so
//! the same facts in any order, or told twice, end in the same state.

use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::Timestamp;

use crate::id::{MemberId, ToolCallId};
use crate::member::Tool;
use crate::project::Divergence;

/// How much a source can tell about a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Known {
    /// Nothing: no source has said anything about it.
    Unknown,
    /// What hooks tell, for a session in its own terminal: where it
    /// works, its process, its mode, the subagents it starts and stops.
    /// Not its model, context, tokens, background work or what its
    /// subagents do.
    Partial,
    /// What its own stream tells, for a session Ground Control holds:
    /// everything here, as far as Claude Code reports it.
    Full,
}

/// A session's runtime: what it runs as, how full its context is, what
/// it has spent, and its process.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Runtime {
    /// The agent the session is.
    pub member: MemberId,
    /// How much its source can tell.
    pub known: Known,
    /// Where it works.
    pub cwd: Option<PathBuf>,
    /// The model it runs, such as `claude-opus-5-5`.
    pub model: Option<String>,
    /// Its permission mode, such as `acceptEdits`.
    pub mode: Option<String>,
    /// Its effort level, such as `high`, when it was set.
    pub effort: Option<String>,
    /// How full its context is, as of its last turn.
    pub context: Option<ContextUse>,
    /// What it has spent so far, subagents included.
    pub tokens: Option<Tokens>,
    /// When it started.
    pub started: Option<Timestamp>,
    /// The agent's own process.
    pub pid: Option<u32>,
    /// The process holding it, for a session Ground Control holds.
    pub holder: Option<u32>,
}

impl Runtime {
    /// The runtime of `member`, as far as a source that knows `known`
    /// has told nothing yet.
    ///
    /// ```
    /// use gc_domain::id::MemberId;
    /// use gc_domain::runtime::{Known, Runtime};
    ///
    /// let runtime = Runtime::new(MemberId::new("claude:liet"), Known::Full);
    /// assert_eq!((runtime.model, runtime.context), (None, None));
    /// ```
    pub fn new(member: MemberId, known: Known) -> Self {
        Self {
            member,
            known,
            cwd: None,
            model: None,
            mode: None,
            effort: None,
            context: None,
            tokens: None,
            started: None,
            pid: None,
            holder: None,
        }
    }
}

/// How much of its context window a session uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct ContextUse {
    /// Tokens in context: the last turn's input, cached or not.
    pub used: u64,
    /// The model's window, when the session has said it.
    pub window: Option<u64>,
}

impl ContextUse {
    /// How full the window is, in percent, rounded down; `None` while
    /// the window isn't known.
    ///
    /// ```
    /// use gc_domain::runtime::ContextUse;
    ///
    /// assert_eq!(ContextUse { used: 50_000, window: Some(200_000) }.percent(), Some(25));
    /// assert_eq!(ContextUse { used: 50_000, window: None }.percent(), None);
    /// ```
    pub fn percent(&self) -> Option<u64> {
        let window = self.window.filter(|w| *w > 0)?;
        Some(self.used.saturating_mul(100) / window)
    }
}

/// Tokens a session has spent, all its models together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Tokens {
    /// Fresh input.
    pub input: u64,
    /// Output, thinking included.
    pub output: u64,
    /// Input read from the cache.
    pub cache_read: u64,
    /// Input written to the cache.
    pub cache_write: u64,
}

impl Tokens {
    /// Every token, of every kind.
    pub fn total(&self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_write
    }
}

/// Something a session started that runs beside its turn: a subagent,
/// or a command in the background.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Task {
    /// The tool call that started it (Claude Code's `tool_use` id), or
    /// the agent's own id for it when that isn't known (a subagent hooks
    /// report).
    pub id: ToolCallId,
    /// The session that started it.
    pub session: MemberId,
    /// What it is.
    pub kind: TaskKind,
    /// What it is for, in the agent's words.
    pub description: Option<String>,
    /// Whether it runs in the background, its turn not waiting on it.
    pub background: bool,
    /// The subagent that started it, when it wasn't the session itself.
    pub parent: Option<ToolCallId>,
    /// How it stands.
    pub state: TaskState,
    /// When it started.
    pub started: Option<Timestamp>,
    /// When it ended, once it has.
    pub ended: Option<Timestamp>,
    /// The tools it called, for a subagent whose calls are seen.
    pub tools: Option<u32>,
    /// The last tool it called.
    pub last_tool: Option<Tool>,
    /// How it ended, in the agent's words, such as `completed (exit code
    /// 0)`.
    pub outcome: Option<String>,
}

/// What a [`Task`] is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum TaskKind {
    /// A subagent (Claude Code's `Agent` tool, once `Task`).
    Subagent {
        /// Its type, such as `general-purpose` or `Explore`.
        kind: Option<String>,
    },
    /// A command run in the background, such as `Bash` with
    /// `run_in_background`, or `Monitor`.
    Command {
        /// The tool that runs it.
        tool: String,
        /// What it runs, short.
        command: Option<String>,
    },
}

/// How a [`Task`] stands. Ended states come after running, so a tie
/// between two reports settles on the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum TaskState {
    /// Still running.
    #[default]
    Running,
    /// Finished.
    Done,
    /// Failed.
    Failed,
    /// Stopped or killed before it finished.
    Stopped,
    /// Its session ended before it said how it ended.
    Lost,
}

impl TaskState {
    /// Whether it is still running.
    pub fn running(self) -> bool {
        self == Self::Running
    }
}

/// A process under an agent's own, as `ps` sees it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Process {
    /// Its id.
    pub pid: u32,
    /// Its parent's id.
    pub parent: u32,
    /// How deep under the agent's process: 0 for the agent's own.
    pub depth: u32,
    /// Its command line.
    pub command: String,
    /// CPU it uses, in tenths of a percent of one core (`ps`'s `%cpu`).
    pub cpu: u32,
    /// When it started, to the second.
    pub started: Timestamp,
    /// Resident memory, in KiB, where `ps` may read it: macOS refuses
    /// `rss` to a process without an entitlement, so there it's `None`.
    pub memory: Option<u64>,
}

impl Process {
    /// How long it has run, as of `now`.
    pub fn elapsed(&self, now: Timestamp) -> Duration {
        Duration::try_from(now.duration_since(self.started)).unwrap_or_default()
    }
}

/// A working copy of a project's repository, as `git worktree list`
/// says: its main one, or a linked one an agent works in.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Worktree {
    /// Where it is.
    pub path: PathBuf,
    /// The branch checked out; `None` when detached.
    pub branch: Option<String>,
    /// The commit checked out, abbreviated.
    pub head: String,
    /// Whether it is the repository's main working copy.
    pub main: bool,
    /// Commits ahead of and behind the main branch; `None` when that
    /// couldn't be told, or for the main branch itself.
    pub against_main: Option<Divergence>,
    /// Files changed in it, staged or not, and untracked ones; `None`
    /// when git couldn't read it (its folder is gone, say).
    pub dirty: Option<u32>,
    /// The issue its branch is for, such as `HGR-263`; see [`issue_key`].
    pub issue: Option<String>,
}

impl Worktree {
    /// Whether `cwd` is inside it.
    pub fn holds(&self, cwd: &Path) -> bool {
        cwd.starts_with(&self.path)
    }
}

/// The issue key a branch is named after, uppercase: the first
/// `/`-separated part that starts with letters, a dash and digits, such
/// as `hgr-263-logo` or `pplanel/hgr-263-logo` (Linear's own naming).
///
/// ```
/// use gc_domain::runtime::issue_key;
///
/// assert_eq!(issue_key("hgr-263-logo").as_deref(), Some("HGR-263"));
/// assert_eq!(issue_key("pplanel/hgr-274").as_deref(), Some("HGR-274"));
/// assert_eq!(issue_key("main"), None);
/// assert_eq!(issue_key("v-2-fix"), None);
/// ```
pub fn issue_key(branch: &str) -> Option<String> {
    branch.split('/').find_map(|part| {
        let (team, rest) = part.split_once('-')?;
        let number: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let after = rest[number.len()..].chars().next();
        let fits = (2..=8).contains(&team.len())
            && team.chars().all(|c| c.is_ascii_alphabetic())
            && !number.is_empty()
            && after.is_none_or(|c| matches!(c, '-' | '_' | '.'));
        fits.then(|| format!("{}-{number}", team.to_ascii_uppercase()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_keys_come_from_any_part_of_the_branch() {
        assert_eq!(issue_key("hgr-273-sub-tabs").as_deref(), Some("HGR-273"));
        assert_eq!(issue_key("HGR-12").as_deref(), Some("HGR-12"));
        assert_eq!(issue_key("feature/eng-7_x").as_deref(), Some("ENG-7"));
        assert_eq!(issue_key("hgr-27x"), None, "digits then something else");
        assert_eq!(issue_key("hgr-"), None);
        assert_eq!(issue_key("worktree-agent-ab12"), None);
    }

    #[test]
    fn an_unknown_or_empty_window_has_no_share() {
        let used = |window| ContextUse { used: 10, window }.percent();
        assert_eq!(used(Some(0)), None);
        assert_eq!(used(Some(1_000)), Some(1));
    }

    #[test]
    fn a_process_has_run_since_it_started() {
        let started: Timestamp = "2026-10-19T08:00:00Z".parse().unwrap();
        let process = Process {
            pid: 2,
            parent: 1,
            depth: 0,
            command: "claude".into(),
            cpu: 0,
            started,
            memory: None,
        };
        let now: Timestamp = "2026-10-19T08:01:30Z".parse().unwrap();
        assert_eq!(process.elapsed(now), Duration::from_secs(90));
        assert_eq!(
            process.elapsed(started - jiff::SignedDuration::from_secs(5)),
            Duration::ZERO
        );
    }
}
