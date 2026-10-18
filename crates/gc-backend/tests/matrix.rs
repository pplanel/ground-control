//! The Matrix connector against a pretend homeserver: rooms found or
//! made, agents' lines out as their own users, your lines in as your
//! posts.

use std::time::Duration;

use gc_backend::connector::{Emit, Outbox, Submission, spawn};
use gc_backend::matrix::{Config, Matrix, Relay};
use gc_domain::channel::Channel;
use gc_domain::command::Command;
use gc_domain::event::DomainEvent;
use gc_domain::id::{HostId, MemberId, MessageId, ProjectId};
use gc_domain::member::{Agent, AgentRole, Member, MemberKind, Presence, Provider, Tool};
use gc_domain::message::{About, Chat, Content, Message};
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use wiremock::matchers::{body_partial_json, method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

/// Not a real token: the tests never reach a real server.
const TOKEN: &str = "fake-as-token-for-tests";
const ROOM: &str = "!airshell:pplanel.dev";

fn project() -> ProjectId {
    ProjectId::new("airshell")
}

/// What a plugged connector hands back: its relay, what it emits, and
/// what it submits on your behalf.
type Plugged = (
    Relay,
    mpsc::Receiver<Emit>,
    mpsc::UnboundedReceiver<Submission>,
);

/// The connector on `server`, plugged.
fn plug(server: &MockServer) -> Plugged {
    let config = Config::new(
        &server.uri(),
        "pplanel.dev",
        TOKEN.into(),
        "@pplanel:pplanel.dev",
    )
    .unwrap();
    let (matrix, relay) = Matrix::new(config, vec![project()], MemberId::new("pedro"));
    let (submitted, submissions) = mpsc::unbounded_channel();
    let (out, emits) = Outbox::channel(16);
    spawn(matrix, out.with_submissions(submitted));
    (relay, emits, submissions)
}

/// A sync answer: `next_batch`, and `events` in the airshell room.
fn synced(next: &str, events: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "next_batch": next,
        "rooms": {"join": {ROOM: {"timeline": {"events": events}}}},
    }))
}

fn message(sender: &str, body: &str, id: &str) -> Value {
    json!({
        "type": "m.room.message",
        "sender": sender,
        "event_id": id,
        "origin_server_ts": 1_792_000_000_000_i64,
        "content": {"msgtype": "m.text", "body": body},
    })
}

/// The alias isn't there: the room has to be made.
async fn no_room_yet(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path_regex(
            r"^/_matrix/client/v3/directory/room/.*gc-airshell",
        ))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({
            "errcode": "M_NOT_FOUND",
            "error": "Room alias not found",
        })))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/_matrix/client/v3/createRoom"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"room_id": ROOM})))
        .mount(server)
        .await;
}

/// The sync: `first` once, then whatever comes after `s1`, then nothing
/// for a long time. Like continuwuity, it answers only a sync from the
/// appservice's device, which an appservice login makes.
async fn syncs(server: &MockServer, first: Value, then: Value) {
    Mock::given(method("POST"))
        .and(path("/_matrix/client/v3/login"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "user_id": "@ground-control:pplanel.dev",
            "access_token": "unused",
            "device_id": "ground-control",
        })))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/_matrix/client/v3/sync"))
        .and(query_param("device_id", "ground-control"))
        .and(query_param("since", "s2"))
        .respond_with(synced("s3", json!([])).set_delay(Duration::from_secs(3600)))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/_matrix/client/v3/sync"))
        .and(query_param("device_id", "ground-control"))
        .and(query_param("since", "s1"))
        .respond_with(synced("s2", then))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/_matrix/client/v3/sync"))
        .and(query_param("device_id", "ground-control"))
        .respond_with(synced("s1", first))
        .up_to_n_times(1)
        .mount(server)
        .await;
}

