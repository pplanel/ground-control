//! The mock's connectors: who replies in the chat and when, CI re-runs,
//! the mesh's own reports, routing, and how what they emit is stamped.
//!
//! Connectors run as tasks, so these tests run on a tokio runtime with
//! time paused: waits are skipped, and every step is recorded at the
//! exact moment it happens.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gc_backend::claude::peers::{Listing, Session};
use gc_backend::connector::{
    Change, Emit, Outbox, Plugged, Stamper, Timed, describe, describe_chat, spawn, spawn_agents,
    spawn_chat,
};
use gc_backend::domain::action::{Context, Icon};
use gc_backend::domain::card::{CardSpec, Source as CardSource, View};
use gc_backend::domain::command::Command;
use gc_backend::domain::event::DomainEvent;
use gc_backend::domain::id::{ActionId, MemberId, MessageId, PageId, ProjectId};
use gc_backend::domain::member::Presence;
use gc_backend::domain::message::{About, Content, Decision};
use gc_backend::domain::page::{Block, PageContent};
use gc_backend::domain::room::DirectId;
use gc_backend::domain::signal::{Subject, Value};
use gc_backend::mock::{GithubPage, MockGithub, MockLinear, MockMesh, PACE, Responder, fixtures};
use jiff::Timestamp;
use pretty_assertions::assert_eq;
use tokio::sync::mpsc::Receiver;
use tokio::time::Instant;

fn now() -> Timestamp {
    "2026-10-16T12:00:00Z".parse().unwrap()
}

fn responder() -> Responder {
    Responder::new(fixtures::me(), &fixtures::events(now()))
}

fn post(about: About, text: &str) -> Vec<Timed> {
    responder().answer(&about, text)
}

fn in_project(text: &str) -> Vec<Timed> {
    post(About::Project(ProjectId::new("ground-control")), text)
}

/// Who posted, in order.
fn authors(timeline: &[Timed]) -> Vec<String> {
    timeline
        .iter()
        .filter_map(|t| match &t.emit {
            Emit::Post { content, .. } | Emit::PostAt { content, .. } => {
                content.author().map(ToString::to_string)
            }
            Emit::Event(_) | Emit::Change(_) => None,
        })
        .collect()
}

/// What `emit` is, in a few words.
fn show(emit: Emit) -> String {
    match emit {
        Emit::Post { content, .. } | Emit::PostAt { content, .. } => match content {
            Content::Chat(chat) => format!("{}: {}", chat.from, chat.text),
            Content::Event(event) => format!("event: {}", event.text),
            other => format!("{other:?}"),
        },
        Emit::Change(Change::Presence { member, presence })
        | Emit::Event(DomainEvent::PresenceChanged {
            member, presence, ..
        }) => format!("{member} {presence:?}"),
        Emit::Change(Change::Signal {
            subject,
            signal,
            value,
        })
        | Emit::Event(DomainEvent::Signal {
            subject,
            signal,
            value,
            ..
        }) => {
            let about = match subject {
                Subject::Project(id) => id.to_string(),
                other => format!("{other:?}"),
            };
            let value = match value {
                Value::Status { text, .. } | Value::Text(text) => text,
                Value::Count(n) => n.to_string(),
            };
            format!("{about} {signal} {value}")
        }
        Emit::Change(Change::Page {
            subject,
            page,
            content,
        })
        | Emit::Event(DomainEvent::Page {
            subject,
            page,
            content,
            ..
        }) => format!("{subject:?} {page} {} rows", table_rows(&content)),
        Emit::Event(DomainEvent::Asked(q)) => format!("asks {}: {}", q.id, q.title),
        Emit::Event(DomainEvent::Answered { question }) => format!("answered {question}"),
        Emit::Event(DomainEvent::Snapshot(_)) => "snapshot".into(),
        Emit::Event(other) => format!("{other:?}"),
    }
}

