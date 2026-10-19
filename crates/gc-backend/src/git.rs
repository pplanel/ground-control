//! What git says about a working copy: its branch, how it stands against
//! its upstream, what is changed in it, its other worktrees, the
//! repository its `origin` names, and its last commits; and each of its
//! repository's worktrees, with how it stands against the main branch
//! ([`read_worktrees`]).
//!
//! Reading runs `git` (one `status --porcelain=v2 --branch` gives branch,
//! upstream and changes at once); what it prints is parsed by plain
//! functions, so they are tested without a repository.
//!
//! ```
//! use gc_backend::git::{repository, status};
//! use gc_domain::project::Divergence;
//!
//! let (branch, copy) = status("# branch.head main\n# branch.ab +9 -0\n1 .M N... a\n? b\n");
//! assert_eq!(branch.as_deref(), Some("main"));
//! assert_eq!(copy.upstream, Some(Divergence { ahead: 9, behind: 0 }));
//! assert_eq!(copy.dirty, 2);
//! assert_eq!(
//!     repository("git@github.com:pplanel/ground-control.git").as_deref(),
//!     Some("pplanel/ground-control")
//! );
//! ```

use std::path::{Path, PathBuf};

use gc_domain::project::{Commit, Divergence, WorkingCopy};
use gc_domain::runtime::{Worktree, issue_key};

/// What one reading of a working copy found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    /// The branch checked out; `None` for a detached head.
    pub branch: Option<String>,
    /// How it stands.
    pub copy: WorkingCopy,
    /// Its `origin` as `owner/name`, if it has one that reads so.
    pub repository: Option<String>,
    /// The last commits on its branch, newest first.
    pub commits: Vec<Commit>,
}

/// How many commits a reading keeps.
const COMMITS: usize = 5;

/// What `git log` prints per commit: hash, date and subject, a unit
/// separator apart.
const LOG_FORMAT: &str = "--format=%h%x1f%cI%x1f%s";

/// Reads the working copy at `path`, or `None` when git can't: no git,
/// or no working copy there.
pub async fn read(path: &Path) -> Option<Reading> {
    let (branch, mut copy) = status(&git(path, &["status", "--porcelain=v2", "--branch"]).await?);
    if let Some(list) = git(path, &["worktree", "list", "--porcelain"]).await {
        copy.worktrees = worktrees(&list);
    }
    let repository = git(path, &["remote", "get-url", "origin"])
        .await
        .and_then(|url| repository(url.trim()));
    let count = format!("-{COMMITS}");
    let commits = git(path, &["log", &count, LOG_FORMAT])
        .await
        .map(|text| log(&text))
        .unwrap_or_default();
    Some(Reading {
        branch,
        copy,
        repository,
        commits,
    })
}

/// Runs `git` in `path` with `args`, returning what it prints when it
/// succeeds. Without optional locks: a `status` that refreshed the index
/// would hold `index.lock`, and an agent committing at that moment would
/// fail.
async fn git(path: &Path, args: &[&str]) -> Option<String> {
    let output = tokio::process::Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(path)
        .args(args)
        .output()
        .await
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The branch and how the copy stands, from `git status --porcelain=v2
/// --branch`: the `# branch.head` and `# branch.ab` headers, and a line
/// per changed or untracked file. Ignored files don't count.
pub fn status(text: &str) -> (Option<String>, WorkingCopy) {
    let mut branch = None;
    let mut copy = WorkingCopy::default();
    for line in text.lines() {
        if let Some(head) = line.strip_prefix("# branch.head ") {
            branch = (head != "(detached)").then(|| head.to_string());
        } else if let Some(ab) = line.strip_prefix("# branch.ab ") {
            copy.upstream = divergence(ab);
        } else if line.starts_with(['1', '2', 'u', '?']) {
            copy.dirty += 1;
        }
    }
    (branch, copy)
}

/// `+9 -0` as nine ahead, none behind.
fn divergence(ab: &str) -> Option<Divergence> {
    let mut parts = ab.split_whitespace();
    let ahead = parts.next()?.strip_prefix('+')?.parse().ok()?;
    let behind = parts.next()?.strip_prefix('-')?.parse().ok()?;
    Some(Divergence { ahead, behind })
}

/// How many worktrees `git worktree list --porcelain` lists besides the
/// main one.
pub fn worktrees(text: &str) -> u32 {
    let all = text.lines().filter(|l| l.starts_with("worktree ")).count();
    u32::try_from(all.saturating_sub(1)).unwrap_or(u32::MAX)
}

/// One worktree as `git worktree list --porcelain` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    /// Where it is.
    pub path: PathBuf,
    /// Its commit, in full.
    pub head: String,
    /// Its branch, without `refs/heads/`; `None` when detached.
    pub branch: Option<String>,
}

