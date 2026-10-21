//! The Matrix connector against a pretend homeserver: rooms found or
//! made, agents' lines out as their own users, your lines in as your
//! posts, permission requests shown and decided by your reactions.

use std::time::Duration;

use gc_backend::connector::{self, Emit, Outbox, Submission, spawn, spawn_chat};
use gc_backend::matrix::{Config, Matrix, Relay};
use gc_domain::action::Context;
use gc_domain::channel::{ActionClass, Channel, Policy};
use gc_domain::command::Command;
use gc_domain::event::DomainEvent;
use gc_domain::id::{ActionId, GroupId, HostId, MemberId, MessageId, PermissionId, ProjectId};
use gc_domain::member::{Agent, AgentRole, Member, MemberKind, Presence, Provider, Tool};
use gc_domain::message::{
    About, Chat, Content, Decision, Message, PermissionRequest, PermissionState,
};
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

/// The connector on `server`, plugged, with Matrix allowed what it is by
/// default.
fn plug(server: &MockServer) -> Plugged {
    plug_with(server, Policy::default())
}

/// The connector on `server`, plugged, with Matrix allowed what `policy`
/// allows it.
fn plug_with(server: &MockServer, policy: Policy) -> Plugged {
    let config = Config::new(
        &server.uri(),
        "pplanel.dev",
        TOKEN.into(),
        "@pplanel:pplanel.dev",
    )
    .unwrap()
    .with_policy(policy);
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
    syncs_later(server, first, then, Duration::ZERO).await;
}

/// [`syncs`], with what comes after `s1` held back for `delay`.
async fn syncs_later(server: &MockServer, first: Value, then: Value, delay: Duration) {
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
        .respond_with(synced("s2", then).set_delay(delay))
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

/// Matrix may post and decide.
fn deciding() -> Policy {
    Policy::default().allow(Channel::Matrix, ActionClass::Decide)
}

/// The id of the message Ground Control shows requests with, as the
/// pretend server gives it.
const ASK: &str = "$ask";

/// What Ground Control says as its own user goes through, as [`ASK`].
async fn ground_control_speaks(server: &MockServer) {
    Mock::given(method("PUT"))
        .and(path_regex(r"/send/m\.room\.message/"))
        .and(query_param("user_id", "@ground-control:pplanel.dev"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"event_id": ASK})))
        .mount(server)
        .await;
}

/// Liet's request `id` to run `cargo test`, posted in the project room.
fn request(id: u64) -> DomainEvent {
    DomainEvent::Posted(Message {
        id: MessageId::new(id),
        at: Timestamp::now(),
        about: About::Project(project()),
        content: Content::Permission(PermissionRequest {
            id: PermissionId::new(id),
            from: MemberId::new("liet"),
            tool: "Bash".into(),
            summary: "cargo test".into(),
            state: PermissionState::Pending,
        }),
    })
}

/// A reaction by `sender` with `key` to `event`.
fn reaction(sender: &str, key: &str, event: &str) -> Value {
    json!({
        "type": "m.reaction",
        "sender": sender,
        "event_id": format!("$r{}", key.len() + sender.len() + event.len()),
        "origin_server_ts": 1_792_000_000_000_i64,
        "content": {"m.relates_to": {"rel_type": "m.annotation", "event_id": event, "key": key}},
    })
}

/// The messages Ground Control has said as its own user, in order.
fn announced(seen: &[Request]) -> Vec<Value> {
    seen.iter()
        .filter(|r| is(r, "PUT", "/_matrix/client/v3/rooms/"))
        .filter(|r| r.url.path().contains("/send/m.room.message/"))
        .filter(|r| {
            r.url
                .query_pairs()
                .any(|(k, v)| k == "user_id" && v == "@ground-control:pplanel.dev")
        })
        .map(body)
        .collect()
}

