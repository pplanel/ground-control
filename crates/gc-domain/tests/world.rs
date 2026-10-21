//! How the world folds events, and how rooms select from it.

use gc_domain::cost::{Bucket, Family, Spend, Usage};
use gc_domain::event::DomainEvent;
use gc_domain::host::Host;
use gc_domain::id::{
    GroupId, HostId, MemberId, MessageId, PageId, PermissionId, ProjectId, SignalId, ToolCallId,
};
use gc_domain::member::{Agent, AgentRole, Member, MemberKind, Presence};
use gc_domain::message::{
    About, Chat, Content, Decision, Event, Level, Message, PermissionRequest, PermissionState,
    Source, ToolCall, ToolOutput,
};
use gc_domain::page::{Block, PageContent};
use gc_domain::project::Project;
use gc_domain::room::{DirectId, Group, Room};
use gc_domain::runtime::{Known, Runtime, Task, TaskKind, TaskState, Worktree};
use gc_domain::signal::{Subject, Tone, Value};
use gc_domain::world::World;
use jiff::Timestamp;
use pretty_assertions::assert_eq;
use proptest::prelude::*;

fn pedro() -> MemberId {
    MemberId::new("pedro")
}

fn liet() -> MemberId {
    MemberId::new("liet")
}

fn gc() -> ProjectId {
    ProjectId::new("ground-control")
}

fn posted(id: u64, about: About, content: Content) -> DomainEvent {
    DomainEvent::Posted(Message {
        id: MessageId::new(id),
        at: "2026-10-16T12:00:00Z".parse().unwrap(),
        about,
        content,
    })
}

fn chat(id: u64, from: MemberId, text: &str) -> DomainEvent {
    posted(
        id,
        About::Project(gc()),
        Content::Chat(Chat {
            from,
            text: text.into(),
            mentions: vec![],
        }),
    )
}

fn permission(id: u64, permission: u64) -> DomainEvent {
    posted(
        id,
        About::Project(gc()),
        Content::Permission(PermissionRequest {
            id: PermissionId::new(permission),
            from: liet(),
            tool: "Bash".into(),
            summary: "cargo test".into(),
            state: PermissionState::Pending,
        }),
    )
}

fn world(events: impl IntoIterator<Item = DomainEvent>) -> World {
    events.into_iter().collect()
}

#[test]
fn unread_counts_others_messages_after_the_read_marker() {
    let room = Room::Project(gc());
    let mut w = world([
        chat(1, liet(), "hi"),
        chat(2, pedro(), "hey"),
        chat(3, liet(), "news"),
    ]);
    let unread = |w: &World| w.unread(&room, &pedro()).count();
    assert_eq!(unread(&w), 2, "own messages never count as unread");

    w.apply(DomainEvent::Read {
        room: room.clone(),
        member: pedro(),
        up_to: MessageId::new(1u64),
    });
    assert_eq!(unread(&w), 1);

    w.apply(DomainEvent::Read {
        room: room.clone(),
        member: pedro(),
        up_to: MessageId::new(0u64),
    });
    assert_eq!(unread(&w), 1, "a read marker never moves back");
}

#[test]
fn one_message_shows_in_every_room_that_selects_it_with_separate_read_markers() {
    let failed = posted(
        1,
        About::Project(gc()),
        Content::Event(Event {
            source: Source::Ci,
            text: "cargo test failed".into(),
            level: Level::Alert,
        }),
    );
    let mut w = world([failed]);
    assert_eq!(w.messages(&Room::Project(gc())).count(), 1);
    assert_eq!(w.messages(&Room::Alerts).count(), 1);

    w.apply(DomainEvent::Read {
        room: Room::Alerts,
        member: pedro(),
        up_to: MessageId::new(1u64),
    });
    assert_eq!(w.unread(&Room::Alerts, &pedro()).count(), 0);
    assert_eq!(
        w.unread(&Room::Project(gc()), &pedro()).count(),
        1,
        "reading Alerts leaves the project unread"
    );
}

