//! The mock's GitHub: CI runs that can be started again.

use gc_domain::action::Context;
use gc_domain::event::DomainEvent;
use gc_domain::form::{Answers, Field, FormSpec, Question};
use gc_domain::id::{ProjectId, QuestionId};
use gc_domain::message::{About, Content, Event, Level, Source};
use gc_domain::page::{PageContent, Row};
use gc_domain::signal::{Subject, Tone, Value};
use jiff::SignedDuration;
use strum::VariantArray;

use crate::connector::{Change, Connector, Emit, Outbox, Timed, page_id, signal_id};
use crate::github::{CiState, Github, GithubPage, GithubSignal};

/// How long a run takes.
const RUN_TIME: SignedDuration = SignedDuration::from_secs(4);

/// A pretend GitHub that re-runs CI on request: the run starts at once
/// and passes a few seconds later, in the background. It owns only its
/// run numbers.
#[derive(Debug, Clone, Default)]
pub struct MockGithub {
    /// The projects whose pages it reports when plugged.
    projects: Vec<ProjectId>,
    /// Runs counted so far, after the fixtures' `#38`.
    runs: u32,
}

impl MockGithub {
    /// A GitHub that knows `projects`, and reports their pages when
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
                project: Some(project.clone()),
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
    type Page = GithubPage;

    fn name(&self) -> &str {
        "github"
    }

    fn title(&self) -> String {
        "GitHub".into()
    }

    /// Reports every known project's pages, once.
    fn watch(&mut self, out: Outbox) -> impl Future<Output = ()> + Send + 'static {
        let pages: Vec<Emit> = self
            .projects
            .iter()
            .flat_map(|project| {
                GithubPage::VARIANTS
                    .iter()
                    .map(move |&page| (project, page))
            })
            .map(|(project, page)| {
                Emit::Change(Change::Page {
                    subject: Subject::Project(project.clone()),
                    page: page_id(self, page),
                    content: PageContent::table(page.columns(), table(project, page)),
                })
            })
            .collect();
        async move {
            for emit in pages {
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
            // A pretend browser: it only says so.
            Github::Browse => {
                if let Some(project) = &context.project {
                    out.emit(Emit::Post {
                        about: About::Project(project.clone()),
                        content: Content::Event(Event {
                            source: Source::Ci,
                            text: format!("{project} opened in the browser"),
                            level: Level::Info,
                        }),
                    })
                    .await;
                }
            }
        }
    }
}

/// A believable table for `project`'s `page`. Secrets carry names and
/// dates only: there are no values to show.
fn table(project: &ProjectId, page: GithubPage) -> Vec<Row> {
    let text = |s: &str| Value::Text(s.into());
    let status = |state: CiState| state.value();
    let name = project.to_string();
    match page {
        GithubPage::Issues => {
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
        GithubPage::Workflows => vec![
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
        GithubPage::Environments => vec![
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
        GithubPage::Secrets => vec![
            vec![
                text("CACHIX_AUTH_TOKEN"),
                text("repository"),
                text("3 weeks ago"),
            ],
            vec![text("DEPLOY_KEY"), text("production"), text("2 months ago")],
        ],
    }
}
