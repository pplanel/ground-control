//! A believable starting world, as the events that build it.
//!
//! Everything is relative to a `now` passed in, so the prototype shows
//! "4m ago" when it starts and tests stay stable with a fixed time.
//!
//! ```
//! use gc_backend::mock::fixtures;
//! use gc_domain::room::Room;
//!
//! let now = "2026-10-16T12:00:00Z".parse().unwrap();
//! let world = fixtures::world(now);
//! assert_eq!(world.projects().count(), 6);
//! assert_eq!(world.pending(None).count(), 2, "two agents wait for permission");
//! assert_eq!(world.messages(&Room::Alerts).count(), 4, "two requests, a failed run, a host down");
//! ```

use std::path::PathBuf;

use gc_domain::event::DomainEvent;
use gc_domain::host::Host;
use gc_domain::id::SignalId;
use gc_domain::id::{HostId, MemberId, MessageId, PermissionId, ProjectId};
use gc_domain::member::{Agent, AgentRole, Member, MemberKind, Presence, Provider};
use gc_domain::message::{
    About, Chat, Content, Event, Level, Message, PermissionRequest, PermissionState, Source,
    mentions,
};
use gc_domain::project::{Commit, Divergence, Project, WorkingCopy};
use gc_domain::signal::Subject;

use crate::github::CiState;
use gc_domain::room::{DirectId, Room};
use gc_domain::world::World;
use jiff::{SignedDuration, Timestamp};

/// Where the fixture projects' working copies are, each in the directory
/// of its name.
pub const SOURCES: &str = "/Users/pplanel/src/pplanel";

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

    for (host, online) in [("arrakis", true), ("caladan", true), ("imperium", false)] {
        b.push(DomainEvent::HostUpserted {
            host: Host {
                id: HostId::new(host),
                online,
            },
            at: b.since,
        });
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
        Presence::Waiting,
    );
    b.agent(
        "tail-fix",
        "tail-fix",
        "caladan",
        AgentRole::Worker,
        Presence::Waiting,
    );

    // Branch, commits ahead and behind upstream (none: no upstream),
    // files changed, agents' worktrees, and CI.
    for (project, branch, upstream, dirty, worktrees, ci) in [
        (
            "ground-control",
            "main",
            Some((2, 0)),
            3,
            2,
            CiState::Passing,
        ),
        (
            "claude-mesh",
            "fix/tail-race",
            Some((9, 1)),
            2,
            1,
            CiState::Failing,
        ),
        ("airshell", "main", Some((0, 0)), 0, 0, CiState::Passing),
        ("nix-darwin", "main", Some((0, 3)), 1, 0, CiState::Running),
        ("crush_ui", "main", None, 0, 0, CiState::Unknown),
        (
            "groundcontrol.nvim",
            "main",
            Some((0, 0)),
            0,
            0,
            CiState::Passing,
        ),
    ] {
        b.push(DomainEvent::ProjectUpserted {
            project: Project {
                branch: Some(branch.into()),
                path: Some(PathBuf::from(SOURCES).join(project)),
                repository: Some(format!("pplanel/{project}")),
                git: Some(WorkingCopy {
                    upstream: upstream.map(|(ahead, behind)| Divergence { ahead, behind }),
                    dirty,
                    worktrees,
                }),
                description: description(project).map(String::from),
                commits: commits(project)
                    .iter()
                    .map(|(id, minutes_ago, subject)| Commit {
                        id: (*id).into(),
                        subject: (*subject).into(),
                        at: now - SignedDuration::from_mins(*minutes_ago),
                    })
                    .collect(),
                ..Project::new(ProjectId::new(project))
            },
            at: b.since,
        });
        b.push(DomainEvent::Signal {
            subject: Subject::Project(ProjectId::new(project)),
            signal: SignalId::new("github.ci"),
            value: ci.value(),
            at: b.since,
        });
        let coordinator = format!("coord-{project}");
        b.agent(
            &coordinator,
            "coordinator",
            "arrakis",
            AgentRole::Coordinator,
            Presence::Idle,
        );
        b.join(project, "pedro");
        b.join(project, &coordinator);
    }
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
        project("airshell"),
        50,
        Source::GitHub,
        Level::Info,
        "PR #25 merged: AIR-57 crate split",
    );
    b.event(
        project("nix-darwin"),
        40,
        Source::Git,
        Level::Info,
        "pedro pushed 2 commits to main",
    );
    b.event(
        project("nix-darwin"),
        38,
        Source::Ci,
        Level::Info,
        "darwin-rebuild check running",
    );
    b.chat(
        project("ground-control"),
        30,
        "pedro",
        "@coordinator let's start the room screen",
    );
    b.chat(
        project("ground-control"),
        29,
        "coord-ground-control",
        "Dispatched rooms on arrakis for HGR-220.",
    );
    b.event(
        project("claude-mesh"),
        25,
        Source::Ci,
        Level::Alert,
        "#38 cargo test failed on aarch64-darwin",
    );
    b.event(
        project("airshell"),
        20,
        Source::Linear,
        Level::Info,
        "AIR-61 moved to In Progress",
    );
    b.event(
        host("imperium"),
        18,
        Source::Host,
        Level::Alert,
        "imperium stopped answering",
    );
    b.chat(
        direct("ana"),
        15,
        "ana",
        "Can you look at the airshell pairing doc when you have a minute?",
    );
    b.event(
        project("ground-control"),
        12,
        Source::GitHub,
        Level::Info,
        "PR #4 opened: room screen skeleton",
    );
    b.chat(
        project("claude-mesh"),
        6,
        "duncan",
        "Looking at the tail race in sync.rs",
    );
    b.chat(
        project("ground-control"),
        4,
        "liet",
        "Domain crate is in; presenters next.",
    );
    b.permission(
        project("claude-mesh"),
        2,
        "tail-fix",
        "Bash",
        "cargo test -p claude-mesh sync::tail",
    );
    b.permission(
        project("ground-control"),
        1,
        "rooms",
        "Edit",
        "crates/gc-app/src/view.rs",
    );

    b.read(Room::Project(ProjectId::new("nix-darwin")));
    b.read(Room::Project(ProjectId::new("airshell")));
    b.events
}