#[test]
fn resolving_a_permission_leaves_pending_and_alerts() {
    let mut w = world([permission(1, 7), permission(2, 8)]);
    assert_eq!(w.pending(None).count(), 2);
    assert_eq!(w.messages(&Room::Alerts).count(), 2);

    w.apply(DomainEvent::PermissionResolved {
        permission: PermissionId::new(7u64),
        decision: Decision::Approve,
    });
    let pending: Vec<_> = w.pending(None).map(|(_, r)| r.id.clone()).collect();
    assert_eq!(pending, [PermissionId::new(8u64)]);
    assert_eq!(w.messages(&Room::Alerts).count(), 1);
    assert_eq!(
        w.messages(&Room::Project(gc())).count(),
        2,
        "the project keeps its history"
    );
}

fn tool_call(id: u64) -> DomainEvent {
    posted(
        id,
        About::Project(gc()),
        Content::Tool(ToolCall {
            id: ToolCallId::new("toolu_1"),
            from: liet(),
            tool: "Bash".into(),
            input: "cargo test".into(),
            output: None,
        }),
    )
}

fn output_of(w: &World, id: u64) -> Option<ToolOutput> {
    w.all_messages()
        .find(|m| m.id == MessageId::new(id))
        .and_then(|m| match &m.content {
            Content::Tool(call) => call.output.clone(),
            _ => None,
        })
}

#[test]
fn a_tool_calls_output_finds_it_whichever_comes_first() {
    let finished = DomainEvent::ToolFinished {
        call: ToolCallId::new("toolu_1"),
        output: ToolOutput::new("test result: ok", false),
    };
    let after = world([tool_call(1), finished.clone()]);
    let before = world([finished, tool_call(1)]);
    assert_eq!(
        output_of(&after, 1).map(|o| o.text),
        Some("test result: ok".to_string())
    );
    assert_eq!(after, before);
    assert_eq!(
        world([tool_call(1)]).messages(&Room::Alerts).count(),
        0,
        "a tool call is no alert"
    );
}

fn at(minute: u32) -> Timestamp {
    format!("2026-10-16T12:{minute:02}:00Z").parse().unwrap()
}

fn status(tone: Tone, text: &str) -> Value {
    Value::Status {
        tone,
        text: text.into(),
    }
}

/// GitHub's CI for ground-control, as the signal it reports.
fn ci(text: &str, minute: u32) -> DomainEvent {
    let tone = match text {
        "passing" => Tone::Good,
        "running" => Tone::Busy,
        "failing" => Tone::Bad,
        _ => Tone::Quiet,
    };
    DomainEvent::Signal {
        subject: Subject::Project(gc()),
        signal: SignalId::new("github.ci"),
        value: status(tone, text),
        at: at(minute),
    }
}

fn agent(presence: Presence) -> Member {
    Member {
        id: liet(),
        name: "Liet".into(),
        kind: MemberKind::Agent(Agent {
            host: HostId::new("arrakis"),
            role: AgentRole::HostAgent,
            presence,
            provider: None,
        }),
    }
}

fn human() -> Member {
    Member {
        id: pedro(),
        name: "Pedro".into(),
        kind: MemberKind::Human {
            handle: "pplanel".into(),
        },
    }
}

fn upsert(member: Member, minute: u32) -> DomainEvent {
    DomainEvent::MemberUpserted {
        member,
        at: at(minute),
    }
}

fn presence(member: MemberId, presence: Presence, minute: u32) -> DomainEvent {
    DomainEvent::PresenceChanged {
        member,
        presence,
        at: at(minute),
    }
}

fn presence_of(w: &World, member: &MemberId) -> Option<Presence> {
    w.member(member)
        .and_then(Member::agent)
        .map(|a| a.presence.clone())
}

#[test]
fn presence_changes_only_touch_agents() {
    let w = world([
        upsert(agent(Presence::Idle), 0),
        upsert(human(), 0),
        presence(liet(), Presence::Waiting, 1),
        presence(pedro(), Presence::Working, 1),
    ]);
    assert_eq!(presence_of(&w, &liet()), Some(Presence::Waiting));
    assert_eq!(w.member(&pedro()), Some(&human()));
}