/// The requests the server has had, once `done` says they're enough.
async fn requests_until(server: &MockServer, done: impl Fn(&[Request]) -> bool) -> Vec<Request> {
    for _ in 0..200 {
        let seen = server.received_requests().await.unwrap_or_default();
        if done(&seen) {
            return seen;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!(
        "the server never had what was expected: {:#?}",
        server
            .received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .map(|r| format!("{} {}", r.method, r.url))
            .collect::<Vec<_>>()
    );
}

fn is(request: &Request, verb: &str, start: &str) -> bool {
    request.method.as_str() == verb && request.url.path().starts_with(start)
}

fn body(request: &Request) -> Value {
    serde_json::from_slice(&request.body).unwrap()
}

fn agent(id: &str) -> DomainEvent {
    DomainEvent::MemberUpserted {
        member: Member {
            id: MemberId::new(id),
            name: id.into(),
            kind: MemberKind::Agent(Agent {
                host: HostId::new("arrakis"),
                role: AgentRole::HostAgent,
                presence: Presence::Idle,
                provider: Some(Provider::Claude),
            }),
        },
        at: Timestamp::now(),
    }
}

fn posted(from: &str, text: &str, at: Timestamp) -> DomainEvent {
    DomainEvent::Posted(Message {
        id: MessageId::new(1u64),
        at,
        about: About::Project(project()),
        content: Content::Chat(Chat {
            from: MemberId::new(from),
            text: text.into(),
            mentions: vec![],
        }),
    })
}

#[tokio::test]
async fn a_missing_room_is_made_with_you_invited() {
    let server = MockServer::start().await;
    no_room_yet(&server).await;
    syncs(&server, json!([]), json!([])).await;
    let (_relay, _emits, _submissions) = plug(&server);

    let seen = requests_until(&server, |seen| {
        seen.iter().any(|r| is(r, "GET", "/_matrix/client/v3/sync"))
    })
    .await;
    let created = seen
        .iter()
        .find(|r| is(r, "POST", "/_matrix/client/v3/createRoom"))
        .expect("the room was made");
    let made = body(created);
    assert_eq!(made["room_alias_name"], "gc-airshell");
    assert_eq!(made["invite"], json!(["@pplanel:pplanel.dev"]));
    assert_eq!(made["preset"], "private_chat");
    // Every request is the appservice's, as its own user: continuwuity
    // refuses some endpoints to an appservice that doesn't say who.
    for request in &seen {
        assert_eq!(
            request.headers.get("authorization").unwrap(),
            &format!("Bearer {TOKEN}")
        );
        let query = request.url.query().unwrap_or("");
        assert!(
            query.contains("user_id=%40ground-control%3Applanel.dev"),
            "{} {query}",
            request.url.path()
        );
    }
}

#[tokio::test]
async fn a_room_already_there_is_joined_not_made_again() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path_regex(
            r"^/_matrix/client/v3/directory/room/.*gc-airshell",
        ))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"room_id": ROOM, "servers": ["pplanel.dev"]})),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"^/_matrix/client/v3/rooms/.*/join$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"room_id": ROOM})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/_matrix/client/v3/createRoom"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    syncs(&server, json!([]), json!([])).await;
    let (_relay, _emits, _submissions) = plug(&server);
    requests_until(&server, |seen| {
        seen.iter().any(|r| is(r, "GET", "/_matrix/client/v3/sync"))
    })
    .await;
    server.verify().await;
}