/// What `project`'s README says it is.
fn description(project: &str) -> Option<&'static str> {
    Some(match project {
        "ground-control" => {
            "A terminal **command center** shaped like a chat lobby. Every project is a \
             room, its control room: what it is, who works on it and what waits for you, \
             with a tab per plugged connector."
        }
        "claude-mesh" => {
            "Keeps Claude Code's sessions, memory, plans and history the same on every \
             Mac, over `airshell`."
        }
        "airshell" => "SSH between nearby Macs over AWDL, with no network in between.",
        "nix-darwin" => {
            "Pedro's Macs as code: packages, services and Claude Code, rolled out by \
             `nix-sync`."
        }
        "crush_ui" => "Crush's look ported to ratatui, proven cell by cell by golden tests.",
        _ => return None,
    })
}

/// `project`'s last commits, newest first: hash, minutes ago, subject.
fn commits(project: &str) -> &'static [(&'static str, i64, &'static str)] {
    match project {
        "ground-control" => &[
            (
                "82aaab5",
                35,
                "Connectors declare their pages as data: blocks the app knows how to draw",
            ),
            ("da81a9d", 95, "A tab's body is a page: blocks in regions"),
            ("521e66d", 140, "Shift-L and shift-H walk a project's tabs"),
            ("6840ac9", 190, "Reading a working copy takes no lock"),
        ],
        "claude-mesh" => &[
            ("3f1c2e9", 22, "Tail reads wait for the writer's flush"),
            (
                "b7d04a1",
                80,
                "Peers retry with backoff when airshell is down",
            ),
            ("19e8c5f", 1_500, "Plans sync like memory"),
        ],
        "airshell" => &[("c0ffee1", 50, "AIR-57: split the crate in three")],
        "nix-darwin" => &[
            ("5a6b7c8", 40, "Bump claude-code-nix"),
            ("9d8e7f6", 41, "nix-sync health checks cover cloudflared"),
        ],
        _ => &[],
    }
}

fn project(id: &str) -> About {
    About::Project(ProjectId::new(id))
}

fn host(id: &str) -> About {
    About::Host(HostId::new(id))
}

fn direct(with: &str) -> About {
    About::Direct(DirectId::between(me(), MemberId::new(with)))
}

/// Accumulates events, handing out increasing message and permission ids.
struct Builder {
    now: Timestamp,
    /// When the machines, projects and members were last reported: an
    /// hour before `now`, before every message.
    since: Timestamp,
    events: Vec<DomainEvent>,
    next_id: u64,
}

impl Builder {
    fn new(now: Timestamp) -> Self {
        Self {
            now,
            since: now - SignedDuration::from_hours(1),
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
        let at = self.since;
        self.push(DomainEvent::MemberUpserted {
            member: Member {
                id: MemberId::new(id),
                name: name.into(),
                kind: MemberKind::Human {
                    handle: handle.into(),
                },
            },
            at,
        });
    }

    fn agent(&mut self, id: &str, name: &str, host: &str, role: AgentRole, presence: Presence) {
        let at = self.since;
        self.push(DomainEvent::MemberUpserted {
            member: Member {
                id: MemberId::new(id),
                name: name.into(),
                kind: MemberKind::Agent(Agent {
                    host: HostId::new(host),
                    role,
                    presence,
                    provider: Some(Provider::Claude),
                }),
            },
            at,
        });
    }

    fn join(&mut self, project: &str, member: &str) {
        self.push(DomainEvent::Joined {
            project: ProjectId::new(project),
            member: MemberId::new(member),
        });
    }

    fn post(&mut self, about: About, minutes_ago: i64, content: Content) {
        let message = Message {
            id: MessageId::new(self.next()),
            at: self.now - SignedDuration::from_mins(minutes_ago),
            about,
            content,
        };
        self.push(DomainEvent::Posted(message));
    }

    fn chat(&mut self, about: About, minutes_ago: i64, from: &str, text: &str) {
        let content = Content::Chat(Chat {
            from: MemberId::new(from),
            text: text.into(),
            mentions: mentions(text),
        });
        self.post(about, minutes_ago, content);
    }

    fn event(&mut self, about: About, minutes_ago: i64, source: Source, level: Level, text: &str) {
        self.post(
            about,
            minutes_ago,
            Content::Event(Event {
                source,
                text: text.into(),
                level,
            }),
        );
    }

    fn permission(
        &mut self,
        about: About,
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
        self.post(about, minutes_ago, content);
    }

    /// Marks everything posted so far in `room` as seen by [`me`].
    fn read(&mut self, room: Room) {
        let last = self.events.iter().rev().find_map(|e| match e {
            DomainEvent::Posted(message) if room.matches(message) => Some(message.id.clone()),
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