#[test]
fn a_guessed_member_gives_way_to_a_known_one_whichever_comes_first() {
    let guessed = Member {
        name: "claude · ground-control".into(),
        ..agent(Presence::Idle)
    };
    let inferred = |presence: Presence, minute: u32| DomainEvent::MemberInferred {
        member: Member {
            kind: agent(presence).kind,
            ..guessed.clone()
        },
        at: at(minute),
    };
    let events = [
        upsert(agent(Presence::Idle), 1),
        inferred(Presence::Working, 5),
    ];
    let forward = world(events.clone());
    let backward = world(events.into_iter().rev());
    assert_eq!(forward, backward);
    let shown = forward.member(&liet()).unwrap();
    assert_eq!(shown.name, "Liet", "the known name, though guessed later");
    assert_eq!(
        presence_of(&forward, &liet()),
        Some(Presence::Working),
        "a guess's presence still counts"
    );
    assert_eq!(forward.known_name(&liet()), Some("Liet"));

    let only_guessed = world([inferred(Presence::Idle, 0)]);
    assert_eq!(
        only_guessed.member(&liet()).map(|m| m.name.as_str()),
        Some("claude · ground-control"),
        "shown while nothing knows better"
    );
    assert_eq!(only_guessed.known_name(&liet()), None);
}

#[test]
fn the_fact_true_latest_wins_whatever_arrives_last() {
    let events = [
        presence(liet(), Presence::Working, 5),
        presence(liet(), Presence::Idle, 9),
        upsert(agent(Presence::Done), 1),
    ];
    let forward = world(events.clone());
    let backward = world(events.into_iter().rev());
    assert_eq!(presence_of(&forward, &liet()), Some(Presence::Idle));
    assert_eq!(forward, backward);
}

/// What `page` shows about ground-control, as reported at `minute`: a
/// text saying `text`.
fn page(page: &str, text: &str, minute: u32) -> DomainEvent {
    DomainEvent::Page {
        subject: Subject::Project(gc()),
        page: PageId::new(page),
        content: PageContent {
            main: vec![Block::Text {
                title: None,
                markdown: text.into(),
            }],
            ..PageContent::default()
        },
        at: at(minute),
    }
}

/// The text `w` keeps for ground-control's `page`, if any.
fn page_text(w: &World, page: &str) -> Option<String> {
    let content = w.page(&Subject::Project(gc()), &PageId::new(page))?;
    match content.main.first()? {
        Block::Text { markdown, .. } => Some(markdown.clone()),
        _ => None,
    }
}

#[test]
fn the_world_keeps_the_latest_content_per_subject_and_page() {
    let events = [
        page("github.issues", "newer", 7),
        page("github.issues", "older", 2),
        page("github.workflows", "runs", 3),
    ];
    let forward = world(events.clone());
    let backward = world(events.into_iter().rev());
    assert_eq!(
        page_text(&forward, "github.issues").as_deref(),
        Some("newer")
    );
    assert_eq!(
        page_text(&forward, "github.workflows").as_deref(),
        Some("runs"),
        "each page is kept apart"
    );
    assert_eq!(page_text(&forward, "linear.issues"), None);
    assert_eq!(
        forward.page(
            &Subject::Project(ProjectId::new("airshell")),
            &PageId::new("github.issues")
        ),
        None,
        "and each subject"
    );
    assert_eq!(forward, backward);
}

#[test]
fn a_page_reported_in_a_snapshot_merges_like_one_reported_alone() {
    let inner = world([page("github.issues", "from the snapshot", 4)]);
    let w = world([
        page("github.issues", "newer", 6),
        DomainEvent::Snapshot(Box::new(inner)),
    ]);
    assert_eq!(page_text(&w, "github.issues").as_deref(), Some("newer"));
}

