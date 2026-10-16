//! A believable starting world, as the events that build it.
//!
//! Everything is relative to a `now` passed in, so the prototype shows
//! "4m ago" when it starts and tests stay stable with a fixed time.
//!
//! ```
//! use gc_backend::mock::fixtures;
//!
//! let now = "2026-10-16T12:00:00Z".parse().unwrap();
//! let world = fixtures::world(now);
//! assert_eq!(world.projects().count(), 6);
//! assert_eq!(world.pending().count(), 2, "two agents wait for permission");
//! ```

use gc_domain::event::DomainEvent;
use gc_domain::host::Host;
use gc_domain::id::{HostId, MemberId, MessageId, PermissionId, ProjectId};
use gc_domain::member::{Agent, AgentRole, Member, MemberKind, Presence};
use gc_domain::message::{
    Chat, Content, Event, Message, PermissionRequest, PermissionState, Source,
};
use gc_domain::project::{CiState, Project};
use gc_domain::room::{DirectId, RoomId};
use gc_domain::world::World;
use jiff::{SignedDuration, Timestamp};

/// The person using the app.
pub fn me() -> MemberId {
    MemberId::new("pedro")
}

/// The fixture world at `now`.
pub fn world(now: Timestamp) -> World {
    events(now).into_iter().collect()
}

/// The events that build [`world`], in order.
pub fn events(now: Timestamp) -> Vec<DomainEvent> {
    let mut b = Builder::new(now);

    for (host, online) in [("arrakis", true), ("caladan", true), ("imperium", true)] {
        b.push(DomainEvent::HostUpserted(Host {
            id: HostId::new(host),
            online,
        }));
    }

    for (project, branch, ci) in [
        ("ground-control", "main", CiState::Passing),
        ("claude-mesh", "fix/tail-race", CiState::Failing),
        ("airshell", "main", CiState::Passing),
        ("nix-darwin", "main", CiState::Running),
        ("crush_ui", "main", CiState::Unknown),
        ("groundcontrol.nvim", "main", CiState::Passing),
    ] {
        b.push(DomainEvent::ProjectUpserted(Project {
            id: ProjectId::new(project),
            branch: Some(branch.into()),
            ci,
        }));
        b.join(project, "pedro");
        b.agent(
            &format!("coord-{project}"),
            "coordinator",
            "arrakis",
            AgentRole::Coordinator,
            Presence::Idle,
        );
        b.join(project, &format!("coord-{project}"));
    }

    b.human("pedro", "Pedro", "pplanel");
    b.human("ana", "Ana", "ana");
    b.agent(
        "liet",
        "Liet",
        "arrakis",
        AgentRole::HostAgent,
        Presence::Working,
    );
    b.agent(
        "duncan",
        "Duncan",
        "caladan",
        AgentRole::HostAgent,
        Presence::Working,
    );
    b.agent(
        "thufir",
        "Thufir",
        "imperium",
        AgentRole::HostAgent,
        Presence::Idle,
    );
    b.agent(
        "rooms",
        "rooms",
        "arrakis",
        AgentRole::Worker,
        Presence::Working,
    );
    b.agent(
        "tail-fix",
        "tail-fix",
        "caladan",
        AgentRole::Worker,
        Presence::Waiting,
    );
    for (project, member) in [
        ("ground-control", "liet"),
        ("ground-control", "rooms"),
        ("nix-darwin", "liet"),
        ("claude-mesh", "duncan"),
        ("claude-mesh", "tail-fix"),
        ("airshell", "thufir"),
    ] {
        b.join(project, member);
    }

    b.event(
        "airshell",
        50,
        Source::GitHub,
        "PR #25 merged: AIR-57 crate split",
    );
    b.event(
        "nix-darwin",
        40,
        Source::Git,
        "pedro pushed 2 commits to main",
    );
    b.event("nix-darwin", 38, Source::Ci, "darwin-rebuild check running");
    b.chat(
        "ground-control",
        30,
        "pedro",
        "@coordinator let's start the room screen",
    );
    b.chat(
        "ground-control",
        29,
        "coord-ground-control",
        "Dispatched rooms on arrakis for HGR-220.",
    );
    b.event(
        "claude-mesh",
        25,
        Source::Ci,
        "#38 cargo test failed on aarch64-darwin",
    );
    b.event(
        "airshell",
        20,
        Source::Linear,
        "AIR-61 moved to In Progress",
    );
    b.direct(
        "ana",
        15,
        "ana",
        "Can you look at the airshell pairing doc when you have a minute?",
    );
    b.event(
        "ground-control",
        12,
        Source::GitHub,
        "PR #4 opened: room screen skeleton",
    );
    b.chat(
        "claude-mesh",
        6,
        "duncan",
        "Looking at the tail race in sync.rs",
    );
    b.chat(
        "ground-control",
        4,
        "liet",
        "Domain crate is in; presenters next.",
    );
    b.permission(
        "claude-mesh",
        2,
        "tail-fix",
        "Bash",
        "cargo test -p claude-mesh sync::tail",
    );
    b.permission(
        "ground-control",
        1,
        "rooms",
        "Edit",
        "crates/gc-app/src/view.rs",
    );

    b.read("nix-darwin");
    b.read("airshell");
    b.events
}

