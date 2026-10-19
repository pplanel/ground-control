//! GitHub's vocabulary in Ground Control: its actions, signal and pages,
//! shared by the real connector ([`GhGithub`], through the `gh` command)
//! and the mock one, so both offer exactly the same.

mod gh;

use gc_domain::action::{Icon, Scope};
use gc_domain::card::View;
use gc_domain::form::Field;
use gc_domain::signal::{SubjectKind, Tone, Value};
use strum::{Display, EnumString, VariantArray};

use crate::connector::{Actions, Page, Pages, Signal, Signals, Spec};

pub use gh::GhGithub;

/// What GitHub lets you do from Ground Control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, EnumString, VariantArray)]
pub enum Github {
    /// Re-run the project's CI.
    #[strum(serialize = "ci.rerun")]
    RerunCi,
    /// Run a workflow, asking which, on what branch, and whether for real.
    #[strum(serialize = "workflow.run")]
    RunWorkflow,
    /// Open the project's repository in the browser.
    #[strum(serialize = "repo.browse")]
    Browse,
}

/// What GitHub keeps about projects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, VariantArray)]
pub enum GithubSignal {
    /// The latest CI run on the checked-out branch.
    #[strum(serialize = "ci")]
    Ci,
}

impl Signals for GithubSignal {
    fn spec(self) -> Signal {
        match self {
            GithubSignal::Ci => Signal::new("ci", SubjectKind::Project).on_card(),
        }
    }
}

/// The pages GitHub adds to project rooms: a table each, with GitHub's
/// actions beside it. Its open issues and pull requests suggest a card
/// for the overview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, VariantArray)]
pub enum GithubPage {
    /// Open issues and pull requests.
    #[strum(serialize = "issues")]
    Issues,
    /// Actions workflows and their latest runs.
    #[strum(serialize = "workflows")]
    Workflows,
    /// Deployment environments.
    #[strum(serialize = "environments")]
    Environments,
    /// Actions secrets: names and dates only, never values.
    #[strum(serialize = "secrets")]
    Secrets,
}

impl Pages for GithubPage {
    fn spec(self) -> Page {
        let (label, keys) = match self {
            GithubPage::Issues => ("Issues", "g a i"),
            GithubPage::Workflows => ("Workflows", "g a w"),
            GithubPage::Environments => ("Environments", "g a e"),
            GithubPage::Secrets => ("Secrets", "g a s"),
        };
        let page = Page::new(label, SubjectKind::Project)
            .keys(keys)
            .actions_beside();
        match self {
            GithubPage::Issues => page.card("Issues and PRs", View::Table, 5),
            GithubPage::Workflows | GithubPage::Environments | GithubPage::Secrets => page,
        }
    }
}

impl GithubPage {
    /// The headings of the page's table.
    pub fn columns(self) -> &'static [&'static str] {
        match self {
            GithubPage::Issues => &["#", "title", "kind", "state"],
            GithubPage::Workflows => &["workflow", "last run", "branch", "when"],
            GithubPage::Environments => &["environment", "url", "last deploy"],
            GithubPage::Secrets => &["secret", "scope", "updated"],
        }
    }
}

/// Where a project's latest CI run stands: GitHub's notion, reported as
/// the `github.ci` signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CiState {
    /// No run, or none known.
    Unknown,
    /// A run is in progress.
    Running,
    /// The latest run passed.
    Passing,
    /// The latest run failed.
    Failing,
}

impl CiState {
    /// The signal value it reports.
    pub fn value(self) -> Value {
        let (tone, text) = match self {
            Self::Unknown => (Tone::Quiet, "unknown"),
            Self::Running => (Tone::Busy, "running"),
            Self::Passing => (Tone::Good, "passing"),
            Self::Failing => (Tone::Bad, "failing"),
        };
        Value::Status {
            tone,
            text: text.into(),
        }
    }
}

impl Actions for Github {
    fn spec(self) -> Spec {
        match self {
            Github::RerunCi => Spec::new("re-run CI", Scope::Project)
                .command("gh rerun")
                .keys("g a r")
                .primary()
                .icon(Icon::Rerun),
            Github::Browse => Spec::new("open in browser", Scope::Project)
                .command("gh browse")
                .keys("g a o")
                .icon(Icon::Browser),
            Github::RunWorkflow => Spec::new("run a workflow", Scope::Project)
                .command("gh run")
                .keys("g a shift-r")
                .icon(Icon::Run)
                .form(vec![
                    Field::choice(
                        "workflow",
                        "Workflow",
                        &["release.yml", "ci.yml", "nightly.yml"],
                    ),
                    Field::text("branch", "Branch", "main", true),
                    Field::toggle("dry_run", "Dry run", true),
                ]),
        }
    }
}
