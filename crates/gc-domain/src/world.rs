//! Everything known, as a fold over [`DomainEvent`]s.

use std::collections::BTreeMap;

use crate::event::DomainEvent;
use crate::host::Host;
use crate::id::{HostId, MemberId, ProjectId};
use crate::member::{Member, MemberKind};
use crate::message::{Message, PermissionRequest};
use crate::project::Project;
use crate::room::{Room, RoomId};

/// Hosts, projects, members and rooms.
///
/// The world only changes through [`World::apply`]. It is also a
/// collection of events: build one with `collect`, add a batch with
/// `extend`.
///
/// ```
/// use gc_domain::event::DomainEvent;
/// use gc_domain::id::ProjectId;
/// use gc_domain::project::{CiState, Project};
/// use gc_domain::room::RoomId;
/// use gc_domain::world::World;
///
/// let id = ProjectId::new("ground-control");
/// let world: World = [DomainEvent::ProjectUpserted(Project {
///     id: id.clone(),
///     branch: Some("main".into()),
///     ci: CiState::Passing,
/// })]
/// .into_iter()
/// .collect();
///
/// assert_eq!(world.projects().count(), 1);
/// assert!(world.room(&RoomId::Project(id)).is_some(), "a project comes with its room");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct World {
    hosts: BTreeMap<HostId, Host>,
    projects: BTreeMap<ProjectId, Project>,
    members: BTreeMap<MemberId, Member>,
    rooms: BTreeMap<RoomId, Room>,
}

impl World {
    /// Folds one event into the world.
    ///
    /// Events may arrive in any order from several sources, so `apply`
    /// never fails: a message or a join for a room not seen yet creates the
    /// room, and an event about an unknown agent or request changes nothing.
    pub fn apply(&mut self, event: DomainEvent) {
        match event {
            DomainEvent::Snapshot(world) => *self = *world,
            DomainEvent::HostUpserted(host) => {
                self.hosts.insert(host.id.clone(), host);
            }
            DomainEvent::ProjectUpserted(project) => {
                self.rooms
                    .entry(RoomId::Project(project.id.clone()))
                    .or_default();
                self.projects.insert(project.id.clone(), project);
            }
            DomainEvent::MemberUpserted(member) => {
                self.members.insert(member.id.clone(), member);
            }
            DomainEvent::Joined { room, member } => {
                self.rooms.entry(room).or_default().join(member)
            }
            DomainEvent::PresenceChanged { member, presence } => {
                if let Some(Member {
                    kind: MemberKind::Agent(agent),
                    ..
                }) = self.members.get_mut(&member)
                {
                    agent.presence = presence;
                }
            }
            DomainEvent::Posted { room, message } => {
                self.rooms.entry(room).or_default().post(message)
            }
            DomainEvent::PermissionResolved {
                permission,
                decision,
            } => {
                // A request lives in exactly one room; stop at the first.
                let _ = self
                    .rooms
                    .values_mut()
                    .any(|room| room.resolve(&permission, decision));
            }
            DomainEvent::Read {
                room,
                member,
                up_to,
            } => {
                if let Some(room) = self.rooms.get_mut(&room) {
                    room.mark_read(member, up_to);
                }
            }
        }
    }

    /// All machines, by id.
    pub fn hosts(&self) -> impl Iterator<Item = &Host> {
        self.hosts.values()
    }

    /// All projects, by id.
    pub fn projects(&self) -> impl Iterator<Item = &Project> {
        self.projects.values()
    }

    /// One project.
    pub fn project(&self, id: &ProjectId) -> Option<&Project> {
        self.projects.get(id)
    }

    /// One member.
    pub fn member(&self, id: &MemberId) -> Option<&Member> {
        self.members.get(id)
    }

    /// All rooms, project rooms first.
    pub fn rooms(&self) -> impl Iterator<Item = (&RoomId, &Room)> {
        self.rooms.iter()
    }

    /// One room.
    pub fn room(&self, id: &RoomId) -> Option<&Room> {
        self.rooms.get(id)
    }

    /// Every undecided permission request, with its room and message.
    pub fn pending(&self) -> impl Iterator<Item = (&RoomId, &Message, &PermissionRequest)> {
        self.rooms
            .iter()
            .flat_map(|(id, room)| room.pending().map(move |(m, r)| (id, m, r)))
    }
}

impl Extend<DomainEvent> for World {
    fn extend<I: IntoIterator<Item = DomainEvent>>(&mut self, events: I) {
        events.into_iter().for_each(|event| self.apply(event));
    }
}

impl FromIterator<DomainEvent> for World {
    fn from_iter<I: IntoIterator<Item = DomainEvent>>(events: I) -> Self {
        let mut world = Self::default();
        world.extend(events);
        world
    }
}