/// How many rows the tables of `content`'s main region hold.
fn table_rows(content: &PageContent) -> usize {
    content
        .main
        .iter()
        .map(|block| match block {
            Block::Table { rows, .. } => rows.len(),
            _ => 0,
        })
        .sum()
}

/// Each step of a timeline as `delay what`.
fn steps(timeline: Vec<Timed>) -> Vec<String> {
    timeline
        .into_iter()
        .map(|t| format!("{}ms {}", t.after.as_millis(), show(t.emit)))
        .collect()
}

/// What arrives, as `delay what` from `start`, until nothing more comes
/// for a while.
async fn record(seen: &mut Receiver<Emit>, start: Instant) -> Vec<String> {
    let mut steps = Vec::new();
    while let Ok(Some(emit)) = tokio::time::timeout(Duration::from_secs(30), seen.recv()).await {
        steps.push(format!("{}ms {}", start.elapsed().as_millis(), show(emit)));
    }
    steps
}

/// What arrives within `window` of `start`, as `delay what`, for
/// connectors that never go quiet, such as the mesh.
async fn record_for(seen: &mut Receiver<Emit>, start: Instant, window: Duration) -> Vec<String> {
    let mut steps = Vec::new();
    while let Ok(Some(emit)) = tokio::time::timeout_at(start + window, seen.recv()).await {
        steps.push(format!("{}ms {}", start.elapsed().as_millis(), show(emit)));
    }
    steps
}

fn rerun(project: Option<&str>) -> Command {
    invoke("github.ci.rerun", project)
}

fn invoke(id: &str, project: Option<&str>) -> Command {
    Command::Invoke {
        action: ActionId::new(id),
        context: Context {
            project: project.map(ProjectId::new),
            args: String::new(),
            answers: Default::default(),
            member: None,
        },
    }
}

/// The mock GitHub plugged in, and what it sends.
fn github() -> (Plugged, Receiver<Emit>) {
    let (out, seen) = Outbox::channel(64);
    (spawn(MockGithub::default(), out), seen)
}

#[test]
fn with_no_mention_the_coordinator_replies() {
    assert_eq!(
        authors(&in_project("where are we?")),
        ["pedro", "coord-ground-control"]
    );
}

#[test]
fn mentioned_agents_of_the_project_reply_in_the_order_mentioned() {
    assert_eq!(
        authors(&in_project("@rooms and @liet: status?")),
        ["pedro", "rooms", "liet"]
    );
    assert_eq!(
        authors(&in_project("@coordinator plan the tabs")),
        ["pedro", "coord-ground-control"],
        "@coordinator names the project's"
    );
}

#[test]
fn a_mention_outside_the_project_falls_back_to_the_coordinator() {
    assert_eq!(
        authors(&in_project("@duncan @ana @nobody hi")),
        ["pedro", "coord-ground-control"],
        "Duncan isn't in ground-control, Ana is a person"
    );
}

#[test]
fn people_never_reply() {
    let ana = About::Direct(DirectId::between(fixtures::me(), MemberId::new("ana")));
    assert_eq!(authors(&post(ana, "sure, looking now")), ["pedro"]);
}

#[test]
fn an_agent_replies_in_a_direct_conversation() {
    let liet = About::Direct(DirectId::between(fixtures::me(), MemberId::new("liet")));
    assert_eq!(authors(&post(liet, "free?")), ["pedro", "liet"]);
}

#[test]
fn the_timeline_works_then_replies_then_goes_back() {
    assert_eq!(
        steps(in_project("where are we?")),
        [
            "0ms pedro: where are we?",
            "300ms coord-ground-control Working",
            "1500ms coord-ground-control: On it: \"where are we?\". I'll dispatch someone and report back here.",
            &format!("1500ms coord-ground-control {:?}", Presence::Idle),
        ]
    );
}

#[test]
fn long_messages_are_quoted_short_and_without_mentions() {
    let text = "@liet please go through every snapshot in gc-app and check the widths";
    assert_eq!(
        steps(in_project(text))[2],
        "1500ms liet: Looking at \"please go through every snapshot in…\" now."
    );
}

