//! How the world folds events, and how rooms select from it.

use gc_domain::event::DomainEvent;
use gc_domain::host::Host;
use gc_domain::id::{HostId, MemberId, MessageId, PermissionId, ProjectId};
use gc_domain::member::{Agent, AgentRole, Member, MemberKind, Presence};
use gc_domain::message::{
    About, Chat, Content, Decision, Event, Level, Message, PermissionRequest, PermissionState,
    Source,
};
use gc_domain::project::{CiState, Project};
use gc_domain::room::{DirectId, Room};
use gc_domain::world::World;
use pretty_assertions::assert_eq;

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

#[test]
fn presence_changes_only_touch_agents() {
    let agent = Member {
        id: liet(),
        name: "Liet".into(),
        kind: MemberKind::Agent(Agent {
            host: HostId::new("arrakis"),
            role: AgentRole::HostAgent,
            presence: Presence::Idle,
        }),
    };
    let human = Member {
        id: pedro(),
        name: "Pedro".into(),
        kind: MemberKind::Human {
            handle: "pplanel".into(),
        },
    };
    let mut w = world([
        DomainEvent::MemberUpserted(agent),
        DomainEvent::MemberUpserted(human.clone()),
    ]);

    w.apply(DomainEvent::PresenceChanged {
        member: liet(),
        presence: Presence::Waiting,
    });
    w.apply(DomainEvent::PresenceChanged {
        member: pedro(),
        presence: Presence::Working,
    });

    assert_eq!(
        w.member(&liet())
            .and_then(Member::agent)
            .map(|a| a.presence),
        Some(Presence::Waiting)
    );
    assert_eq!(w.member(&pedro()), Some(&human));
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
        DomainEvent::MemberUpserted(Member {
            id: pedro(),
            name: "Pedro".into(),
            kind: MemberKind::Human {
                handle: "pplanel".into(),
            },
        }),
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
fn snapshot_replaces_the_world() {
    let mut w = world([chat(1, liet(), "old")]);
    let fresh = world([
        DomainEvent::HostUpserted(Host {
            id: HostId::new("caladan"),
            online: true,
        }),
        DomainEvent::ProjectUpserted(Project {
            id: ProjectId::new("claude-mesh"),
            branch: None,
            ci: CiState::Failing,
        }),
    ]);
    w.apply(DomainEvent::Snapshot(Box::new(fresh.clone())));
    assert_eq!(w, fresh);
}
