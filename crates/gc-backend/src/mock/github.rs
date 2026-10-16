//! The mock's GitHub: CI runs that can be started again.

use gc_domain::action::{Context, Scope};
use gc_domain::event::DomainEvent;
use gc_domain::form::{Answers, Field, FormSpec, Question};
use gc_domain::id::{ProjectId, QuestionId};
use gc_domain::message::{About, Content, Event, Level, Source};
use gc_domain::signal::{Subject, SubjectKind, Tone, Value};
use gc_domain::tab::Row;
use jiff::SignedDuration;
use strum::{Display, EnumString, VariantArray};

use crate::connector::{
    Actions, Change, Connector, Emit, Outbox, Signal, Signals, Spec, Tab, Tabs, Timed, signal_id,
    tab_id,
};

/// How long a run takes.
const RUN_TIME: SignedDuration = SignedDuration::from_secs(4);

/// What the mock GitHub can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, EnumString, VariantArray)]
pub enum Github {
    /// Re-run the project's CI.
    #[strum(serialize = "ci.rerun")]
    RerunCi,
    /// Run a workflow, asking which, on what branch, and whether for real.
    #[strum(serialize = "workflow.run")]
    RunWorkflow,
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

/// The tables the mock GitHub adds to project rooms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, VariantArray)]
pub enum GithubTab {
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

impl Tabs for GithubTab {
    fn spec(self) -> Tab {
        let project = SubjectKind::Project;
        match self {
            GithubTab::Issues => {
                Tab::new("Issues", project, &["#", "title", "kind", "state"]).keys("g a i")
            }
            GithubTab::Workflows => Tab::new(
                "Workflows",
                project,
                &["workflow", "last run", "branch", "when"],
            )
            .keys("g a w"),
            GithubTab::Environments => Tab::new(
                "Environments",
                project,
                &["environment", "url", "last deploy"],
            )
            .keys("g a e"),
            GithubTab::Secrets => {
                Tab::new("Secrets", project, &["secret", "scope", "updated"]).keys("g a s")
            }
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
            Github::RunWorkflow => Spec::new("run a workflow", Scope::Project)
                .command("gh run")
                .keys("g a shift-r")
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

/// A pretend GitHub that re-runs CI on request: the run starts at once
/// and passes a few seconds later, in the background. It owns only its
/// run numbers.
#[derive(Debug, Clone, Default)]
pub struct MockGithub {
    /// The projects whose tables it reports when plugged.
    projects: Vec<ProjectId>,
    /// Runs counted so far, after the fixtures' `#38`.
    runs: u32,
}

impl MockGithub {
    /// A GitHub that knows `projects`, and reports their tables when
    /// plugged.
    pub fn new(projects: impl IntoIterator<Item = ProjectId>) -> Self {
        Self {
            projects: projects.into_iter().collect(),
            runs: 0,
        }
    }

    /// A run of the workflow the form chose, on its branch, reported in
    /// the project's room; a dry run says so.
    fn run_workflow(&mut self, project: &ProjectId, context: &Context) -> Vec<Timed> {
        let run = 39 + self.runs;
        self.runs += 1;
        let answer = |name: &str, or: &str| {
            context
                .answers
                .get(name)
                .cloned()
                .unwrap_or_else(|| or.to_string())
        };
        let workflow = answer("workflow", "ci.yml");
        let branch = answer("branch", "main");
        let dry = if answer("dry_run", "false") == "true" {
            " (dry run)"
        } else {
            ""
        };
        let event = |text: String| Emit::Post {
            about: About::Project(project.clone()),
            content: Content::Event(Event {
                source: Source::Ci,
                text,
                level: Level::Info,
            }),
        };
        let mut timeline = vec![
            Timed::new(
                SignedDuration::ZERO,
                event(format!("#{run} {workflow} on {branch} started{dry}")),
            ),
            Timed::new(
                RUN_TIME,
                event(format!("#{run} {workflow} on {branch} passed{dry}")),
            ),
        ];
        // A real release asks before it goes out.
        if workflow == "release.yml" && dry.is_empty() {
            let question = Question {
                id: QuestionId::new(format!("github.deploy-{run}-{project}")),
                connector: "github".into(),
                title: format!("Deploy {project} #{run} to production?"),
                form: FormSpec {
                    fields: vec![
                        Field::choice("deploy", "Deploy", &["now", "hold"]),
                        Field::text("note", "Note", "", false),
                    ],
                },
            };
            timeline.push(Timed::new(
                RUN_TIME,
                Emit::Event(DomainEvent::Asked(question)),
            ));
        }
        timeline
    }

    /// A run of `project`'s CI, from start to finish.
    fn rerun(&mut self, project: &ProjectId) -> Vec<Timed> {
        let run = 39 + self.runs;
        self.runs += 1;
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
    type Tab = GithubTab;

    fn name(&self) -> &str {
        "github"
    }

    /// Reports every known project's tables, once.
    fn watch(&mut self, out: Outbox) -> impl Future<Output = ()> + Send + 'static {
        let tables: Vec<Emit> = self
            .projects
            .iter()
            .flat_map(|project| GithubTab::VARIANTS.iter().map(move |&tab| (project, tab)))
            .map(|(project, tab)| {
                Emit::Change(Change::Table {
                    subject: Subject::Project(project.clone()),
                    tab: tab_id(self, tab),
                    rows: table(project, tab),
                })
            })
            .collect();
        async move {
            for emit in tables {
                out.emit(emit).await;
            }
        }
    }

    /// A deploy question answered: deployed or held, said in the project's
    /// room.
    async fn answered(&mut self, question: QuestionId, answers: Answers, out: &Outbox) {
        let id = question.to_string();
        let Some(rest) = id.strip_prefix("github.deploy-") else {
            return;
        };
        let Some((run, project)) = rest.split_once('-') else {
            return;
        };
        let note = answers
            .get("note")
            .filter(|n| !n.is_empty())
            .map(|n| format!(": {n}"))
            .unwrap_or_default();
        let text = match answers.get("deploy").map(String::as_str) {
            Some("now") => format!("#{run} deployed to production{note}"),
            _ => format!("#{run} held, not deployed{note}"),
        };
        out.emit(Emit::Event(DomainEvent::Answered { question }))
            .await;
        out.emit(Emit::Post {
            about: About::Project(ProjectId::new(project)),
            content: Content::Event(Event {
                source: Source::Ci,
                text,
                level: Level::Info,
            }),
        })
        .await;
    }

    async fn invoke(&mut self, action: Github, context: Context, out: &Outbox) {
        match action {
            // The app checks the scope; without a project, nothing to run.
            Github::RerunCi => {
                if let Some(project) = &context.project {
                    out.play(self.rerun(project));
                }
            }
            Github::RunWorkflow => {
                if let Some(project) = &context.project {
                    out.play(self.run_workflow(project, &context));
                }
            }
        }
    }
}

/// A believable table for `project`'s `tab`. Secrets carry names and
/// dates only: there are no values to show.
fn table(project: &ProjectId, tab: GithubTab) -> Vec<Row> {
    let text = |s: &str| Value::Text(s.into());
    let status = |state: CiState| state.value();
    let name = project.to_string();
    match tab {
        GithubTab::Issues => {
            let issues: &[(&str, &str, &str)] = match name.as_str() {
                "claude-mesh" => &[
                    ("41", "tail race in sync.rs", "pull request"),
                    ("38", "deletions don't sync", "issue"),
                ],
                "ground-control" => &[
                    ("4", "room screen skeleton", "pull request"),
                    ("3", "tabs as connector tables", "issue"),
                ],
                "airshell" => &[("25", "AIR-57 crate split", "pull request")],
                _ => &[],
            };
            issues
                .iter()
                .map(|(n, title, kind)| {
                    vec![
                        text(&format!("#{n}")),
                        text(title),
                        text(kind),
                        Value::Status {
                            tone: Tone::Good,
                            text: "open".into(),
                        },
                    ]
                })
                .collect()
        }
        GithubTab::Workflows => vec![
            vec![
                text("ci.yml"),
                status(if name == "claude-mesh" {
                    CiState::Failing
                } else {
                    CiState::Passing
                }),
                text("main"),
                text("25m ago"),
            ],
            vec![
                text("release.yml"),
                status(CiState::Passing),
                text("main"),
                text("3d ago"),
            ],
        ],
        GithubTab::Environments => vec![
            vec![
                text("production"),
                text(&format!("https://{name}.pplanel.dev")),
                status(CiState::Passing),
            ],
            vec![
                text("staging"),
                text(&format!("https://staging.{name}.pplanel.dev")),
                status(CiState::Unknown),
            ],
        ],
        GithubTab::Secrets => vec![
            vec![
                text("CACHIX_AUTH_TOKEN"),
                text("repository"),
                text("3 weeks ago"),
            ],
            vec![text("DEPLOY_KEY"), text("production"), text("2 months ago")],
        ],
    }
}
