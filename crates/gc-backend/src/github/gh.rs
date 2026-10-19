//! GitHub for real, through the `gh` command line.
//!
//! Each project is the repository of the same name under one owner
//! (`pplanel/claude-mesh`). When plugged, and then every few minutes, the
//! connector reads each repository's open issues and pull requests, its
//! latest workflow runs (the newest sets the CI signal), its environments
//! and its secrets' names: `gh secret list` gives names and dates only,
//! so no secret value ever passes through here. A repository `gh` can't
//! read (one that doesn't exist, say) is logged and skipped.
//!
//! Its actions change things on GitHub: re-running CI runs `gh run
//! rerun`, and running a workflow runs `gh workflow run` (a dry run only
//! says what it would do). Opening the repository in the browser runs
//! `gh browse`, on the machine Ground Control runs on.

use std::future::Future;
use std::time::Duration;

use gc_domain::action::Context;
use gc_domain::id::ProjectId;
use gc_domain::message::{About, Content, Event, Level, Source};
use gc_domain::page::{PageContent, Row};
use gc_domain::signal::{Subject, Tone, Value};
use jiff::Timestamp;
use serde::Deserialize;
use strum::VariantArray;

use super::{CiState, Github, GithubPage, GithubSignal};
use crate::connector::{Change, Connector, Emit, Outbox, page_id, signal_id};

/// How often the repositories are read again.
const REFRESH: Duration = Duration::from_secs(120);
/// How many runs are read per repository.
const RUNS: &str = "30";

/// GitHub through `gh`, logged in as whoever `gh auth` says.
#[derive(Debug, Clone)]
pub struct GhGithub {
    owner: String,
    projects: Vec<ProjectId>,
}

impl GhGithub {
    /// GitHub for `projects`, each the repository of the same name under
    /// `owner`.
    pub fn new(owner: impl Into<String>, projects: impl IntoIterator<Item = ProjectId>) -> Self {
        Self {
            owner: owner.into(),
            projects: projects.into_iter().collect(),
        }
    }

    fn repo(&self, project: &ProjectId) -> String {
        format!("{}/{project}", self.owner)
    }
}