/// Whether the sync after the reactions has started: they've been read.
fn read_past_s1(seen: &[Request]) -> bool {
    seen.iter().any(|r| {
        is(r, "GET", "/_matrix/client/v3/sync") && r.url.query().unwrap_or("").contains("since=s2")
    })
}

#[tokio::test]
async fn a_permission_request_is_shown_with_how_to_answer() {
    let server = MockServer::start().await;
    no_room_yet(&server).await;
    syncs(&server, json!([]), json!([])).await;
    ground_control_speaks(&server).await;
    let (mut relay, _emits, _submissions) = plug_with(&server, deciding());

    relay.observe(&agent("liet"));
    relay.observe(&request(7));
    let seen = requests_until(&server, |seen| !announced(seen).is_empty()).await;
    // By Ground Control: its question to you, which it can edit later.
    assert_eq!(
        announced(&seen),
        [json!({
            "msgtype": "m.text",
            "body": "🔐 Liet asks to use Bash: cargo test\nReact ✅ (or 👍) to approve, ❌ (or 👎) to deny.",
        })]
    );
}

#[tokio::test]
async fn your_reaction_decides_the_request() {
    let server = MockServer::start().await;
    no_room_yet(&server).await;
    // Held back, so the request is shown before the reactions come.
    syncs_later(
        &server,
        json!([]),
        json!([
            reaction("@mallory:evil.example", "✅", ASK),
            reaction("@pplanel:pplanel.dev", "🎉", ASK),
            reaction("@pplanel:pplanel.dev", "✅", "$something-else"),
            reaction("@pplanel:pplanel.dev", "👍🏽", ASK),
            reaction("@pplanel:pplanel.dev", "❌", ASK),
        ]),
        Duration::from_millis(500),
    )
    .await;
    ground_control_speaks(&server).await;
    let (mut relay, _emits, mut submissions) = plug_with(&server, deciding());
    relay.observe(&agent("liet"));
    relay.observe(&request(7));

    let submitted = tokio::time::timeout(Duration::from_secs(10), submissions.recv())
        .await
        .expect("your reaction came in")
        .unwrap();
    assert_eq!(
        submitted,
        Submission {
            channel: Channel::Matrix,
            command: Command::Resolve {
                permission: PermissionId::new(7u64),
                decision: Decision::Approve,
            },
        }
    );
    // Only yours, on that message, counts, and only once: the ❌ after
    // it is too late.
    let seen = requests_until(&server, read_past_s1).await;
    assert!(submissions.try_recv().is_err());
    // The sync asks for reactions, not only messages.
    let sync = seen
        .iter()
        .find(|r| is(r, "GET", "/_matrix/client/v3/sync"))
        .unwrap();
    let filter = sync
        .url
        .query_pairs()
        .find(|(k, _)| k == "filter")
        .unwrap()
        .1
        .into_owned();
    assert!(filter.contains("m.reaction"), "{filter}");
}

#[tokio::test]
async fn with_deciding_off_a_request_says_so_and_reactions_do_nothing() {
    let server = MockServer::start().await;
    no_room_yet(&server).await;
    syncs_later(
        &server,
        json!([]),
        json!([reaction("@pplanel:pplanel.dev", "✅", ASK)]),
        Duration::from_millis(500),
    )
    .await;
    ground_control_speaks(&server).await;
    let (mut relay, _emits, mut submissions) = plug(&server);
    relay.observe(&agent("liet"));
    relay.observe(&request(7));

    let seen = requests_until(&server, |seen| !announced(seen).is_empty()).await;
    assert_eq!(
        announced(&seen)[0]["body"],
        "🔐 Liet asks to use Bash: cargo test\nDecide it in Ground Control: deciding from Matrix is off."
    );
    requests_until(&server, read_past_s1).await;
    assert!(submissions.try_recv().is_err());
}

