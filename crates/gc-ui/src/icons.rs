//! Icon tokens: one glyph per semantic role, in two sets.
//!
//! [`Icons::nerd`] uses Nerd Font glyphs, looked up by name at compile
//! time (an unknown name fails the build, so an icon can't silently be
//! wrong). [`Icons::unicode`] uses plain Unicode for terminals without a
//! Nerd Font. Widgets ask the theme for an icon by role and never pick a
//! glyph themselves.

use nerdle::nerd;

/// The glyph for each role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Icons {
    /// Repository events: pushes, branches.
    pub git: &'static str,
    /// GitHub events: pull requests, reviews.
    pub github: &'static str,
    /// Linear issues.
    pub linear: &'static str,
    /// CI runs.
    pub ci: &'static str,
    /// Machine events.
    pub host: &'static str,
    /// Long-running process events.
    pub process: &'static str,
    /// A status with nothing to say: unknown, none.
    pub status_quiet: &'static str,
    /// A status in progress, such as a CI run.
    pub status_busy: &'static str,
    /// A status that is fine, such as CI passing.
    pub status_good: &'static str,
    /// A status that is wrong, such as CI failing.
    pub status_bad: &'static str,
    /// A permission request waiting.
    pub pending: &'static str,
    /// A permission granted.
    pub approved: &'static str,
    /// A permission refused.
    pub denied: &'static str,
    /// An agent working or waiting (the color tells which).
    pub active: &'static str,
    /// An agent idle.
    pub idle: &'static str,
    /// An agent done.
    pub done: &'static str,
    /// Before a branch name.
    pub branch: &'static str,
    /// The Alerts room.
    pub alerts: &'static str,
    /// A direct conversation.
    pub direct: &'static str,
    /// A machine that answers.
    pub online: &'static str,
    /// A machine that doesn't.
    pub offline: &'static str,
}

impl Icons {
    /// Nerd Font glyphs, for terminals that render them.
    pub fn nerd() -> Self {
        Self {
            git: nerd!("dev-git"),
            github: nerd!("oct-mark_github"),
            linear: nerd!("oct-issue_opened"),
            ci: nerd!("oct-gear"),
            host: nerd!("md-laptop"),
            process: nerd!("oct-terminal"),
            status_quiet: nerd!("oct-circle"),
            status_busy: nerd!("oct-sync"),
            status_good: nerd!("oct-check_circle"),
            status_bad: nerd!("oct-x_circle"),
            pending: nerd!("oct-lock"),
            approved: nerd!("oct-check"),
            denied: nerd!("oct-x"),
            active: nerd!("oct-dot_fill"),
            idle: nerd!("oct-dot"),
            done: nerd!("oct-check"),
            branch: nerd!("oct-git_branch"),
            alerts: nerd!("oct-alert"),
            direct: nerd!("oct-comment"),
            online: nerd!("md-laptop"),
            offline: nerd!("md-laptop_off"),
        }
    }

    /// Plain Unicode, for terminals without a Nerd Font.
    pub fn unicode() -> Self {
        Self {
            git: "↑",
            github: "◆",
            linear: "◇",
            ci: "⚙",
            host: "▣",
            process: "▶",
            status_quiet: "·",
            status_busy: "◐",
            status_good: "✓",
            status_bad: "✗",
            pending: "?",
            approved: "✓",
            denied: "✗",
            active: "●",
            idle: "○",
            done: "✓",
            branch: "⎇",
            alerts: "»",
            direct: "@",
            online: "●",
            offline: "○",
        }
    }
}

impl Default for Icons {
    /// Plain Unicode: safe everywhere, until the terminal is known to do
    /// better.
    fn default() -> Self {
        Self::unicode()
    }
}