/// Runs `gh` with `args`, returning what it prints, or why it failed.
async fn gh(args: &[&str]) -> Result<String, String> {
    let output = tokio::process::Command::new("gh")
        .args(args)
        .output()
        .await
        .map_err(|err| format!("gh didn't run: {err}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

/// An issue or a pull request, as `gh` lists it.
#[derive(Debug, Deserialize)]
struct Item {
    number: u64,
    title: String,
}

/// A workflow run, as `gh run list` gives it.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    workflow_name: String,
    status: String,
    conclusion: String,
    head_branch: String,
    created_at: Timestamp,
}

impl Run {
    fn state(&self) -> CiState {
        match (self.status.as_str(), self.conclusion.as_str()) {
            ("completed", "success" | "skipped" | "neutral") => CiState::Passing,
            ("completed", _) => CiState::Failing,
            ("queued" | "in_progress" | "waiting" | "pending" | "requested", _) => CiState::Running,
            _ => CiState::Unknown,
        }
    }
}

/// An environment, from the REST API.
#[derive(Debug, Deserialize)]
struct Environment {
    name: String,
    html_url: String,
}

/// A secret's name and when it changed: all `gh` gives, by design.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Secret {
    name: String,
    updated_at: Timestamp,
}

/// How long ago `then` was, as the feed says it: `now`, `5m ago`, `3d ago`.
fn ago(now: Timestamp, then: Timestamp) -> String {
    let secs = now.duration_since(then).as_secs().max(0);
    match secs {
        0..60 => "now".into(),
        60..3600 => format!("{}m ago", secs / 60),
        3600..86_400 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

fn text(s: &str) -> Value {
    Value::Text(s.into())
}

/// The Issues page's rows: open pull requests, then open issues.
fn issue_rows(issues: &str, pulls: &str) -> Result<Vec<Row>, serde_json::Error> {
    let issues: Vec<Item> = serde_json::from_str(issues)?;
    let pulls: Vec<Item> = serde_json::from_str(pulls)?;
    let open = || Value::Status {
        tone: Tone::Good,
        text: "open".into(),
    };
    let rows = pulls
        .iter()
        .map(|p| (p, "pull request"))
        .chain(issues.iter().map(|i| (i, "issue")))
        .map(|(item, kind)| {
            vec![
                text(&format!("#{}", item.number)),
                text(&item.title),
                text(kind),
                open(),
            ]
        })
        .collect();
    Ok(rows)
}

/// The Workflows page's rows, the latest run of each workflow, and the CI state:
/// the newest run's.
fn workflow_rows(runs: &str, now: Timestamp) -> Result<(Vec<Row>, CiState), serde_json::Error> {
    let mut runs: Vec<Run> = serde_json::from_str(runs)?;
    runs.sort_by_key(|r| std::cmp::Reverse(r.created_at));
    let ci = runs.first().map_or(CiState::Unknown, Run::state);
    let mut seen = Vec::new();
    let rows = runs
        .iter()
        .filter(|r| {
            let first = !seen.contains(&r.workflow_name);
            seen.push(r.workflow_name.clone());
            first
        })
        .map(|r| {
            vec![
                text(&r.workflow_name),
                r.state().value(),
                text(&r.head_branch),
                text(&ago(now, r.created_at)),
            ]
        })
        .collect();
    Ok((rows, ci))
}

/// The Environments page's rows.
fn environment_rows(environments: &str) -> Result<Vec<Row>, serde_json::Error> {
    let environments: Vec<Environment> = serde_json::from_str(environments)?;
    Ok(environments
        .iter()
        .map(|e| vec![text(&e.name), text(&e.html_url), CiState::Unknown.value()])
        .collect())
}

/// The Secrets page's rows: names and dates only.
fn secret_rows(secrets: &str, now: Timestamp) -> Result<Vec<Row>, serde_json::Error> {
    let secrets: Vec<Secret> = serde_json::from_str(secrets)?;
    Ok(secrets
        .iter()
        .map(|s| {
            vec![
                text(&s.name),
                text("repository"),
                text(&ago(now, s.updated_at)),
            ]
        })
        .collect())
}

/// Says which of `gh`'s answers didn't parse.
fn bad(what: &'static str) -> impl Fn(serde_json::Error) -> String {
    move |err| format!("{what}: {err}")
}

/// Everything about one repository, read with `gh`.
struct Read {
    tables: Vec<(GithubPage, Vec<Row>)>,
    ci: CiState,
}

async fn read(repo: &str) -> Result<Read, String> {
    let now = Timestamp::now();
    let fields = "number,title";
    let issues = gh(&["issue", "list", "-R", repo, "--json", fields]).await?;
    let pulls = gh(&["pr", "list", "-R", repo, "--json", fields]).await?;
    let run_fields = "workflowName,status,conclusion,headBranch,createdAt";
    let runs = gh(&["run", "list", "-R", repo, "-L", RUNS, "--json", run_fields]).await?;
    let environments = gh(&[
        "api",
        &format!("repos/{repo}/environments"),
        "--jq",
        "[.environments[] | {name, html_url}]",
    ])
    .await
    .unwrap_or_else(|_| "[]".into());
    let secrets = gh(&["secret", "list", "-R", repo, "--json", "name,updatedAt"])
        .await
        .unwrap_or_else(|_| "[]".into());
    let (workflows, ci) = workflow_rows(&runs, now).map_err(bad("runs"))?;
    Ok(Read {
        tables: vec![
            (
                GithubPage::Issues,
                issue_rows(&issues, &pulls).map_err(bad("issues"))?,
            ),
            (GithubPage::Workflows, workflows),
            (
                GithubPage::Environments,
                environment_rows(&environments).map_err(bad("environments"))?,
            ),
            (
                GithubPage::Secrets,
                secret_rows(&secrets, now).map_err(bad("secrets"))?,
            ),
        ],
        ci,
    })
}

impl Connector for GhGithub {
    type Action = Github;
    type Signal = GithubSignal;
    type Page = GithubPage;

    fn name(&self) -> &str {
        "github"
    }

    fn title(&self) -> String {
        "GitHub".into()
    }

    /// Reads every repository now, then again every few minutes.
    fn watch(&mut self, out: Outbox) -> impl Future<Output = ()> + Send + 'static {
        let repos: Vec<(ProjectId, String)> = self
            .projects
            .iter()
            .map(|p| (p.clone(), self.repo(p)))
            .collect();
        let ci = signal_id(self, GithubSignal::Ci);
        let pages: Vec<_> = GithubPage::VARIANTS
            .iter()
            .map(|&page| (page, page_id(self, page)))
            .collect();
        async move {
            loop {
                for (project, repo) in &repos {
                    let subject = Subject::Project(project.clone());
                    match read(repo).await {
                        Ok(read) => {
                            for (page, rows) in read.tables {
                                let Some((_, id)) = pages.iter().find(|(p, _)| *p == page) else {
                                    continue;
                                };
                                out.emit(Emit::Change(Change::Page {
                                    subject: subject.clone(),
                                    page: id.clone(),
                                    content: PageContent::table(page.columns(), rows),
                                }))
                                .await;
                            }
                            out.emit(Emit::Change(Change::Signal {
                                subject,
                                signal: ci.clone(),
                                value: read.ci.value(),
                            }))
                            .await;
                        }
                        Err(why) => tracing::warn!(%repo, %why, "github: can't read"),
                    }
                }
                tokio::time::sleep(REFRESH).await;
            }
        }
    }

    async fn invoke(&mut self, action: Github, context: Context, out: &Outbox) {
        let Some(project) = context.project.clone() else {
            return;
        };
        let repo = self.repo(&project);
        let said = match action {
            Github::RerunCi => rerun(&repo).await,
            Github::RunWorkflow => run_workflow(&repo, &context).await,
            Github::Browse => gh(&["browse", "-R", &repo])
                .await
                .map(|_| format!("{repo} opened in the browser")),
        };
        let (text, level) = match said {
            Ok(text) => (text, Level::Info),
            Err(why) => (format!("github: {why}"), Level::Alert),
        };
        out.emit(Emit::Post {
            about: About::Project(project),
            content: Content::Event(Event {
                source: Source::Ci,
                text,
                level,
            }),
        })
        .await;
    }
}

/// Re-runs the newest run's failed jobs, or all of it if none failed.
async fn rerun(repo: &str) -> Result<String, String> {
    let runs = gh(&["run", "list", "-R", repo, "-L", "1", "--json", "databaseId"]).await?;
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Id {
        database_id: u64,
    }
    let ids: Vec<Id> = serde_json::from_str(&runs).map_err(|e| e.to_string())?;
    let id = ids
        .first()
        .ok_or("no runs to re-run")?
        .database_id
        .to_string();
    gh(&["run", "rerun", &id, "-R", repo]).await?;
    Ok(format!("re-run of run {id} requested"))
}

/// Runs the workflow the form chose on its branch; a dry run only says
/// what it would do.
async fn run_workflow(repo: &str, context: &Context) -> Result<String, String> {
    let answer = |name: &str, or: &str| {
        context
            .answers
            .get(name)
            .cloned()
            .unwrap_or_else(|| or.into())
    };
    let workflow = answer("workflow", "ci.yml");
    let branch = answer("branch", "main");
    if answer("dry_run", "true") == "true" {
        return Ok(format!("dry run: would run {workflow} on {branch}"));
    }
    gh(&["workflow", "run", &workflow, "--ref", &branch, "-R", repo]).await?;
    Ok(format!("{workflow} on {branch} requested"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Timestamp {
        "2026-10-16T12:00:00Z".parse().unwrap()
    }

    fn texts(rows: &[Row]) -> Vec<Vec<String>> {
        rows.iter()
            .map(|row| {
                row.iter()
                    .map(|v| match v {
                        Value::Text(t) | Value::Status { text: t, .. } => t.clone(),
                        Value::Count(n) => n.to_string(),
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn pull_requests_come_before_issues() {
        let rows = issue_rows(
            r#"[{"number":1,"state":"OPEN","title":"serve on 7480"}]"#,
            r#"[{"number":4,"state":"OPEN","title":"room screen"}]"#,
        )
        .unwrap();
        assert_eq!(
            texts(&rows),
            [
                ["#4", "room screen", "pull request", "open"],
                ["#1", "serve on 7480", "issue", "open"],
            ]
        );
    }

    #[test]
    fn each_workflow_shows_its_latest_run_and_the_newest_sets_ci() {
        let runs = r#"[
            {"databaseId":3,"workflowName":"ci","status":"completed","conclusion":"failure","headBranch":"fix","createdAt":"2026-10-16T11:00:00Z"},
            {"databaseId":2,"workflowName":"cache","status":"completed","conclusion":"success","headBranch":"main","createdAt":"2026-10-15T12:00:00Z"},
            {"databaseId":1,"workflowName":"ci","status":"completed","conclusion":"success","headBranch":"main","createdAt":"2026-10-13T12:00:00Z"}
        ]"#;
        let (rows, ci) = workflow_rows(runs, now()).unwrap();
        assert_eq!(
            texts(&rows),
            [
                ["ci", "failing", "fix", "1h ago"],
                ["cache", "passing", "main", "1d ago"],
            ]
        );
        assert_eq!(ci, CiState::Failing);
        let running = r#"[{"databaseId":9,"workflowName":"ci","status":"in_progress","conclusion":"","headBranch":"main","createdAt":"2026-10-16T11:59:30Z"}]"#;
        assert_eq!(workflow_rows(running, now()).unwrap().1, CiState::Running);
        assert_eq!(workflow_rows("[]", now()).unwrap().1, CiState::Unknown);
    }

    #[test]
    fn secrets_are_names_and_dates() {
        let rows = secret_rows(
            r#"[{"name":"NIX_SIGNING_KEY","updatedAt":"2026-10-11T19:51:29Z"}]"#,
            now(),
        )
        .unwrap();
        assert_eq!(texts(&rows), [["NIX_SIGNING_KEY", "repository", "4d ago"]]);
    }

    #[test]
    fn environments_link_to_github() {
        let rows = environment_rows(
            r#"[{"name":"production","html_url":"https://github.com/o/r/deployments/production"}]"#,
        )
        .unwrap();
        assert_eq!(
            texts(&rows)[0][..2],
            [
                "production",
                "https://github.com/o/r/deployments/production"
            ]
        );
    }
}