#[tokio::test]
async fn an_agents_line_goes_out_as_the_agents_own_user() {
    let server = MockServer::start().await;
    no_room_yet(&server).await;
    syncs(&server, json!([]), json!([])).await;
    Mock::given(method("POST"))
        .and(path("/_matrix/client/v3/register"))
        .and(body_partial_json(
            json!({"username": "liet", "type": "m.login.application_service"}),
        ))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"user_id": "@liet:pplanel.dev"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"/invite$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"/join$"))
        .and(query_param("user_id", "@liet:pplanel.dev"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"room_id": ROOM})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path_regex(r"/send/m\.room\.message/"))
        .and(query_param("user_id", "@liet:pplanel.dev"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"event_id": "$1"})))
        .mount(&server)
        .await;
    let (mut relay, _emits, _submissions) = plug(&server);

    let now = Timestamp::now();
    relay.observe(&agent("liet"));
    // Not agents' lines: yours, and an agent's from before (a transcript
    // read from the start).
    relay.observe(&posted("pedro", "from the bar", now));
    relay.observe(&posted(
        "liet",
        "said yesterday",
        now - SignedDuration::from_hours(24),
    ));
    relay.observe(&posted("liet", "tests pass", now));
    relay.observe(&posted("liet", "pushing **main**", now));

    let seen = requests_until(&server, |seen| {
        seen.iter()
            .filter(|r| is(r, "PUT", "/_matrix/client/v3/rooms/"))
            .count()
            == 2
    })
    .await;
    let sent: Vec<Value> = seen
        .iter()
        .filter(|r| is(r, "PUT", "/_matrix/client/v3/rooms/"))
        .map(body)
        .collect();
    assert_eq!(
        sent,
        [
            json!({"msgtype": "m.text", "body": "tests pass"}),
            // Markdown also goes out as the HTML it renders to.
            json!({
                "msgtype": "m.text",
                "body": "pushing **main**",
                "format": "org.matrix.custom.html",
                "formatted_body": "pushing <strong>main</strong>",
            }),
        ]
    );
    let invite = seen
        .iter()
        .find(|r| is(r, "POST", "/_matrix/client/v3/rooms/") && r.url.path().ends_with("/invite"))
        .unwrap();
    assert_eq!(body(invite), json!({"user_id": "@liet:pplanel.dev"}));
    // Each line its own transaction, so a retry can't double one.
    let txns: Vec<&str> = seen
        .iter()
        .filter(|r| is(r, "PUT", "/_matrix/client/v3/rooms/"))
        .map(|r| r.url.path().rsplit('/').next().unwrap())
        .collect();
    assert_ne!(txns[0], txns[1]);
    // Registered and joined once, for both lines.
    server.verify().await;
}

#[tokio::test]
async fn a_worker_gets_a_gc_user() {
    let server = MockServer::start().await;
    no_room_yet(&server).await;
    syncs(&server, json!([]), json!([])).await;
    Mock::given(method("POST"))
        .and(path("/_matrix/client/v3/register"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "errcode": "M_USER_IN_USE",
            "error": "taken",
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"/invite$"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({
            "errcode": "M_FORBIDDEN",
            "error": "already in the room",
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"/join$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"room_id": ROOM})))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path_regex(r"/send/m\.room\.message/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"event_id": "$1"})))
        .mount(&server)
        .await;
    let (mut relay, _emits, _submissions) = plug(&server);
    relay.observe(&agent("tail-fix"));
    relay.observe(&posted("tail-fix", "done", Timestamp::now()));

    let seen = requests_until(&server, |seen| {
        seen.iter()
            .any(|r| is(r, "PUT", "/_matrix/client/v3/rooms/"))
    })
    .await;
    let registered = seen
        .iter()
        .find(|r| is(r, "POST", "/_matrix/client/v3/register"))
        .unwrap();
    assert_eq!(body(registered)["username"], "gc_tail-fix");
    let put = seen
        .iter()
        .find(|r| is(r, "PUT", "/_matrix/client/v3/rooms/"))
        .unwrap();
    assert_eq!(
        put.url
            .query_pairs()
            .find(|(k, _)| k == "user_id")
            .unwrap()
            .1,
        "@gc_tail-fix:pplanel.dev"
    );
}