/// The worktrees `git worktree list --porcelain` lists, the main one
/// first; bare ones (no files to work in) are left out.
///
/// ```
/// use gc_backend::git::listed;
///
/// let text = "worktree /src/gc\nHEAD f6e8472c\nbranch refs/heads/main\n\nworktree /src/gc/.claude/worktrees/hgr-264\nHEAD f6e8472c\ndetached\n\n";
/// let listed = listed(text);
/// assert_eq!(listed[0].branch.as_deref(), Some("main"));
/// assert_eq!(listed[1].branch, None);
/// ```
pub fn listed(text: &str) -> Vec<Listed> {
    text.split("\n\n")
        .filter_map(|entry| {
            let mut path = None;
            let mut head = String::new();
            let mut branch = None;
            for line in entry.lines() {
                if let Some(p) = line.strip_prefix("worktree ") {
                    path = Some(PathBuf::from(p));
                } else if let Some(h) = line.strip_prefix("HEAD ") {
                    head = h.to_string();
                } else if let Some(b) = line.strip_prefix("branch ") {
                    branch = Some(b.strip_prefix("refs/heads/").unwrap_or(b).to_string());
                } else if line == "bare" {
                    return None;
                }
            }
            Some(Listed {
                path: path?,
                head,
                branch,
            })
        })
        .collect()
}

/// The worktrees of the repository `path` is in, its main one first:
/// each one's branch and the issue it names, how it stands against the
/// main branch, and what is changed in it. `None` when git can't list
/// them.
///
/// The main branch is the one `origin/HEAD` names when there is such a
/// branch here, else the main worktree's.
pub async fn read_worktrees(path: &Path) -> Option<Vec<Worktree>> {
    let listed = listed(&git(path, &["worktree", "list", "--porcelain"]).await?);
    let main = main_branch(path, listed.first()).await;
    let mut worktrees = Vec::with_capacity(listed.len());
    for (n, entry) in listed.into_iter().enumerate() {
        let against_main = match &main {
            Some(main) if entry.branch.as_ref() != Some(main) && !entry.head.is_empty() => {
                let range = format!("{main}...{}", entry.head);
                git(path, &["rev-list", "--left-right", "--count", &range])
                    .await
                    .and_then(|counts| against(&counts))
            }
            _ => None,
        };
        let dirty = git(&entry.path, &["status", "--porcelain=v2"])
            .await
            .map(|text| status(&text).1.dirty);
        worktrees.push(Worktree {
            issue: entry.branch.as_deref().and_then(issue_key),
            head: entry.head.chars().take(7).collect(),
            main: n == 0,
            against_main,
            dirty,
            branch: entry.branch,
            path: entry.path,
        });
    }
    Some(worktrees)
}

/// The main branch of the repository at `path`: `origin/HEAD`'s, when
/// that branch is here, else `main_worktree`'s.
async fn main_branch(path: &Path, main_worktree: Option<&Listed>) -> Option<String> {
    let origin = git(
        path,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
    )
    .await
    .and_then(|name| {
        let name = name.trim();
        name.split_once('/').map(|(_, branch)| branch.to_string())
    });
    if let Some(branch) = origin {
        let local = format!("refs/heads/{branch}");
        if git(path, &["rev-parse", "--verify", "--quiet", &local])
            .await
            .is_some()
        {
            return Some(branch);
        }
    }
    main_worktree.and_then(|w| w.branch.clone())
}

/// `git rev-list --left-right --count main...head`'s `behind ahead`.
fn against(counts: &str) -> Option<Divergence> {
    let mut parts = counts.split_whitespace();
    let behind = parts.next()?.parse().ok()?;
    let ahead = parts.next()?.parse().ok()?;
    Some(Divergence { ahead, behind })
}

/// The commits `git log` printed as hash, date and subject a unit
/// separator apart (`%h%x1f%cI%x1f%s`), in order; a line
/// that doesn't read so is left out.
///
/// ```
/// use gc_backend::git::log;
///
/// let commits = log("82aaab5\x1f2026-10-18T22:52:37-03:00\x1fPages are data\n");
/// assert_eq!(commits[0].id, "82aaab5");
/// assert_eq!(commits[0].subject, "Pages are data");
/// ```
pub fn log(text: &str) -> Vec<Commit> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\x1f');
            let id = parts.next()?.to_string();
            let at = parts.next()?.parse().ok()?;
            let subject = parts.next()?.to_string();
            Some(Commit { id, subject, at })
        })
        .collect()
}

