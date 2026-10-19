//! The mock's Linear: a project's issues.

use std::future::Future;

use gc_domain::action::Context;
use gc_domain::card::View;
use gc_domain::id::ProjectId;
use gc_domain::page::{PageContent, Row};
use gc_domain::signal::{Subject, SubjectKind, Tone, Value};
use strum::{Display, VariantArray};

use crate::connector::{
    Change, Connector, Emit, NoActions, NoSignals, Outbox, Page, Pages, page_id,
};

/// The page the mock Linear adds to project rooms: a table, whose first
/// rows it suggests as a card for the overview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, VariantArray)]
pub enum LinearPage {
    /// The project's issues.
    #[strum(serialize = "issues")]
    Issues,
}

impl Pages for LinearPage {
    fn spec(self) -> Page {
        match self {
            LinearPage::Issues => {
                Page::new("Linear", SubjectKind::Project)
                    .keys("g l")
                    .card("Linear", View::Table, 5)
            }
        }
    }
}

/// The headings of the issues' table.
const COLUMNS: &[&str] = &["issue", "title", "state", "assignee"];

/// A pretend Linear that reports each known project's issues once, when
/// plugged.
#[derive(Debug, Clone, Default)]
pub struct MockLinear {
    projects: Vec<ProjectId>,
}

impl MockLinear {
    /// A Linear that knows `projects`.
    pub fn new(projects: impl IntoIterator<Item = ProjectId>) -> Self {
        Self {
            projects: projects.into_iter().collect(),
        }
    }
}

impl Connector for MockLinear {
    type Action = NoActions;
    type Signal = NoSignals;
    type Page = LinearPage;

    fn name(&self) -> &str {
        "linear"
    }

    async fn invoke(&mut self, action: NoActions, _context: Context, _out: &Outbox) {
        match action {}
    }

    fn watch(&mut self, out: Outbox) -> impl Future<Output = ()> + Send + 'static {
        let page = page_id(self, LinearPage::Issues);
        let pages: Vec<Emit> = self
            .projects
            .iter()
            .map(|project| {
                Emit::Change(Change::Page {
                    subject: Subject::Project(project.clone()),
                    page: page.clone(),
                    content: PageContent::table(COLUMNS, issues(project)),
                })
            })
            .collect();
        async move {
            for emit in pages {
                out.emit(emit).await;
            }
        }
    }
}

/// A believable list of `project`'s issues.
fn issues(project: &ProjectId) -> Vec<Row> {
    let rows: &[(&str, &str, Tone, &str, &str)] = match project.to_string().as_str() {
        "ground-control" => &[
            ("HGR-221", "Room tabs", Tone::Busy, "In Progress", "Liet"),
            (
                "HGR-225",
                "DMs, room switcher, polish",
                Tone::Quiet,
                "Todo",
                "Liet",
            ),
            (
                "HGR-234",
                "Connector forms and popups",
                Tone::Quiet,
                "Backlog",
                "—",
            ),
        ],
        "airshell" => &[
            (
                "AIR-61",
                "Pairing over AWDL",
                Tone::Busy,
                "In Progress",
                "Thufir",
            ),
            ("AIR-57", "Crate split", Tone::Good, "Done", "Pedro"),
        ],
        "claude-mesh" => &[(
            "HGR-215",
            "Names for the agents",
            Tone::Good,
            "Done",
            "Duncan",
        )],
        _ => &[],
    };
    rows.iter()
        .map(|(id, title, tone, state, who)| {
            vec![
                Value::Text((*id).into()),
                Value::Text((*title).into()),
                Value::Status {
                    tone: *tone,
                    text: (*state).into(),
                },
                Value::Text((*who).into()),
            ]
        })
        .collect()
}