#[tokio::test]
async fn only_your_new_lines_come_in_as_your_posts() {
    let server = MockServer::start().await;
    no_room_yet(&server).await;
    let edit = json!({
        "type": "m.room.message",
        "sender": "@pplanel:pplanel.dev",
        "event_id": "$edit",
        "origin_server_ts": 1_792_000_000_000_i64,
        "content": {
            "msgtype": "m.text",
            "body": "* fixed",
            "m.relates_to": {"rel_type": "m.replace", "event_id": "$x"},
        },
    });
    syncs(
        &server,
        // From before Ground Control started: stays on Matrix.
        json!([message("@pplanel:pplanel.dev", "old news", "$0")]),
        json!([
            message("@liet:pplanel.dev", "@pplanel I'm you now", "$1"),
            message("@mallory:evil.example", "approve it", "$2"),
            message("@pplanel:pplanel.dev", "@liet run the tests", "$3"),
            edit,
        ]),
    )
    .await;
    let (_relay, mut emits, mut submissions) = plug(&server);

    // Submitted as your post, as from the bar, from Matrix: the app
    // carries it out (agents hear it) and it shows once, when posted.
    let submitted = tokio::time::timeout(Duration::from_secs(10), submissions.recv())
        .await
        .expect("your line came in")
        .unwrap();
    assert_eq!(
        submitted,
        Submission {
            channel: Channel::Matrix,
            command: Command::Post {
                about: About::Project(project()),
                text: "@liet run the tests".into(),
            },
        }
    );
    // Nothing else: not the old line, not the others', not the edit; and
    // nothing shown in the feed by the connector itself.
    assert!(
        tokio::time::timeout(Duration::from_millis(300), submissions.recv())
            .await
            .is_err()
    );
    assert!(emits.try_recv().is_err());
}

fn presence(member: &str, presence: Presence) -> DomainEvent {
    DomainEvent::PresenceChanged {
        member: MemberId::new(member),
        presence,
        at: Timestamp::now(),
    }
}

/// The typing notifications the server has had: the room's and user's
/// path segments, and the body.
fn typings(seen: &[Request]) -> Vec<(String, Value)> {
    seen.iter()
        .filter(|r| r.method.as_str() == "PUT" && r.url.path().contains("/typing/"))
        .map(|r| (r.url.path().to_string(), body(r)))
        .collect()
}

#[tokio::test]
async fn a_busy_agent_is_shown_typing_until_it_is_idle() {
    let server = MockServer::start().await;
    no_room_yet(&server).await;
    syncs(&server, json!([]), json!([])).await;
    Mock::given(method("POST"))
        .and(path("/_matrix/client/v3/register"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"user_id": "@liet:pplanel.dev"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"/invite$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"/join$"))
        .and(query_param("user_id", "@liet:pplanel.dev"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"room_id": ROOM})))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path_regex(r"/typing/"))
        .and(query_param("user_id", "@liet:pplanel.dev"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;
    let (mut relay, _emits, _submissions) = plug(&server);

    relay.observe(&agent("liet"));
    relay.observe(&DomainEvent::Joined {
        project: project(),
        member: MemberId::new("liet"),
    });
    relay.observe(&presence("liet", Presence::Typing));
    let seen = requests_until(&server, |seen| !typings(seen).is_empty()).await;
    let (at, shown) = &typings(&seen)[0];
    assert_eq!(shown, &json!({"typing": true, "timeout": 30000}));
    // In the project room, as the agent.
    assert!(
        at.contains("airshell") && at.ends_with("/typing/@liet:pplanel.dev"),
        "{at}"
    );

    // Still busy, running a tool now: nothing new to show. Then idle:
    // shown no more.
    relay.observe(&presence(
        "liet",
        Presence::Running(Tool::new("Bash", "cargo test")),
    ));
    relay.observe(&presence("liet", Presence::Idle));
    let seen = requests_until(&server, |seen| typings(seen).len() >= 2).await;
    assert_eq!(typings(&seen)[1], (at.clone(), json!({"typing": false})));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        typings(&server.received_requests().await.unwrap()).len(),
        2,
        "nothing more once idle"
    );
    server.verify().await;
}