#[tokio::test(start_paused = true)]
async fn the_chat_plays_its_timeline_when_a_post_arrives() {
    let (out, mut seen) = Outbox::channel(64);
    let chat = spawn_chat(responder(), out);
    let start = Instant::now();
    chat.send(Command::Post {
        about: About::Project(ProjectId::new("ground-control")),
        text: "@rooms @liet go".into(),
    });
    let replies: Vec<String> = record(&mut seen, start)
        .await
        .into_iter()
        .filter(|s| s.contains(": "))
        .collect();
    assert_eq!(
        replies,
        [
            "0ms pedro: @rooms @liet go",
            "1500ms rooms: Looking at \"go\" now.",
            "2400ms liet: Starting on \"go\"; I'll post when there's something to see.",
        ],
        "staggered replies"
    );
}

#[tokio::test(start_paused = true)]
async fn github_reruns_ci_and_reports_it_in_the_project() {
    let (github, mut seen) = github();
    let start = Instant::now();
    github.send(rerun(Some("claude-mesh")));
    assert_eq!(
        record(&mut seen, start).await,
        [
            "0ms claude-mesh github.ci running",
            "0ms event: #39 re-run started",
            "4000ms claude-mesh github.ci passing",
            "4000ms event: #39 cargo test passed",
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_run_in_progress_doesnt_hold_up_the_next_command() {
    let (github, mut seen) = github();
    let start = Instant::now();
    github.send(rerun(Some("claude-mesh")));
    github.send(rerun(Some("airshell")));
    let started: Vec<String> = record(&mut seen, start)
        .await
        .into_iter()
        .filter(|s| s.contains("started"))
        .collect();
    assert_eq!(
        started,
        [
            "0ms event: #39 re-run started",
            "0ms event: #40 re-run started"
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn connectors_ignore_what_isnt_theirs() {
    let (github, mut seen) = github();
    for id in [
        "linear.ci.rerun",
        "github.ci.nope",
        "githubx.ci.rerun",
        "github",
    ] {
        github.send(invoke(id, Some("airshell")));
    }
    github.send(rerun(None));
    github.send(Command::Post {
        about: About::Project(ProjectId::new("airshell")),
        text: "posts are the chat's".into(),
    });
    assert_eq!(
        record(&mut seen, Instant::now()).await,
        Vec::<String>::new()
    );
}

#[tokio::test(start_paused = true)]
async fn the_mesh_reports_the_world_then_agents_come_and_go_on_their_own() {
    let (out, mut seen) = Outbox::channel(64);
    let _mesh = spawn(MockMesh::new(fixtures::world(now())), out);
    let start = Instant::now();
    let mut steps = Vec::new();
    for _ in 0..3 {
        let emit = seen.recv().await.expect("the mesh keeps going");
        steps.push(format!("{}s {}", start.elapsed().as_secs(), show(emit)));
    }
    let pace = PACE.as_secs();
    assert_eq!(
        steps,
        [
            "0s snapshot".to_string(),
            format!("{pace}s liet Idle"),
            format!("{}s duncan Idle", 2 * pace),
        ]
    );
}

#[test]
fn a_plug_describes_actions_signals_and_capabilities() {
    let github = describe(&MockGithub::default());
    let ids: Vec<String> = github.actions.iter().map(|s| s.id.to_string()).collect();
    assert_eq!(
        ids,
        [
            "github.ci.rerun",
            "github.workflow.run",
            "github.repo.browse"
        ]
    );
    assert_eq!(github.actions[0].command.as_deref(), Some("gh rerun"));
    let primary: Vec<&str> = github
        .actions
        .iter()
        .filter(|a| a.primary)
        .map(|a| a.summary.as_str())
        .collect();
    assert_eq!(primary, ["re-run CI"], "one main action");
    assert_eq!(github.actions[0].icon, Some(Icon::Rerun));
    assert_eq!(github.actions[0].keys.as_deref(), Some("g a r"));
    let form = github.actions[1].form.as_ref().expect("run asks first");
    let fields: Vec<&str> = form.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(fields, ["workflow", "branch", "dry_run"]);
    assert!(!github.capabilities.chat);
    let signals: Vec<_> = github
        .signals
        .iter()
        .map(|s| (s.id.to_string(), s.label.as_str(), s.on_card))
        .collect();
    assert_eq!(signals, [("github.ci".to_string(), "ci", true)]);

    let chat = describe_chat(&responder());
    assert!(chat.actions.is_empty(), "the chat offers no actions");
    assert!(chat.signals.is_empty(), "and keeps no signals");
    assert!(chat.capabilities.chat);
}

#[tokio::test(start_paused = true)]
async fn one_stamper_numbers_every_connectors_posts_in_delivery_order() {
    let (out, mut seen) = Outbox::channel(64);
    let _mesh = spawn(MockMesh::new(fixtures::world(now())), out.clone());
    let chat = spawn_chat(responder(), out.clone());
    let github = spawn(MockGithub::default(), out);
    let mut stamper = Stamper::default();
    let snapshot = seen.recv().await.expect("the mesh reports first");
    stamper.stamp(snapshot, now());

    let post = Command::Post {
        about: About::Project(ProjectId::new("ground-control")),
        text: "@liet go".into(),
    };
    for command in [post, rerun(Some("ground-control"))] {
        chat.send(command.clone());
        github.send(command);
    }
    let mut ids = Vec::new();
    while ids.len() < 4 {
        let emit = seen.recv().await.expect("more to come");
        if let DomainEvent::Posted(message) = stamper.stamp(emit, now()) {
            ids.push(message.id);
        }
    }
    let last = fixtures::world(now())
        .all_messages()
        .map(|m| m.id.clone())
        .max();
    let first = last.expect("fixture messages").next();
    let expected: Vec<MessageId> = std::iter::successors(Some(first), |id| Some(id.next()))
        .take(4)
        .collect();
    assert_eq!(
        ids, expected,
        "after the snapshot's, no gaps, no collisions"
    );
}

#[test]
fn the_stamper_times_changes_as_delivered() {
    let mut stamper = Stamper::default();
    let change = Emit::Change(Change::Presence {
        member: MemberId::new("liet"),
        presence: Presence::Working,
    });
    assert_eq!(
        stamper.stamp(change, now()),
        DomainEvent::PresenceChanged {
            member: MemberId::new("liet"),
            presence: Presence::Working,
            at: now(),
        }
    );
}

#[test]
fn the_fixtures_fold_into_the_same_world_in_any_order() {
    let events = fixtures::events(now());
    let forward: gc_backend::domain::world::World = events.iter().cloned().collect();
    let backward: gc_backend::domain::world::World = events.iter().rev().cloned().collect();
    let (evens, odds): (Vec<_>, Vec<_>) = events
        .iter()
        .cloned()
        .enumerate()
        .partition(|(i, _)| i % 2 == 0);
    let interleaved: gc_backend::domain::world::World =
        odds.into_iter().chain(evens).map(|(_, e)| e).collect();
    assert_eq!(forward, backward);
    assert_eq!(forward, interleaved);
}

#[tokio::test(start_paused = true)]
async fn speed_plays_scripted_time_faster() {
    let (out, mut seen) = Outbox::channel(64);
    let github = spawn(MockGithub::default(), out.with_speed(4.0));
    let start = Instant::now();
    github.send(rerun(Some("claude-mesh")));
    let passed: Vec<String> = record(&mut seen, start)
        .await
        .into_iter()
        .filter(|s| s.contains("passed"))
        .collect();
    assert_eq!(
        passed,
        ["1000ms event: #39 cargo test passed"],
        "4 s at speed 4"
    );
}

#[tokio::test(start_paused = true)]
async fn the_mesh_passes_a_decision_on_and_the_agent_answers() {
    let world = fixtures::world(now());
    let rooms = world
        .pending(None)
        .find(|(_, r)| r.from == MemberId::new("rooms"))
        .map(|(_, r)| r.id.clone())
        .expect("rooms waits");
    let (out, mut seen) = Outbox::channel(64);
    let mesh = spawn_agents(MockMesh::new(world), out);
    let start = Instant::now();
    let resolve = |decision| Command::Resolve {
        permission: rooms.clone(),
        decision,
    };
    mesh.send(resolve(Decision::Deny));
    mesh.send(resolve(Decision::Approve));
    let steps: Vec<String> = record_for(&mut seen, start, Duration::from_secs(5))
        .await
        .into_iter()
        .filter(|s| s.contains("rooms") || s.contains("PermissionResolved"))
        .collect();
    assert_eq!(
        steps,
        [
            format!(
                "0ms PermissionResolved {{ permission: PermissionId({}), decision: Deny }}",
                rooms
            ),
            "600ms rooms Idle".to_string(),
            "600ms rooms: Understood, leaving it: Edit crates/gc-app/src/view.rs.".to_string(),
        ],
        "a second decision on the same request changes nothing"
    );
}

#[tokio::test(start_paused = true)]
async fn github_and_linear_report_their_pages_when_plugged() {
    let projects = || [ProjectId::new("claude-mesh"), ProjectId::new("airshell")];
    let (out, mut seen) = Outbox::channel(64);
    let _github = spawn(MockGithub::new(projects()), out.clone());
    let _linear = spawn(MockLinear::new(projects()), out);
    let pages: Vec<String> = record(&mut seen, Instant::now())
        .await
        .into_iter()
        .filter(|s| s.contains("claude-mesh"))
        .map(|s| s.split(' ').nth(2).unwrap_or_default().to_string())
        .collect();
    assert_eq!(
        pages,
        [
            "github.issues",
            "github.workflows",
            "github.environments",
            "github.secrets",
            "linear.issues"
        ]
    );
}

#[test]
fn secrets_show_names_and_dates_never_values() {
    let plug = describe(&MockGithub::default());
    let secrets = plug
        .pages
        .iter()
        .find(|p| p.id.to_string() == "github.secrets")
        .expect("a secrets page");
    assert_eq!(
        GithubPage::Secrets.columns(),
        ["secret", "scope", "updated"]
    );
    assert_eq!(secrets.keys.as_deref(), Some("g a s"));
}

#[test]
fn connectors_suggest_cards_over_their_pages() {
    let cards: Vec<CardSpec> = [
        describe(&MockGithub::default()),
        describe(&MockLinear::default()),
    ]
    .into_iter()
    .flat_map(|plug| plug.cards)
    .collect();
    assert_eq!(
        cards,
        [
            CardSpec::new(
                "Issues and PRs",
                CardSource::Page(PageId::new("github.issues")),
                View::Table
            )
            .limit(5),
            CardSpec::new(
                "Linear",
                CardSource::Page(PageId::new("linear.issues")),
                View::Table
            )
            .limit(5),
        ]
    );
}

#[test]
fn githubs_pages_declare_its_actions_beside_them() {
    let plug = describe(&MockGithub::default());
    let workflows = plug
        .pages
        .iter()
        .find(|p| p.id.to_string() == "github.workflows")
        .expect("a workflows page");
    assert_eq!(workflows.left, None);
    let right = workflows.right.as_ref().expect("a sidebar on the right");
    assert_eq!(
        right.blocks,
        [Block::Actions {
            title: Some("Actions".into()),
            actions: vec![
                ActionId::new("github.ci.rerun"),
                ActionId::new("github.workflow.run"),
                ActionId::new("github.repo.browse"),
            ],
        }]
    );
}

#[tokio::test(start_paused = true)]
async fn a_workflow_runs_with_the_forms_answers() {
    let (github, mut seen) = github();
    let start = Instant::now();
    let answers = [
        ("workflow", "release.yml"),
        ("branch", "dev"),
        ("dry_run", "true"),
    ]
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .into_iter()
    .collect();
    github.send(Command::Invoke {
        action: ActionId::new("github.workflow.run"),
        context: Context {
            project: Some(ProjectId::new("airshell")),
            args: String::new(),
            answers,
            member: None,
        },
    });
    assert_eq!(
        record(&mut seen, start).await,
        [
            "0ms event: #39 release.yml on dev started (dry run)",
            "4000ms event: #39 release.yml on dev passed (dry run)",
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_real_release_asks_to_deploy_and_the_answer_goes_back_to_github_only() {
    let (out, mut seen) = Outbox::channel(64);
    let github = spawn(MockGithub::default(), out.clone());
    let linear = spawn(MockLinear::default(), out);
    let start = Instant::now();
    let answers = [
        ("workflow", "release.yml"),
        ("branch", "main"),
        ("dry_run", "false"),
    ]
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .into_iter()
    .collect();
    github.send(Command::Invoke {
        action: ActionId::new("github.workflow.run"),
        context: Context {
            project: Some(ProjectId::new("airshell")),
            args: String::new(),
            answers,
            member: None,
        },
    });
    let asked: Vec<String> = record(&mut seen, start)
        .await
        .into_iter()
        .filter(|s| s.contains("asks"))
        .collect();
    assert_eq!(
        asked,
        ["4000ms asks github.deploy-39-airshell: Deploy airshell #39 to production?"]
    );
    let answer = Command::Answer {
        question: gc_backend::domain::id::QuestionId::new("github.deploy-39-airshell"),
        connector: "github".into(),
        answers: [("deploy", "now"), ("note", "ship it")]
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .into_iter()
            .collect(),
    };
    linear.send(answer.clone());
    github.send(answer);
    let start = Instant::now();
    assert_eq!(
        record(&mut seen, start).await,
        [
            "0ms answered github.deploy-39-airshell",
            "0ms event: #39 deployed to production: ship it",
        ],
        "linear ignores what github asked"
    );
}

#[tokio::test(start_paused = true)]
async fn claude_sessions_post_what_was_said_once_and_follow_new_lines() {
    use gc_backend::claude::{ClaudeSessions, transcripts};
    use std::io::Write as _;

    let root = std::env::temp_dir().join(format!("gc-claude-{}", std::process::id()));
    let project_path = root.join("src/airshell");
    let dir = transcripts(&root.join("config"), &project_path);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("session.jsonl");
    let line = |uuid: &str, kind: &str, text: &str| {
        format!(
            r#"{{"type":"{kind}","uuid":"{uuid}","timestamp":"2026-10-16T10:00:00Z","message":{{"content":"{text}"}}}}"#
        )
    };
    std::fs::write(
        &file,
        [
            line("a", "user", "run the tests"),
            line("b", "assistant", "on it"),
        ]
        .join("\n")
            + "\n",
    )
    .unwrap();

    // Only a running session is followed: as `claude agents` lists it.
    let running = Arc::new(Mutex::new(vec![Session {
        pid: 1,
        cwd: project_path.clone(),
        kind: "interactive".into(),
        session: "session".into(),
        name: None,
    }]));
    let sessions = ClaudeSessions::new(
        root.join("config"),
        [(ProjectId::new("airshell"), project_path)],
        fixtures::me(),
        (
            "thufir",
            "Thufir",
            gc_backend::domain::id::HostId::new("imperium"),
        ),
    )
    .with_listing(Listing::Given(running.clone()));
    let (out, mut seen) = Outbox::channel(64);
    let _claude = spawn(sessions, out);
    let first = record_for(&mut seen, Instant::now(), Duration::from_secs(1)).await;
    assert_eq!(first.len(), 4, "{first:?}");
    // The session is its own member, with the id a peer gives it; without
    // a name or title it takes the configured agent's, as a guess.
    assert!(
        first[0].contains("MemberInferred") && first[0].contains("Thufir"),
        "{first:?}"
    );
    assert!(first[1].contains("Joined"));
    assert_eq!(
        &first[2..],
        ["0ms pedro: run the tests", "0ms claude-session: on it"]
    );

    let mut append = std::fs::OpenOptions::new()
        .append(true)
        .open(&file)
        .unwrap();
    writeln!(append, "{}", line("c", "assistant", "all green")).unwrap();
    let start = Instant::now();
    let next = record_for(&mut seen, start, Duration::from_secs(12)).await;
    assert_eq!(next.len(), 1, "only the new line: {next:?}");
    assert!(
        next[0].ends_with("claude-session: all green"),
        "at the next look"
    );

    // Named (`claude --name liet`), the session is shown by its name.
    writeln!(
        append,
        r#"{{"type":"custom-title","customTitle":"liet","sessionId":"session"}}"#
    )
    .unwrap();
    writeln!(append, "{}", line("d", "assistant", "here")).unwrap();
    let named = record_for(&mut seen, Instant::now(), Duration::from_secs(12)).await;
    assert!(
        named
            .iter()
            .any(|e| e.contains("MemberUpserted") && e.contains("liet")),
        "{named:?}"
    );
    assert!(named.iter().any(|e| e.ends_with("claude-session: here")));

    // Ended, it leaves, though its transcript stays.
    running.lock().unwrap().clear();
    let ended = record_for(&mut seen, Instant::now(), Duration::from_secs(6)).await;
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert!(ended[0].ends_with("claude-session Gone"), "{ended:?}");
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test(start_paused = true)]
async fn a_dead_sessions_transcript_makes_no_member() {
    use gc_backend::claude::{ClaudeSessions, transcripts};

    let root = std::env::temp_dir().join(format!("gc-claude-dead-{}", std::process::id()));
    let project_path = root.join("src/airshell");
    let dir = transcripts(&root.join("config"), &project_path);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("old.jsonl"),
        r#"{"type":"assistant","uuid":"a","timestamp":"2026-10-16T10:00:00Z","message":{"content":"long ago"}}"#,
    )
    .unwrap();
    let sessions = ClaudeSessions::new(
        root.join("config"),
        [(ProjectId::new("airshell"), project_path)],
        fixtures::me(),
        (
            "claude",
            "Claude",
            gc_backend::domain::id::HostId::new("arrakis"),
        ),
    )
    .with_listing(Listing::Given(Arc::default()));
    let (out, mut seen) = Outbox::channel(64);
    let _claude = spawn(sessions, out);
    let got = record_for(&mut seen, Instant::now(), Duration::from_secs(12)).await;
    assert!(got.is_empty(), "{got:?}");
    std::fs::remove_dir_all(&root).ok();
}

#[tokio::test(start_paused = true)]
async fn hook_sessions_appear_while_alive_and_leave_when_they_end() {
    use gc_backend::hooks::{AgentHooks, Session};

    let dir = std::env::temp_dir().join(format!("gc-agents-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, pid: u32| {
        let session = Session {
            id: name.into(),
            agent: "agy".into(),
            cwd: std::env::temp_dir(),
            transcript: None,
            status: "working".into(),
            waiting_for: None,
            tool: None,
            pid,
            at: now(),
            mode: None,
            started: None,
            subagents: Vec::new(),
        };
        let path = dir.join(format!("agy-{name}.json"));
        std::fs::write(&path, serde_json::to_string(&session).unwrap()).unwrap();
        path
    };
    let live = write("live", std::process::id());
    write("dead", 999_999);
    let hooks = AgentHooks::new(
        &dir,
        gc_backend::domain::id::HostId::new("arrakis"),
        Vec::<ProjectId>::new(),
    );
    let (out, mut seen) = Outbox::channel(64);
    let _agents = spawn(hooks, out);
    let first = record_for(&mut seen, Instant::now(), Duration::from_secs(1)).await;
    assert_eq!(first.len(), 2, "only the live session: {first:?}");
    // The hooks know a session's agent and folder, not its name: a guess.
    assert!(first[0].contains("MemberInferred") && first[0].contains("agy-live"));
    // And its runtime, as far as hooks tell.
    assert!(first[1].contains("RuntimeChanged") && first[1].contains("Partial"));

    std::fs::remove_file(&live).unwrap();
    let after = record_for(&mut seen, Instant::now(), Duration::from_secs(6)).await;
    assert_eq!(after.len(), 1, "gone once: {after:?}");
    assert!(after[0].ends_with("agy-live Gone"), "{after:?}");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn a_hook_asks_over_the_socket_and_gets_the_decision() {
    use gc_backend::connector::spawn_agents;
    use gc_backend::permissions::{AgentPermissions, Reply, ask, request_from_hook};

    let socket = std::env::temp_dir().join(format!("gc-perm-{}.sock", std::process::id()));
    let (out, mut seen) = Outbox::channel(64);
    let permissions = spawn_agents(
        AgentPermissions::new(
            &socket,
            gc_backend::domain::id::HostId::new("arrakis"),
            Vec::<ProjectId>::new(),
        ),
        out,
    );
    // Give the listener a moment to bind.
    for _ in 0..50 {
        if socket.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let request = request_from_hook(
        "claude",
        r#"{"session_id":"abc","cwd":"/tmp","tool_name":"Bash","tool_input":{"command":"cargo test"}}"#,
    )
    .unwrap();
    let path = socket.clone();
    let hook = tokio::task::spawn_blocking(move || ask(&path, &request, Duration::from_secs(5)));

    let posted = seen.recv().await.expect("the request is posted");
    let Emit::Post {
        content: Content::Permission(card),
        ..
    } = posted
    else {
        panic!("expected a permission card, got {posted:?}");
    };
    assert_eq!(
        (card.tool.as_str(), card.summary.as_str()),
        ("Bash", "cargo test")
    );
    assert_eq!(card.from, MemberId::new("claude-abc"));

    permissions.send(Command::Resolve {
        permission: card.id.clone(),
        decision: Decision::Approve,
    });
    assert_eq!(
        hook.await.unwrap(),
        Some(Reply::Allow),
        "the hook hears the decision"
    );
    let resolved = seen.recv().await.expect("and the world hears it");
    assert!(matches!(
        resolved,
        Emit::Event(DomainEvent::PermissionResolved { .. })
    ));
    std::fs::remove_file(&socket).ok();
}

#[tokio::test]
async fn a_hook_that_gives_up_withdraws_its_request() {
    use gc_backend::connector::spawn_agents;
    use gc_backend::permissions::{AgentPermissions, ask, request_from_hook};

    let socket = std::env::temp_dir().join(format!("gc-perm2-{}.sock", std::process::id()));
    let (out, mut seen) = Outbox::channel(64);
    let _permissions = spawn_agents(
        AgentPermissions::new(
            &socket,
            gc_backend::domain::id::HostId::new("arrakis"),
            Vec::<ProjectId>::new(),
        ),
        out,
    );
    for _ in 0..50 {
        if socket.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let request = request_from_hook(
        "claude",
        r#"{"session_id":"abc","cwd":"/tmp","tool_name":"Bash","tool_input":{"command":"ls"}}"#,
    )
    .unwrap();
    let path = socket.clone();
    let hook =
        tokio::task::spawn_blocking(move || ask(&path, &request, Duration::from_millis(300)));
    let _posted = seen.recv().await.expect("posted");
    assert_eq!(
        hook.await.unwrap(),
        None,
        "no answer in time: the agent asks elsewhere"
    );
    let withdrawn = seen.recv().await.expect("withdrawn");
    assert!(
        matches!(
            withdrawn,
            Emit::Event(DomainEvent::PermissionWithdrawn { .. })
        ),
        "{withdrawn:?}"
    );
    std::fs::remove_file(&socket).ok();
}