#[tokio::test]
async fn a_settled_request_is_edited_to_say_how_it_ended() {
    let server = MockServer::start().await;
    no_room_yet(&server).await;
    syncs(&server, json!([]), json!([])).await;
    ground_control_speaks(&server).await;
    let (mut relay, _emits, _submissions) = plug_with(&server, deciding());
    relay.observe(&agent("liet"));

    // Decided, from anywhere; then another taken back (its hook gave up).
    relay.observe(&request(7));
    relay.observe(&DomainEvent::PermissionResolved {
        permission: PermissionId::new(7u64),
        decision: Decision::Approve,
    });
    relay.observe(&request(8));
    relay.observe(&DomainEvent::PermissionWithdrawn {
        permission: PermissionId::new(8u64),
    });
    // One already settled, or never shown, changes nothing.
    relay.observe(&DomainEvent::PermissionResolved {
        permission: PermissionId::new(7u64),
        decision: Decision::Deny,
    });

    let seen = requests_until(&server, |seen| announced(seen).len() >= 4).await;
    let said = announced(&seen);
    let edit = |n: usize| -> (Value, Value) {
        let relation = said[n]["m.relates_to"].clone();
        (relation, said[n]["m.new_content"]["body"].clone())
    };
    assert_eq!(
        edit(1),
        (
            json!({"rel_type": "m.replace", "event_id": ASK}),
            json!("🔐 Liet asks to use Bash: cargo test\n✅ Approved."),
        )
    );
    assert_eq!(
        edit(3).1,
        "🔐 Liet asks to use Bash: cargo test\nNot decided here: answered elsewhere, or not in time."
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        announced(&server.received_requests().await.unwrap()).len(),
        4,
        "nothing more once settled"
    );
}

const GROUP: &str = "!council:pplanel.dev";

/// The connector on `server`, plugged as a chat, with what it emits and
/// where to send it commands.
fn plug_chat(server: &MockServer) -> (Relay, mpsc::Receiver<Emit>, connector::Plugged) {
    let config = Config::new(
        &server.uri(),
        "pplanel.dev",
        TOKEN.into(),
        "@pplanel:pplanel.dev",
    )
    .unwrap()
    .with_host(HostId::new("arrakis"));
    let (matrix, relay) = Matrix::new(config, vec![project()], MemberId::new("pedro"));
    let (out, emits) = Outbox::channel(64);
    let plugged = spawn_chat(matrix, out);
    (relay, emits, plugged)
}

/// The sync: `first` and then `then` as the rooms of each answer, then
/// nothing for a long time.
async fn syncs_rooms(server: &MockServer, first: Value, then: Value) {
    Mock::given(method("POST"))
        .and(path("/_matrix/client/v3/login"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "user_id": "@ground-control:pplanel.dev",
            "access_token": "unused",
            "device_id": "ground-control",
        })))
        .mount(server)
        .await;
    let answer = |next: &str, rooms: Value| {
        ResponseTemplate::new(200)
            .set_body_json(json!({"next_batch": next, "rooms": {"join": rooms}}))
    };
    Mock::given(method("GET"))
        .and(path("/_matrix/client/v3/sync"))
        .and(query_param("since", "s2"))
        .respond_with(answer("s3", json!({})).set_delay(Duration::from_secs(3600)))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/_matrix/client/v3/sync"))
        .and(query_param("since", "s1"))
        .respond_with(answer("s2", then))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/_matrix/client/v3/sync"))
        .respond_with(answer("s1", first))
        .up_to_n_times(1)
        .mount(server)
        .await;
}

fn state(kind: &str, key: &str, content: Value) -> Value {
    json!({
        "type": kind,
        "state_key": key,
        "sender": "@ground-control:pplanel.dev",
        "event_id": format!("${kind}{key}"),
        "origin_server_ts": 1_792_000_000_000_i64,
        "content": content,
    })
}

/// What `emits` has, until nothing more comes for a while.
async fn emitted(emits: &mut mpsc::Receiver<Emit>) -> Vec<Emit> {
    let mut seen = Vec::new();
    while let Ok(Some(emit)) = tokio::time::timeout(Duration::from_millis(500), emits.recv()).await
    {
        seen.push(emit);
    }
    seen
}