#[test]
fn a_change_that_arrives_before_what_it_changes_is_kept() {
    let w = world([
        presence(liet(), Presence::Waiting, 5),
        ci("failing", 5),
        upsert(agent(Presence::Idle), 1),
        DomainEvent::ProjectUpserted {
            project: Project {
                id: gc(),
                branch: Some("main".into()),
                ..Project::new(gc())
            },
            at: at(1),
        },
    ]);
    assert_eq!(presence_of(&w, &liet()), Some(Presence::Waiting));
    assert_eq!(
        w.signal(&Subject::Project(gc()), &SignalId::new("github.ci")),
        Some(&status(Tone::Bad, "failing"))
    );
    assert!(w.project(&gc()).is_some());
}

#[test]
fn a_tie_is_settled_by_the_value_not_by_arrival() {
    let a = presence(liet(), Presence::Working, 5);
    let b = presence(liet(), Presence::Idle, 5);
    let base = upsert(agent(Presence::Done), 1);
    assert_eq!(
        world([base.clone(), a.clone(), b.clone()]),
        world([base, b, a])
    );
}

fn resolved(permission: u64, decision: Decision) -> DomainEvent {
    DomainEvent::PermissionResolved {
        permission: PermissionId::new(permission),
        decision,
    }
}

#[test]
fn a_decision_that_arrives_before_its_request_applies() {
    let w = world([resolved(7, Decision::Approve), permission(1, 7)]);
    assert_eq!(w.pending(None).count(), 0);
}

#[test]
fn of_two_conflicting_decisions_deny_wins_in_either_order() {
    let state = |w: &World| match &w.all_messages().next().expect("posted").content {
        Content::Permission(request) => request.state,
        other => panic!("not a request: {other:?}"),
    };
    let one = world([
        permission(1, 7),
        resolved(7, Decision::Approve),
        resolved(7, Decision::Deny),
    ]);
    let other = world([
        resolved(7, Decision::Deny),
        permission(1, 7),
        resolved(7, Decision::Approve),
    ]);
    assert_eq!(state(&one), PermissionState::Denied);
    assert_eq!(one, other);
}

#[test]
fn a_message_delivered_twice_is_kept_once_and_listed_by_id() {
    let w = world([
        chat(3, liet(), "third"),
        chat(1, liet(), "first"),
        chat(3, liet(), "third"),
    ]);
    let ids: Vec<_> = w.all_messages().map(|m| m.id.clone()).collect();
    assert_eq!(ids, [MessageId::new(1u64), MessageId::new(3u64)]);
}

#[test]
fn direct_conversations_are_found_from_either_side() {
    let dm = DirectId::between(pedro(), liet());
    let w = world([posted(
        1,
        About::Direct(dm.clone()),
        Content::Chat(Chat {
            from: liet(),
            text: "hi".into(),
            mentions: vec![],
        }),
    )]);
    assert_eq!(w.directs(&pedro()).collect::<Vec<_>>(), [&dm]);
    assert_eq!(w.directs(&liet()).collect::<Vec<_>>(), [&dm]);
    assert_eq!(w.directs(&MemberId::new("ana")).count(), 0);
    assert_eq!(w.messages(&Room::Direct(dm)).count(), 1);
}

#[test]
fn joining_a_project_lists_known_members() {
    let w = world([
        upsert(human(), 0),
        DomainEvent::Joined {
            project: gc(),
            member: pedro(),
        },
        DomainEvent::Joined {
            project: gc(),
            member: MemberId::new("ghost"),
        },
    ]);
    let names: Vec<_> = w.members_of(&gc()).map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["Pedro"], "members not known yet are left out");
}

#[test]
fn a_snapshot_merges_as_its_parts_would() {
    let host = DomainEvent::HostUpserted {
        host: Host {
            id: HostId::new("caladan"),
            online: true,
        },
        at: at(0),
    };
    let project = DomainEvent::ProjectUpserted {
        project: Project::new(ProjectId::new("claude-mesh")),
        at: at(0),
    };
    let mut w = world([chat(1, liet(), "old")]);
    w.apply(DomainEvent::Snapshot(Box::new(world([
        host.clone(),
        project.clone(),
    ]))));
    assert_eq!(w, world([chat(1, liet(), "old"), host, project]));
}

