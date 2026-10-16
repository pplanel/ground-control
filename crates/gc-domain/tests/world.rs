//! How the world folds events.

use gc_domain::event::DomainEvent;
use gc_domain::host::Host;
use gc_domain::id::{HostId, MemberId, MessageId, PermissionId, ProjectId};
use gc_domain::member::{Agent, AgentRole, Member, MemberKind, Presence};
use gc_domain::message::{
    Chat, Content, Decision, Event, Message, PermissionRequest, PermissionState, Source,
};
use gc_domain::project::{CiState, Project};
use gc_domain::room::{DirectId, RoomId};
use gc_domain::world::World;
use pretty_assertions::assert_eq;

fn pedro() -> MemberId {
    MemberId::new("pedro")
}

fn liet() -> MemberId {
    MemberId::new("liet")
}

fn room() -> RoomId {
    RoomId::Project(ProjectId::new("ground-control"))
}

fn message(id: u64, content: Content) -> Message {
    Message {
        id: MessageId::new(id),
        at: "2026-10-16T12:00:00Z".parse().unwrap(),
        content,
    }
}

fn chat(id: u64, from: MemberId, text: &str) -> DomainEvent {
    DomainEvent::Posted {
        room: room(),
        message: message(
            id,
            Content::Chat(Chat {
                from,
                text: text.into(),
                mentions: vec![],
            }),
        ),
    }
}

fn permission(id: u64, permission: u64) -> DomainEvent {
    DomainEvent::Posted {
        room: room(),
        message: message(
            id,
            Content::Permission(PermissionRequest {
                id: PermissionId::new(permission),
                from: liet(),
                tool: "Bash".into(),
                summary: "cargo test".into(),
                state: PermissionState::Pending,
            }),
        ),
    }
}

fn world(events: impl IntoIterator<Item = DomainEvent>) -> World {
    events.into_iter().collect()
}

#[test]
fn unread_counts_others_messages_after_the_read_marker() {
    let mut w = world([
        chat(1, liet(), "hi"),
        chat(2, pedro(), "hey"),
        chat(3, liet(), "news"),
    ]);
    let unread = |w: &World| w.room(&room()).unwrap().unread(&pedro()).count();
    assert_eq!(unread(&w), 2, "own messages never count as unread");

    w.apply(DomainEvent::Read {
        room: room(),
        member: pedro(),
        up_to: MessageId::new(1u64),
    });
    assert_eq!(unread(&w), 1);

    w.apply(DomainEvent::Read {
        room: room(),
        member: pedro(),
        up_to: MessageId::new(0u64),
    });
    assert_eq!(unread(&w), 1, "a read marker never moves back");
}

#[test]
fn resolving_a_permission_leaves_the_pending_list() {
    let mut w = world([permission(1, 7), permission(2, 8)]);
    assert_eq!(w.pending().count(), 2);

    w.apply(DomainEvent::PermissionResolved {
        permission: PermissionId::new(7u64),
        decision: Decision::Approve,
    });
    let pending: Vec<_> = w.pending().map(|(_, _, r)| r.id.clone()).collect();
    assert_eq!(pending, [PermissionId::new(8u64)]);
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
fn events_for_unseen_rooms_create_them() {
    let dm = RoomId::Direct(DirectId::between(pedro(), liet()));
    let w = world([
        DomainEvent::Joined {
            room: dm.clone(),
            member: liet(),
        },
        DomainEvent::Posted {
            room: dm.clone(),
            message: message(
                1,
                Content::Event(Event {
                    source: Source::Host,
                    text: "arrakis rebuilt".into(),
                }),
            ),
        },
    ]);
    let room = w.room(&dm).expect("room created");
    assert_eq!(room.members().collect::<Vec<_>>(), [&liet()]);
    assert_eq!(room.messages().len(), 1);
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