/// Accumulates events, handing out increasing message and permission ids.
struct Builder {
    now: Timestamp,
    events: Vec<DomainEvent>,
    next_id: u64,
}

impl Builder {
    fn new(now: Timestamp) -> Self {
        Self {
            now,
            events: Vec::new(),
            next_id: 1,
        }
    }

    fn push(&mut self, event: DomainEvent) {
        self.events.push(event);
    }

    fn next(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn human(&mut self, id: &str, name: &str, handle: &str) {
        self.push(DomainEvent::MemberUpserted(Member {
            id: MemberId::new(id),
            name: name.into(),
            kind: MemberKind::Human {
                handle: handle.into(),
            },
        }));
    }

    fn agent(&mut self, id: &str, name: &str, host: &str, role: AgentRole, presence: Presence) {
        self.push(DomainEvent::MemberUpserted(Member {
            id: MemberId::new(id),
            name: name.into(),
            kind: MemberKind::Agent(Agent {
                host: HostId::new(host),
                role,
                presence,
            }),
        }));
    }

    fn join(&mut self, project: &str, member: &str) {
        self.push(DomainEvent::Joined {
            room: project_room(project),
            member: MemberId::new(member),
        });
    }

    fn post(&mut self, room: RoomId, minutes_ago: i64, content: Content) {
        let message = Message {
            id: MessageId::new(self.next()),
            at: self.now - SignedDuration::from_mins(minutes_ago),
            content,
        };
        self.push(DomainEvent::Posted { room, message });
    }

    fn chat(&mut self, project: &str, minutes_ago: i64, from: &str, text: &str) {
        self.post(project_room(project), minutes_ago, chat(from, text));
    }

    fn direct(&mut self, with: &str, minutes_ago: i64, from: &str, text: &str) {
        let room = RoomId::Direct(DirectId::between(me(), MemberId::new(with)));
        self.push(DomainEvent::Joined {
            room: room.clone(),
            member: MemberId::new(with),
        });
        self.push(DomainEvent::Joined {
            room: room.clone(),
            member: me(),
        });
        self.post(room, minutes_ago, chat(from, text));
    }

    fn event(&mut self, project: &str, minutes_ago: i64, source: Source, text: &str) {
        let content = Content::Event(Event {
            source,
            text: text.into(),
        });
        self.post(project_room(project), minutes_ago, content);
    }

    fn permission(
        &mut self,
        project: &str,
        minutes_ago: i64,
        from: &str,
        tool: &str,
        summary: &str,
    ) {
        let content = Content::Permission(PermissionRequest {
            id: PermissionId::new(self.next()),
            from: MemberId::new(from),
            tool: tool.into(),
            summary: summary.into(),
            state: PermissionState::Pending,
        });
        self.post(project_room(project), minutes_ago, content);
    }

    /// Marks everything posted so far in `project`'s room as read by [`me`].
    fn read(&mut self, project: &str) {
        let room = project_room(project);
        let last = self.events.iter().rev().find_map(|e| match e {
            DomainEvent::Posted { room: r, message } if *r == room => Some(message.id.clone()),
            _ => None,
        });
        if let Some(up_to) = last {
            self.push(DomainEvent::Read {
                room,
                member: me(),
                up_to,
            });
        }
    }
}

fn project_room(project: &str) -> RoomId {
    RoomId::Project(ProjectId::new(project))
}

fn chat(from: &str, text: &str) -> Content {
    Content::Chat(Chat {
        from: MemberId::new(from),
        text: text.into(),
        mentions: mentions(text),
    })
}

/// The `@names` in `text`, as member ids.
fn mentions(text: &str) -> Vec<MemberId> {
    text.split_whitespace()
        .filter_map(|word| word.strip_prefix('@'))
        .map(|name| name.trim_end_matches(|c: char| !c.is_alphanumeric() && c != '-'))
        .map(MemberId::new)
        .collect()
}
