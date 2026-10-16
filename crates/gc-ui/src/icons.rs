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
    /// CI state unknown.
    pub ci_unknown: &'static str,
    /// CI running.
    pub ci_running: &'static str,
    /// CI passing.
    pub ci_passing: &'static str,
    /// CI failing.
    pub ci_failing: &'static str,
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
            ci_unknown: nerd!("oct-circle"),
            ci_running: nerd!("oct-sync"),
            ci_passing: nerd!("oct-check_circle"),
            ci_failing: nerd!("oct-x_circle"),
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
            ci_unknown: "·",
            ci_running: "◐",
            ci_passing: "✓",
            ci_failing: "✗",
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