/// A day's worth of events from several sources, with every kind of
/// fact, late arrivals, ties, conflicts, a redelivery and a snapshot.
fn many_events() -> Vec<DomainEvent> {
    let mut events = vec![
        DomainEvent::HostUpserted {
            host: Host {
                id: HostId::new("imperium"),
                online: true,
            },
            at: at(0),
        },
        DomainEvent::HostUpserted {
            host: Host {
                id: HostId::new("imperium"),
                online: false,
            },
            at: at(7),
        },
        DomainEvent::ProjectUpserted {
            project: Project {
                id: gc(),
                branch: Some("main".into()),
                ..Project::new(gc())
            },
            at: at(0),
        },
        ci("running", 3),
        ci("failing", 3),
        upsert(agent(Presence::Idle), 0),
        upsert(human(), 0),
        presence(liet(), Presence::Working, 2),
        presence(liet(), Presence::Waiting, 4),
        presence(liet(), Presence::Done, 4),
        DomainEvent::Joined {
            project: gc(),
            member: liet(),
        },
        DomainEvent::Joined {
            project: gc(),
            member: pedro(),
        },
        chat(1, pedro(), "@liet go"),
        chat(2, liet(), "on it"),
        chat(2, liet(), "on it"),
        permission(3, 7),
        permission(4, 8),
        resolved(7, Decision::Approve),
        resolved(8, Decision::Approve),
        resolved(8, Decision::Deny),
        DomainEvent::Read {
            room: Room::Project(gc()),
            member: pedro(),
            up_to: MessageId::new(2u64),
        },
        DomainEvent::Read {
            room: Room::Project(gc()),
            member: pedro(),
            up_to: MessageId::new(1u64),
        },
    ];
    events.extend([
        task(TaskState::Running, 2),
        task(TaskState::Done, 3),
        task(TaskState::Running, 3),
        runtime(Some("/src/gc"), 1),
        runtime(Some("/src/gc/.claude/worktrees/a"), 4),
        worktrees(&["/src/gc", "/src/gc/.claude/worktrees/a"], 2),
    ]);
    let snapshot = world([
        presence(liet(), Presence::Idle, 1),
        chat(5, liet(), "from the snapshot"),
        upsert(human(), 6),
    ]);
    events.push(DomainEvent::Snapshot(Box::new(snapshot)));
    events
}

proptest! {
    #[test]
    fn any_order_of_the_same_events_folds_into_the_same_world(
        shuffled in Just(many_events()).prop_shuffle()
    ) {
        prop_assert_eq!(world(shuffled), world(many_events()));
    }
}

fn question(id: &str) -> gc_domain::form::Question {
    gc_domain::form::Question {
        id: gc_domain::id::QuestionId::new(id),
        connector: "github".into(),
        title: "Deploy?".into(),
        project: None,
        form: gc_domain::form::FormSpec::default(),
    }
}

#[test]
fn questions_wait_until_answered_even_when_the_answer_comes_first() {
    let answered = DomainEvent::Answered {
        question: gc_domain::id::QuestionId::new("github.a"),
    };
    let w = world([
        answered,
        DomainEvent::Asked(question("github.a")),
        DomainEvent::Asked(question("github.b")),
    ]);
    let waiting: Vec<String> = w.questions().map(|q| q.id.to_string()).collect();
    assert_eq!(waiting, ["github.b"]);
}

#[test]
fn a_draft_shows_the_latest_text_and_goes_when_done() {
    let room = About::Project(gc());
    let typing = |text: &str, minute: u32| DomainEvent::Typing {
        about: room.clone(),
        member: liet(),
        text: text.into(),
        at: at(minute),
    };
    let drafts =
        |w: &World| -> Vec<String> { w.drafts(&room).map(|(_, t)| t.to_string()).collect() };
    // Arriving out of order, the latest still wins.
    let w = world([typing("O crate é gc-term.", 2), typing("O crate", 1)]);
    assert_eq!(drafts(&w), ["O crate é gc-term."]);
    let w = world([typing("O crate", 1), typing("", 3)]);
    assert!(drafts(&w).is_empty(), "done: the message takes its place");
    assert!(
        world([typing("oi", 1)])
            .drafts(&About::Host(HostId::new("caladan")))
            .next()
            .is_none()
    );
}

