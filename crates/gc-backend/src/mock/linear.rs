//! The mock's Linear: a project's issues.

use std::future::Future;

use gc_domain::action::Context;
use gc_domain::id::ProjectId;
use gc_domain::signal::{Subject, SubjectKind, Tone, Value};
use gc_domain::tab::Row;
use strum::{Display, VariantArray};

use crate::connector::{Change, Connector, Emit, NoActions, NoSignals, Outbox, Tab, Tabs, tab_id};

/// The table the mock Linear adds to project rooms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, VariantArray)]
pub enum LinearTab {
    /// The project's issues.
    #[strum(serialize = "issues")]
    Issues,
}

impl Tabs for LinearTab {
    fn spec(self) -> Tab {
        match self {
            LinearTab::Issues => Tab::new(
                "Linear",
                SubjectKind::Project,
                &["issue", "title", "state", "assignee"],
            )
            .keys("g l"),
        }
    }
}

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
    type Tab = LinearTab;

    fn name(&self) -> &str {
        "linear"
    }

    async fn invoke(&mut self, action: NoActions, _context: Context, _out: &Outbox) {
        match action {}
    }

    fn watch(&mut self, out: Outbox) -> impl Future<Output = ()> + Send + 'static {
        let tab = tab_id(self, LinearTab::Issues);
        let tables: Vec<Emit> = self
            .projects
            .iter()
            .map(|project| {
                Emit::Change(Change::Table {
                    subject: Subject::Project(project.clone()),
                    tab: tab.clone(),
                    rows: issues(project),
                })
            })
            .collect();
        async move {
            for emit in tables {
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
