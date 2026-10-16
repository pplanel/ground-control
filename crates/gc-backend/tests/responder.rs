//! The mock's agents answering posts: who replies, when, and in what order.

use gc_backend::domain::command::Command;
use gc_backend::domain::event::DomainEvent;
use gc_backend::domain::id::{MemberId, ProjectId};
use gc_backend::domain::member::Presence;
use gc_backend::domain::message::{About, Content};
use gc_backend::domain::room::DirectId;
use gc_backend::domain::world::World;
use gc_backend::mock::{Responder, Timed, fixtures};
use jiff::{SignedDuration, Timestamp};
use pretty_assertions::assert_eq;

fn now() -> Timestamp {
    "2026-10-16T12:00:00Z".parse().unwrap()
}

fn mock() -> Responder {
    Responder::new(fixtures::me(), &fixtures::events(now()))
}

fn post(about: About, text: &str) -> Vec<Timed> {
    mock().handle(
        Command::Post {
            about,
            text: text.into(),
        },
        now(),
    )
}

fn in_project(text: &str) -> Vec<Timed> {
    post(About::Project(ProjectId::new("ground-control")), text)
}

/// Who posted, in order.
fn authors(timeline: &[Timed]) -> Vec<String> {
    timeline
        .iter()
        .filter_map(|t| match &t.event {
            DomainEvent::Posted(message) => message.content.author().map(ToString::to_string),
            _ => None,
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
    let timeline: Vec<(SignedDuration, String)> = in_project("@liet run the tests")
        .into_iter()
        .map(|t| {
            let what = match t.event {
                DomainEvent::Posted(m) => match m.content {
                    Content::Chat(chat) => format!("{}: {}", chat.from, chat.text),
                    other => format!("{other:?}"),
                },
                DomainEvent::PresenceChanged { member, presence } => {
                    format!("{member} {presence:?}")
                }
                other => format!("{other:?}"),
            };
            (t.after, what)
        })
        .collect();
    let ms = SignedDuration::from_millis;
    assert_eq!(
        timeline,
        [
            (ms(0), "pedro: @liet run the tests".to_string()),
            (ms(300), "liet Working".to_string()),
            (
                ms(1500),
                "liet: Looking at \"run the tests\" now.".to_string()
            ),
            (ms(1500), format!("liet {:?}", Presence::Working),),
        ],
        "Liet was already working in the fixtures, so she stays at it"
    );
}

#[test]
fn replies_are_stamped_when_they_happen_with_ids_after_the_fixtures() {
    let timeline = in_project("@rooms @liet go");
    let world: World = fixtures::events(now())
        .into_iter()
        .chain(timeline.into_iter().map(|t| t.event))
        .collect();
    let fixture_last = fixtures::world(now())
        .all_messages()
        .map(|m| m.id.clone())
        .max();
    let new: Vec<_> = world
        .all_messages()
        .filter(|m| Some(&m.id) > fixture_last.as_ref())
        .map(|m| (m.at, m.content.author().map(ToString::to_string)))
        .collect();
    let at = |ms| now() + SignedDuration::from_millis(ms);
    assert_eq!(
        new,
        [
            (at(0), Some("pedro".into())),
            (at(1500), Some("rooms".into())),
            (at(2400), Some("liet".into())),
        ]
    );
}

#[test]
fn long_messages_are_quoted_short_and_without_mentions() {
    let text = "@liet please go through every snapshot in gc-app and check the widths";
    let reply = in_project(text)
        .into_iter()
        .filter_map(|t| match t.event {
            DomainEvent::Posted(m) => Some(m.fallback_body()),
            _ => None,
        })
        .nth(1)
        .expect("a reply");
    assert_eq!(
        reply,
        "Looking at \"please go through every snapshot in…\" now."
    );
}
