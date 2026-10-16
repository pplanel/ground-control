//! Everything known, as a fold over [`DomainEvent`]s.

use std::collections::{BTreeMap, BTreeSet};

use crate::event::DomainEvent;
use crate::host::Host;
use crate::id::{HostId, MemberId, MessageId, ProjectId};
use crate::member::Member;
use crate::message::{About, Content, Message, PermissionRequest, PermissionState};
use crate::project::Project;
use crate::room::{DirectId, Room};

/// Hosts, projects, members, and every message in one log.
///
/// The world only changes through [`World::apply`]. It is also a
/// collection of events: build one with `collect`, add a batch with
/// `extend`. Rooms are [`Room`] queries over its messages.
///
/// ```
/// use gc_domain::event::DomainEvent;
/// use gc_domain::id::{MemberId, MessageId, ProjectId};
/// use gc_domain::message::{About, Chat, Content, Message};
/// use gc_domain::room::Room;
/// use gc_domain::world::World;
///
/// let project = ProjectId::new("ground-control");
/// let world: World = [DomainEvent::Posted(Message {
///     id: MessageId::new(1u64),
///     at: "2026-10-16T12:00:00Z".parse().unwrap(),
///     about: About::Project(project.clone()),
///     content: Content::Chat(Chat { from: MemberId::new("liet"), text: "hi".into(), mentions: vec![] }),
/// })]
/// .into_iter()
/// .collect();
///
/// assert_eq!(world.messages(&Room::Project(project)).count(), 1);
/// assert_eq!(world.unread(&Room::Alerts, &MemberId::new("pedro")).count(), 0);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct World {
    hosts: BTreeMap<HostId, Host>,
    projects: BTreeMap<ProjectId, Project>,
    members: BTreeMap<MemberId, Member>,
    joined: BTreeMap<ProjectId, BTreeSet<MemberId>>,
    messages: Vec<Message>,
    read: BTreeMap<(MemberId, Room), MessageId>,
}

impl World {
    /// Folds one event into the world.
    ///
    /// Events may arrive in any order from several sources, so `apply`
    /// never fails: an event about an unknown agent or request changes
    /// nothing, and a read marker never moves back.
    pub fn apply(&mut self, event: DomainEvent) {
        match event {
            DomainEvent::Snapshot(world) => *self = *world,
            DomainEvent::HostUpserted(host) => {
                self.hosts.insert(host.id.clone(), host);
            }
            DomainEvent::ProjectUpserted(project) => {
                self.projects.insert(project.id.clone(), project);
            }
            DomainEvent::CiChanged { project, ci } => {
                if let Some(project) = self.projects.get_mut(&project) {
                    project.ci = ci;
                }
            }
            DomainEvent::MemberUpserted(member) => {
                self.members.insert(member.id.clone(), member);
            }
            DomainEvent::Joined { project, member } => {
                self.joined.entry(project).or_default().insert(member);
            }
            DomainEvent::PresenceChanged { member, presence } => {
                if let Some(agent) = self.members.get_mut(&member).and_then(Member::agent_mut) {
                    agent.presence = presence;
                }
            }
            DomainEvent::Posted(message) => self.messages.push(message),
            DomainEvent::PermissionResolved {
                permission,
                decision,
            } => {
                let request = self.messages.iter_mut().find_map(|m| match &mut m.content {
                    Content::Permission(request) if request.id == permission => Some(request),
                    _ => None,
                });
                if let Some(request) = request {
                    request.state = decision.outcome();
                }
            }
            DomainEvent::Read {
                room,
                member,
                up_to,
            } => {
                let marker = self
                    .read
                    .entry((member, room))
                    .or_insert_with(|| up_to.clone());
                if up_to > *marker {
                    *marker = up_to;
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

    /// All members, by id.
    pub fn members(&self) -> impl Iterator<Item = &Member> {
        self.members.values()
    }

    /// One member.
    pub fn member(&self, id: &MemberId) -> Option<&Member> {
        self.members.get(id)
    }

    /// The members who joined `project`, known ones only.
    pub fn members_of(&self, project: &ProjectId) -> impl Iterator<Item = &Member> {
        self.joined
            .get(project)
            .into_iter()
            .flatten()
            .filter_map(|id| self.members.get(id))
    }

    /// Every message, in arrival order; `rev` walks back from the newest.
    pub fn all_messages(&self) -> impl DoubleEndedIterator<Item = &Message> {
        self.messages.iter()
    }

    /// The messages `room` shows, in arrival order; `rev` walks back from
    /// the newest.
    pub fn messages<'a>(&'a self, room: &'a Room) -> impl DoubleEndedIterator<Item = &'a Message> {
        self.messages.iter().filter(move |m| room.matches(m))
    }

    /// Messages in `room` that `member` hasn't seen, leaving out what they
    /// wrote.
    pub fn unread<'a>(
        &'a self,
        room: &'a Room,
        member: &'a MemberId,
    ) -> impl Iterator<Item = &'a Message> {
        let seen = self.read.get(&(member.clone(), room.clone()));
        self.messages(room)
            .filter(move |m| seen.is_none_or(|seen| m.id > *seen))
            .filter(move |m| m.content.author() != Some(member))
    }

    /// Undecided permission requests, in `room` or everywhere, with their
    /// messages.
    pub fn pending<'a>(
        &'a self,
        room: Option<&'a Room>,
    ) -> impl Iterator<Item = (&'a Message, &'a PermissionRequest)> {
        self.messages
            .iter()
            .filter(move |m| room.is_none_or(|room| room.matches(m)))
            .filter_map(|m| match &m.content {
                Content::Permission(request) if request.state == PermissionState::Pending => {
                    Some((m, request))
                }
                _ => None,
            })
    }

    /// The direct conversations `member` takes part in, by id.
    pub fn directs<'a>(&'a self, member: &'a MemberId) -> impl Iterator<Item = &'a DirectId> {
        let ids: BTreeSet<&DirectId> = self
            .messages
            .iter()
            .filter_map(|m| match &m.about {
                About::Direct(direct) if direct.other(member).is_some() => Some(direct),
                _ => None,
            })
            .collect();
        ids.into_iter()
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