#[test]
fn an_agent_known_by_name_gives_its_place_to_a_session_of_it() {
    let agent = |id: &str, name: &str, host: &str| DomainEvent::MemberUpserted {
        member: Member {
            id: MemberId::new(id),
            name: name.into(),
            kind: MemberKind::Agent(Agent {
                host: HostId::new(host),
                role: AgentRole::HostAgent,
                presence: Presence::Idle,
                provider: None,
            }),
        },
        at: at(0),
    };
    let join = |id: &str| DomainEvent::Joined {
        project: gc(),
        member: MemberId::new(id),
    };
    let ids = |w: &World| -> Vec<String> {
        let mut ids: Vec<String> = w.members_of(&gc()).map(|m| m.id.to_string()).collect();
        ids.sort();
        ids
    };
    let mut w = world([
        agent("liet", "Liet", "arrakis"),
        agent("duncan", "Duncan", "caladan"),
        join("liet"),
        join("duncan"),
    ]);
    assert_eq!(
        ids(&w),
        ["duncan", "liet"],
        "by name, while no session is here"
    );

    w.apply(agent("claude:liet", "liet", "arrakis"));
    w.apply(join("claude:liet"));
    assert_eq!(
        ids(&w),
        ["claude:liet", "duncan"],
        "the session takes Liet's place"
    );

    w.apply(agent("claude:duncan", "duncan", "arrakis"));
    w.apply(join("claude:duncan"));
    assert_eq!(
        ids(&w),
        ["claude:duncan", "claude:liet", "duncan"],
        "another host's agent of that name is another agent"
    );
}

fn task(state: TaskState, minute: u32) -> DomainEvent {
    DomainEvent::TaskChanged {
        task: Box::new(Task {
            id: ToolCallId::new("toolu_013pCG5HzjkVj8TNiWWTYHWN"),
            session: liet(),
            kind: TaskKind::Subagent {
                kind: Some("general-purpose".into()),
            },
            description: Some("echo probe".into()),
            background: false,
            parent: None,
            state,
            started: Some(at(1)),
            ended: (!state.running()).then(|| at(minute)),
            tools: Some(1),
            last_tool: None,
            outcome: None,
        }),
        at: at(minute),
    }
}

fn runtime(cwd: Option<&str>, minute: u32) -> DomainEvent {
    DomainEvent::RuntimeChanged {
        runtime: Box::new(Runtime {
            cwd: cwd.map(Into::into),
            model: Some("claude-haiku-5-5".into()),
            ..Runtime::new(liet(), Known::Full)
        }),
        at: at(minute),
    }
}

fn worktrees(paths: &[&str], minute: u32) -> DomainEvent {
    DomainEvent::WorktreesChanged {
        project: gc(),
        worktrees: paths
            .iter()
            .enumerate()
            .map(|(n, path)| Worktree {
                path: path.into(),
                branch: Some(if n == 0 {
                    "main".into()
                } else {
                    format!("hgr-27{n}-x")
                }),
                head: format!("abc{n}"),
                main: n == 0,
                against_main: None,
                dirty: Some(0),
                issue: (n > 0).then(|| format!("HGR-27{n}")),
            })
            .collect(),
        at: at(minute),
    }
}

#[test]
fn a_task_ends_whichever_report_arrives_last_and_a_tie_settles_on_the_end() {
    let state = |w: &World| w.tasks(&liet()).next().map(|t| t.state);
    let w = world([task(TaskState::Done, 3), task(TaskState::Running, 2)]);
    assert_eq!(state(&w), Some(TaskState::Done), "a late running report");
    let w = world([task(TaskState::Done, 3), task(TaskState::Running, 3)]);
    assert_eq!(state(&w), Some(TaskState::Done), "a tie");
    assert_eq!(w.tasks(&pedro()).count(), 0, "another session's");
}

