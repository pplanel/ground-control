//! The mock's GitHub: CI runs that can be started again.

use gc_domain::action::{Context, Scope};
use gc_domain::event::DomainEvent;
use gc_domain::id::ProjectId;
use gc_domain::message::{About, Content, Event, Level, Source};
use gc_domain::project::CiState;
use jiff::SignedDuration;
use strum::{Display, EnumString, VariantArray};

use crate::connector::{Actions, Connector, Emit, Outbox, Spec, Timed};

/// How long a run takes.
const RUN_TIME: SignedDuration = SignedDuration::from_secs(4);

/// What the mock GitHub can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, EnumString, VariantArray)]
pub enum Github {
    /// Re-run the project's CI.
    #[strum(serialize = "ci.rerun")]
    RerunCi,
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
        let ci = |ci| {
            Emit::Event(DomainEvent::CiChanged {
                project: project.clone(),
                ci,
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