/// The `owner/name` a remote URL points at, over SSH or HTTPS, with or
/// without `.git`; `None` for one that doesn't read so, such as a local
/// path.
pub fn repository(url: &str) -> Option<String> {
    let rest = if let Some((_, rest)) = url.split_once("://") {
        // https://github.com/owner/name, ssh://git@host/owner/name
        rest.split_once('/')?.1
    } else {
        // git@github.com:owner/name
        url.split_once(':')?.1
    };
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (owner, name) = rest.rsplit_once('/')?;
    let owner = owner.rsplit('/').next()?;
    (!owner.is_empty() && !name.is_empty()).then(|| format!("{owner}/{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clean_copy_on_its_upstream_is_known_and_at_zero() {
        let text = "# branch.oid abc\n# branch.head main\n# branch.upstream origin/main\n# branch.ab +0 -0\n";
        let (branch, copy) = status(text);
        assert_eq!(branch.as_deref(), Some("main"));
        assert_eq!(
            copy,
            WorkingCopy {
                upstream: Some(Divergence::default()),
                dirty: 0,
                worktrees: 0,
            }
        );
    }

    #[test]
    fn without_an_upstream_or_a_branch_those_are_unknown() {
        let (branch, copy) = status("# branch.oid abc\n# branch.head (detached)\n! ignored\n");
        assert_eq!(branch, None);
        assert_eq!(copy.upstream, None);
        assert_eq!(copy.dirty, 0, "ignored files don't count");
    }

    #[test]
    fn changed_renamed_unmerged_and_untracked_files_count() {
        let text = "# branch.head x\n1 .M N... 1 2 3 a b c\n2 R. N... 1 2 3 a b c R100 n\to\nu UU N... x\n? new\n";
        assert_eq!(status(text).1.dirty, 4);
    }

    #[test]
    fn worktrees_besides_the_main_one_count() {
        let text = "worktree /a\nHEAD x\nbranch refs/heads/main\n\nworktree /a/.claude/worktrees/b\nHEAD y\n\nworktree /c\nHEAD z\n";
        assert_eq!(worktrees(text), 2);
        assert_eq!(worktrees(""), 0);
    }

    #[test]
    fn worktrees_list_with_their_branches_and_bare_ones_are_left_out() {
        let text = "worktree /src/gc
HEAD f6e8472cddf30b653506facf59303f4137b70c46
branch refs/heads/main

worktree /src/gc/.claude/worktrees/hgr-273
HEAD d3c03463ee8118cc407f4dbb2134201926db3505
branch refs/heads/hgr-273-subtabs

worktree /srv/gc.git
bare

worktree /src/gc/.claude/worktrees/hgr-264
HEAD f6e8472cddf30b653506facf59303f4137b70c46
detached
locked

";
        let listed = listed(text);
        let branches: Vec<Option<&str>> = listed.iter().map(|w| w.branch.as_deref()).collect();
        assert_eq!(branches, [Some("main"), Some("hgr-273-subtabs"), None]);
        assert_eq!(
            listed[1].path,
            PathBuf::from("/src/gc/.claude/worktrees/hgr-273")
        );
        assert_eq!(listed[1].head, "d3c03463ee8118cc407f4dbb2134201926db3505");
    }

    #[test]
    fn counts_read_as_behind_then_ahead() {
        assert_eq!(
            against("1\t2\n"),
            Some(Divergence {
                ahead: 2,
                behind: 1
            })
        );
        assert_eq!(against(""), None);
    }

    #[tokio::test]
    async fn this_repositorys_worktrees_read_with_the_main_one_first() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let worktrees = read_worktrees(here).await.expect("this crate is in one");
        assert!(worktrees[0].main);
        assert!(worktrees.iter().filter(|w| w.main).count() == 1);
        assert!(worktrees.iter().any(|w| here.starts_with(&w.path)));
        assert_eq!(read_worktrees(Path::new("/nowhere/at/all")).await, None);
    }

    #[test]
    fn a_log_line_that_doesnt_read_is_left_out() {
        let text = "a1\x1f2026-10-18T22:00:00Z\x1fOne\nbroken\nb2\x1fnot a date\x1fTwo\nc3\x1f2026-10-18T21:00:00+02:00\x1fThree \x1f with a separator\n";
        let commits = log(text);
        let ids: Vec<&str> = commits.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["a1", "c3"]);
        assert_eq!(commits[1].subject, "Three \x1f with a separator");
        assert_eq!(commits[1].at, "2026-10-18T19:00:00Z".parse().unwrap());
    }

    #[tokio::test]
    async fn a_working_copy_reads_and_no_working_copy_does_not() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let reading = read(here).await.expect("this crate is in one");
        assert!(!reading.commits.is_empty(), "with commits");
        assert_eq!(read(Path::new("/nowhere/at/all")).await, None);
    }

    #[test]
    fn remotes_read_as_owner_and_name() {
        for url in [
            "git@github.com:pplanel/ground-control.git",
            "git@github.com:pplanel/ground-control",
            "https://github.com/pplanel/ground-control.git",
            "https://github.com/pplanel/ground-control/",
            "ssh://git@github.com/pplanel/ground-control.git",
        ] {
            assert_eq!(
                repository(url).as_deref(),
                Some("pplanel/ground-control"),
                "{url}"
            );
        }
        assert_eq!(repository("/srv/git/plain"), None);
    }
}