#[test]
fn a_session_replayed_at_once_ends_where_it_was() {
    // A held session's history arrives in a burst on attach: the same
    // reports again, in order, with later times.
    let first = world([task(TaskState::Running, 1), task(TaskState::Done, 2)]);
    let replayed = world([
        task(TaskState::Running, 1),
        task(TaskState::Done, 2),
        task(TaskState::Running, 5),
        task(TaskState::Done, 6),
    ]);
    let ended = |w: &World| w.tasks(&liet()).map(|t| t.state).collect::<Vec<_>>();
    assert_eq!(ended(&first), ended(&replayed));
}

#[test]
fn a_session_works_in_the_deepest_worktree_that_holds_its_folder() {
    let w = world([
        upsert(agent(Presence::Working), 0),
        worktrees(&["/src/gc", "/src/gc/.claude/worktrees/a"], 1),
        runtime(Some("/src/gc/.claude/worktrees/a/crates"), 1),
    ]);
    let [main, linked] = w.worktrees(&gc()) else {
        panic!("two worktrees");
    };
    assert_eq!(w.working_in(&gc(), main).count(), 0);
    let here: Vec<_> = w
        .working_in(&gc(), linked)
        .map(|r| r.member.clone())
        .collect();
    assert_eq!(here, [liet()]);
    assert_eq!(w.known(&liet()), Known::Full);
    assert_eq!(w.known(&pedro()), Known::Unknown);

    let mut gone = w.clone();
    gone.apply(presence(liet(), Presence::Gone, 2));
    assert_eq!(
        gone.working_in(&gc(), linked).count(),
        0,
        "gone agents leave"
    );
}

fn spend(output: u64, minute: u32) -> DomainEvent {
    let today = "2026-10-19".parse().unwrap();
    let mut spend = Spend::new(today);
    spend.add(
        Bucket {
            day: today,
            family: Family::Opus,
            feature: Some("HGR-276".into()),
        },
        Usage {
            output,
            ..Usage::default()
        },
    );
    DomainEvent::SpendChanged {
        project: gc(),
        spend: Box::new(spend),
        at: at(minute),
    }
}

#[test]
fn a_projects_spend_is_the_one_told_latest_in_any_order() {
    let tokens = |w: &World| w.spend(&gc()).map(Spend::tokens);
    assert_eq!(tokens(&world([spend(10, 1), spend(25, 2)])), Some(25));
    assert_eq!(tokens(&world([spend(25, 2), spend(10, 1)])), Some(25));
    assert_eq!(tokens(&world([])), None);
    let snapshot = DomainEvent::Snapshot(Box::new(world([spend(25, 2)])));
    assert_eq!(tokens(&world([spend(10, 1), snapshot])), Some(25));
}

#[test]
fn a_group_room_shows_its_own_lines_and_keeps_its_latest_name() {
    let council = GroupId::new("!council:pplanel.dev");
    let group = |name: &str, members: &[MemberId]| Group {
        id: council.clone(),
        name: name.into(),
        members: members.iter().cloned().collect(),
    };
    let line = posted(
        1,
        About::Group(council.clone()),
        Content::Chat(Chat {
            from: pedro(),
            text: "opa".into(),
            mentions: vec![],
        }),
    );
    let events = [
        DomainEvent::GroupUpserted {
            group: group("council", &[pedro()]),
            at: at(1),
        },
        DomainEvent::GroupUpserted {
            group: group("conselho", &[pedro(), liet()]),
            at: at(2),
        },
        line,
        chat(2, liet(), "in the project"),
    ];
    let world: World = events.iter().cloned().collect();
    let reversed: World = events.iter().rev().cloned().collect();
    assert_eq!(world, reversed, "any order folds the same");
    let shown = world.group(&council).unwrap();
    assert_eq!(shown.name, "conselho");
    assert_eq!(shown.members.len(), 2);
    let room = Room::Group(council.clone());
    assert_eq!(world.messages(&room).count(), 1, "only its own line");
    assert_eq!(room.about(), Some(About::Group(council)));
}