#[tokio::test]
async fn a_group_room_is_opened_with_you_invited_and_the_agents_put_in() {
    let server = MockServer::start().await;
    no_room_yet(&server).await;
    syncs(&server, json!([]), json!([])).await;
    Mock::given(method("POST"))
        .and(path("/_matrix/client/v3/createRoom"))
        .and(body_partial_json(json!({"name": "council"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"room_id": GROUP})))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/_matrix/client/v3/register"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"user_id": "@x:pplanel.dev"})),
        )
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path_regex(r"/displayname$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"/invite$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"/join$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"room_id": GROUP})))
        .mount(&server)
        .await;
    let (_relay, mut emits, plugged) = plug_chat(&server);
    let mut context = Context::default();
    context.answers.insert("name".into(), "council".into());
    context.answers.insert(
        "members".into(),
        "Thufir, duncan, @pplanel:pplanel.dev".into(),
    );
    plugged.send(Command::Invoke {
        action: ActionId::new("matrix.room.new"),
        context,
    });

    let in_group = |r: &Request, who: &str| {
        is(r, "POST", &format!("/_matrix/client/v3/rooms/{GROUP}/join"))
            && r.url.query().unwrap_or("").contains(who)
    };
    let seen = requests_until(&server, |seen| {
        ["thufir", "duncan"]
            .iter()
            .all(|who| seen.iter().any(|r| in_group(r, &format!("%40{who}%3A"))))
    })
    .await;
    let made = seen
        .iter()
        .map(body_or_null)
        .find(|b| b["name"] == "council")
        .expect("the group room was made");
    assert_eq!(made["invite"], json!(["@pplanel:pplanel.dev"]), "you, once");
    assert_eq!(made["creation_content"]["dev.pplanel.gc.group"], true);
    assert_eq!(
        made["room_alias_name"],
        Value::Null,
        "no alias: only #gc- ones are ours"
    );
    let registered: Vec<Value> = seen
        .iter()
        .filter(|r| is(r, "POST", "/_matrix/client/v3/register"))
        .map(|r| body(r)["username"].clone())
        .collect();
    assert!(registered.contains(&json!("thufir")) && registered.contains(&json!("duncan")));
    let told = emitted(&mut emits).await.into_iter().any(|e| {
        matches!(&e, Emit::Post { about: About::Host(_), content: Content::Event(event) }
            if event.text == "opened #council on Matrix")
    });
    assert!(told, "the lobby says it opened");
}

fn body_or_null(request: &Request) -> Value {
    serde_json::from_slice(&request.body).unwrap_or(Value::Null)
}

