//! The mock's GitHub: CI runs that can be started again.

use gc_domain::action::{ActionSpec, Scope};
use gc_domain::command::Command;
use gc_domain::event::DomainEvent;
use gc_domain::id::{ActionId, ProjectId};
use gc_domain::message::{About, Content, Event, Level, Source};
use gc_domain::project::CiState;
use jiff::{SignedDuration, Timestamp};

use crate::connector::{Connector, Emit, Timed};

/// The one action: re-run a project's CI.
const RERUN: &str = "github.ci.rerun";
/// How long a run takes.
const RUN_TIME: SignedDuration = SignedDuration::from_secs(4);

/// A pretend GitHub that re-runs CI on request: the run starts at once
/// and passes a few seconds later. It owns only its run numbers.
///
/// ```
/// use gc_backend::connector::{Connector, Emit};
/// use gc_backend::mock::MockGithub;
/// use gc_domain::action::Context;
/// use gc_domain::command::Command;
/// use gc_domain::event::DomainEvent;
/// use gc_domain::id::{ActionId, ProjectId};
/// use gc_domain::project::CiState;
///
/// let mut github = MockGithub::default();
/// let rerun = Command::Invoke {
///     action: ActionId::new("github.ci.rerun"),
///     context: Context { project: Some(ProjectId::new("claude-mesh")), ..Context::default() },
/// };
/// let states: Vec<_> = github
///     .handle(&rerun, "2026-10-16T12:00:00Z".parse().unwrap())
///     .into_iter()
///     .filter_map(|t| match t.emit {
///         Emit::Event(DomainEvent::CiChanged { ci, .. }) => Some(ci),
///         _ => None,
///     })
///     .collect();
/// assert_eq!(states, [CiState::Running, CiState::Passing]);
/// ```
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
    fn name(&self) -> &str {
        "github"
    }

    fn actions(&self) -> Vec<ActionSpec> {
        vec![ActionSpec {
            id: ActionId::new(RERUN),
            summary: "re-run CI".into(),
            scope: Scope::Project,
            command: Some("gh rerun".into()),
            keys: Some("g a r".into()),
        }]
    }

    fn handle(&mut self, command: &Command, _now: Timestamp) -> Vec<Timed> {
        match command {
            Command::Invoke { action, context } if action.to_string() == RERUN => context
                .project
                .as_ref()
                .map(|project| self.rerun(project))
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }
}
