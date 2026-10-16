//! The mock's GitHub: CI runs that can be started again.

use gc_domain::action::{Context, Scope};
use gc_domain::id::ProjectId;
use gc_domain::message::{About, Content, Event, Level, Source};
use gc_domain::signal::{Subject, SubjectKind, Tone, Value};
use jiff::SignedDuration;
use strum::{Display, EnumString, VariantArray};

use crate::connector::{
    Actions, Change, Connector, Emit, Outbox, Signal, Signals, Spec, Timed, signal_id,
};

/// How long a run takes.
const RUN_TIME: SignedDuration = SignedDuration::from_secs(4);

/// What the mock GitHub can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, EnumString, VariantArray)]
pub enum Github {
    /// Re-run the project's CI.
    #[strum(serialize = "ci.rerun")]
    RerunCi,
}

/// What the mock GitHub keeps about projects.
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
                .keys("g a r"),
        }
    }
}

/// A pretend GitHub that re-runs CI on request: the run starts at once
/// and passes a few seconds later, in the background. It owns only its
/// run numbers.
#[derive(Debug, Clone)]
pub struct MockGithub {
    /// The next run's number.
    next_run: u32,
}

impl Default for MockGithub {
    /// Runs numbered after the fixtures' `#38`.
    fn default() -> Self {
        Self { next_run: 39 }
    }
}

impl MockGithub {
    /// A run of `project`'s CI, from start to finish.
    fn rerun(&mut self, project: &ProjectId) -> Vec<Timed> {
        let run = self.next_run;
        self.next_run += 1;
        let signal = signal_id(self, GithubSignal::Ci);
        let ci = |ci: CiState| {
            Emit::Change(Change::Signal {
                subject: Subject::Project(project.clone()),
                signal: signal.clone(),
                value: ci.value(),
            })
        };
        let event = |text: String| Emit::Post {
            about: About::Project(project.clone()),
            content: Content::Event(Event {
                source: Source::Ci,
                text,
                level: Level::Info,
            }),
        };
        vec![
            Timed::new(SignedDuration::ZERO, ci(CiState::Running)),
            Timed::new(
                SignedDuration::ZERO,
                event(format!("#{run} re-run started")),
            ),
            Timed::new(RUN_TIME, ci(CiState::Passing)),
            Timed::new(RUN_TIME, event(format!("#{run} cargo test passed"))),
        ]
    }
}

impl Connector for MockGithub {
    type Action = Github;
    type Signal = GithubSignal;

    fn name(&self) -> &str {
        "github"
    }

    async fn invoke(&mut self, action: Github, context: Context, out: &Outbox) {
        match action {
            // The app checks the scope; without a project, nothing to run.
            Github::RerunCi => {
                if let Some(project) = &context.project {
                    out.play(self.rerun(project));
                }
            }
        }
    }
}