#[tokio::test]
async fn a_group_room_is_found_in_the_sync_and_shows_whats_said_there() {
    let server = MockServer::start().await;
    no_room_yet(&server).await;
    let created = state("m.room.create", "", json!({"dev.pplanel.gc.group": true}));
    let first = json!({
        GROUP: {
            "state": {"events": [
                created,
                state("m.room.name", "", json!({"name": "council"})),
                state("m.room.member", "@ground-control:pplanel.dev", json!({"membership": "join"})),
                state("m.room.member", "@pplanel:pplanel.dev", json!({"membership": "invite"})),
                state("m.room.member", "@thufir:pplanel.dev", json!({"membership": "join"})),
            ]},
            "timeline": {"events": [message("@thufir:pplanel.dev", "before you came", "$0")]},
        },
        // A room the appservice is in that isn't a group: left alone.
        "!other:pplanel.dev": {
            "state": {"events": [state("m.room.create", "", json!({}))]},
            "timeline": {"events": [message("@thufir:pplanel.dev", "elsewhere", "$9")]},
        },
    });
    let mut for_you_elsewhere = message("@ground-control:pplanel.dev", "from caladan's GC", "$2");
    for_you_elsewhere["content"]["dev.pplanel.gc.by"] = json!("@pplanel:pplanel.dev");
    for_you_elsewhere["content"]["dev.pplanel.gc.txn"] = json!("gc1-7");
    let announcement = message("@ground-control:pplanel.dev", "not anyone's line", "$3");
    let mut not_for_you = message("@thufir:pplanel.dev", "pretending", "$4");
    not_for_you["content"]["dev.pplanel.gc.by"] = json!("@pplanel:pplanel.dev");
    let then = json!({
        GROUP: {"timeline": {"events": [
            message("@thufir:pplanel.dev", "here", "$1"),
            for_you_elsewhere,
            announcement,
            not_for_you,
            state("m.room.member", "@gc_tail-fix:pplanel.dev", json!({"membership": "join"})),
        ]}},
        "!other:pplanel.dev": {"timeline": {"events": [message("@thufir:pplanel.dev", "elsewhere", "$8")]}},
    });
    syncs_rooms(&server, first, then).await;
    let (_relay, mut emits, _plugged) = plug_chat(&server);

    let seen = emitted(&mut emits).await;
    let groups: Vec<_> = seen
        .iter()
        .filter_map(|e| match e {
            Emit::Event(DomainEvent::GroupUpserted { group, .. }) => Some(group.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(groups.len(), 2, "found, then someone joined: {groups:#?}");
    assert_eq!(groups[0].id, GroupId::new(GROUP));
    assert_eq!(groups[0].name, "council");
    let members = |i: usize| {
        groups[i]
            .members
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        members(0),
        ["pedro", "thufir"],
        "you, and not the appservice"
    );
    assert_eq!(members(1), ["pedro", "tail-fix", "thufir"]);
    let lines: Vec<(String, String)> = seen
        .iter()
        .filter_map(|e| match e {
            Emit::PostAt {
                about: About::Group(_),
                content: Content::Chat(chat),
                ..
            } => Some((chat.from.to_string(), chat.text.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        lines,
        [
            ("thufir".to_string(), "here".to_string()),
            ("pedro".to_string(), "from caladan's GC".to_string()),
            ("thufir".to_string(), "pretending".to_string()),
        ],
        "not the backlog, not the announcement; thufir saying it's for you is still thufir"
    );
}

#[tokio::test]
async fn what_you_write_in_a_group_room_is_said_there_for_you() {
    let server = MockServer::start().await;
    no_room_yet(&server).await;
    syncs(&server, json!([]), json!([])).await;
    Mock::given(method("PUT"))
        .and(path_regex(r"/send/m\.room\.message/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"event_id": "$5"})))
        .mount(&server)
        .await;
    let (_relay, _emits, plugged) = plug_chat(&server);
    plugged.send(Command::Post {
        about: About::Group(GroupId::new(GROUP)),
        text: "opa".into(),
    });
    plugged.send(Command::Post {
        about: About::Project(project()),
        text: "not on Matrix: the project room hears only agents".into(),
    });

    let seen = requests_until(&server, |seen| {
        seen.iter()
            .any(|r| is(r, "PUT", "/_matrix/client/v3/rooms/"))
    })
    .await;
    let sent: Vec<&Request> = seen
        .iter()
        .filter(|r| is(r, "PUT", "/_matrix/client/v3/rooms/"))
        .collect();
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].url.path().contains("council"),
        "{}",
        sent[0].url.path()
    );
    let said = body(sent[0]);
    assert_eq!(said["body"], "opa");
    assert_eq!(said["dev.pplanel.gc.by"], "@pplanel:pplanel.dev");
    assert!(
        said["dev.pplanel.gc.txn"]
            .as_str()
            .unwrap()
            .starts_with("gc")
    );
    assert!(
        sent[0]
            .url
            .query()
            .unwrap_or("")
            .contains("user_id=%40ground-control%3A"),
        "as the appservice, which can't speak as you"
    );
}
