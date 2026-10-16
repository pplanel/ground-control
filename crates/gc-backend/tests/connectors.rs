//! The mock's connectors: who replies in the chat and when, CI re-runs,
//! and how what they emit is stamped.

use gc_backend::connector::{AnyConnector, Connector, Emit, Stamper, Timed};
use gc_backend::domain::action::Context;
use gc_backend::domain::command::Command;
use gc_backend::domain::event::DomainEvent;
use gc_backend::domain::id::{ActionId, MemberId, MessageId, ProjectId};
use gc_backend::domain::member::Presence;
use gc_backend::domain::message::{About, Content};
use gc_backend::domain::room::DirectId;
use gc_backend::mock::{MockGithub, Responder, fixtures};
use jiff::{SignedDuration, Timestamp};
use pretty_assertions::assert_eq;

fn now() -> Timestamp {
    "2026-10-16T12:00:00Z".parse().unwrap()
}

fn post(about: About, text: &str) -> Vec<Timed> {
    let command = Command::Post {
        about,
        text: text.into(),
    };
    Responder::new(fixtures::me(), &fixtures::events(now())).handle(&command)
}

fn in_project(text: &str) -> Vec<Timed> {
    post(About::Project(ProjectId::new("ground-control")), text)
}

/// Who posted, in order.
fn authors(timeline: &[Timed]) -> Vec<String> {
    timeline
        .iter()
        .filter_map(|t| match &t.emit {
            Emit::Post { content, .. } => content.author().map(ToString::to_string),
            Emit::Event(_) => None,
        })
        .collect()
}

/// Each step as `delay what`, for reading whole timelines.
fn steps(timeline: Vec<Timed>) -> Vec<String> {
    timeline
        .into_iter()
        .map(|t| {
            let what = match t.emit {
                Emit::Post { content, .. } => match content {
                    Content::Chat(chat) => format!("{}: {}", chat.from, chat.text),
                    Content::Event(event) => format!("event: {}", event.text),
                    other => format!("{other:?}"),
                },
                Emit::Event(DomainEvent::PresenceChanged { member, presence }) => {
                    format!("{member} {presence:?}")
                }
                Emit::Event(DomainEvent::CiChanged { project, ci }) => {
                    format!("{project} ci {ci:?}")
                }
                Emit::Event(other) => format!("{other:?}"),
            };
            format!("{}ms {what}", t.after.as_millis())
        })
        .collect()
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
fn several_agents_reply_staggered() {
    let replies: Vec<_> = in_project("@rooms @liet go")
        .into_iter()
        .filter(|t| matches!(&t.emit, Emit::Post { content, .. } if content.author() != Some(&fixtures::me())))
        .map(|t| t.after)
        .collect();
    let ms = SignedDuration::from_millis;
    assert_eq!(replies, [ms(1500), ms(2400)]);
}

#[test]
fn long_messages_are_quoted_short_and_without_mentions() {
    let text = "@liet please go through every snapshot in gc-app and check the widths";
    assert_eq!(
        steps(in_project(text))[2],
        "1500ms liet: Looking at \"please go through every snapshot in…\" now."
    );
}

fn rerun(project: Option<&str>) -> Command {
    Command::Invoke {
        action: ActionId::new("github.ci.rerun"),
        context: Context {
            project: project.map(ProjectId::new),
            args: String::new(),
        },
    }
}

#[test]
fn github_reruns_ci_and_reports_it_in_the_project() {
    let mut github = MockGithub::default();
    assert_eq!(
        steps(github.handle(&rerun(Some("claude-mesh")))),
        [
            "0ms claude-mesh ci Running",
            "0ms event: #39 re-run started",
            "4000ms claude-mesh ci Passing",
            "4000ms event: #39 cargo test passed",
        ]
    );
    let again = steps(github.handle(&rerun(Some("airshell"))));
    assert_eq!(again[1], "0ms event: #40 re-run started", "runs count up");
}

#[test]
fn connectors_ignore_what_isnt_theirs() {
    let mut github = MockGithub::default();
    assert!(github.handle(&rerun(None)).is_empty(), "no project");
    let post = Command::Post {
        about: About::Project(ProjectId::new("airshell")),
        text: "hi".into(),
    };
    assert!(github.handle(&post).is_empty(), "posts are the chat's");
    let mut chat = Responder::new(fixtures::me(), &fixtures::events(now()));
    assert!(chat.handle(&rerun(Some("airshell"))).is_empty());
}

#[test]
fn one_stamper_numbers_every_connectors_posts_in_delivery_order() {
    let last = fixtures::world(now())
        .all_messages()
        .map(|m| m.id.clone())
        .max();
    let mut stamper = Stamper::after(last.clone());
    let chat = in_project("@liet go");
    let ci = MockGithub::default().handle(&rerun(Some("ground-control")));
    let mut delivered: Vec<Timed> = chat.into_iter().chain(ci).collect();
    delivered.sort_by_key(|t| t.after);
    let ids: Vec<MessageId> = delivered
        .into_iter()
        .filter_map(|t| match stamper.stamp(t.emit, now()) {
            DomainEvent::Posted(message) => Some(message.id),
            _ => None,
        })
        .collect();
    let first = last.expect("fixture messages").next();
    let expected: Vec<MessageId> = std::iter::successors(Some(first), |id| Some(id.next()))
        .take(ids.len())
        .collect();
    assert_eq!(ids, expected, "one sequence, no gaps, no collisions");
    assert_eq!(ids.len(), 4, "post, CI start, Liet's reply, CI result");
}

#[test]
fn actions_come_from_the_enum_with_the_connector_name_in_front() {
    let specs = MockGithub::default().actions();
    let ids: Vec<String> = specs.iter().map(|s| s.id.to_string()).collect();
    assert_eq!(ids, ["github.ci.rerun"]);
    assert_eq!(specs[0].command.as_deref(), Some("gh rerun"));
    assert_eq!(specs[0].keys.as_deref(), Some("g a r"));
    let chat = Responder::new(fixtures::me(), &fixtures::events(now()));
    assert!(chat.actions().is_empty(), "the chat offers none");
}

#[test]
fn ids_of_other_connectors_or_unknown_actions_are_ignored() {
    let invoke = |id: &str| Command::Invoke {
        action: ActionId::new(id),
        context: Context {
            project: Some(ProjectId::new("airshell")),
            args: String::new(),
        },
    };
    let mut github = MockGithub::default();
    for id in [
        "linear.ci.rerun",
        "github.ci.nope",
        "githubx.ci.rerun",
        "github",
    ] {
        assert!(github.handle(&invoke(id)).is_empty(), "{id}");
    }
    assert!(!github.handle(&invoke("github.ci.rerun")).is_empty());
}

#[test]
fn only_the_chat_connector_has_the_chat_capability() {
    assert!(MockGithub::default().chat().is_none());
    let mut chat = Responder::new(fixtures::me(), &fixtures::events(now()));
    assert!(chat.chat().is_some());
}
