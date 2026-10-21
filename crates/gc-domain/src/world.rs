//! Everything known, as a fold over [`DomainEvent`]s.
//!
//! Events come from several sources, and not in the order things
//! happened, so the world is a function of the set of events it has
//! seen, not of their order: any order of the same events folds into the
//! same world. Each kind of fact merges in a way that doesn't care about
//! order:
//!
//! - state (a machine, a project, a group room, a member, a presence, a signal, what a
//!   page shows, a session's runtime, a task, an agent's processes, a
//!   project's worktrees, what it cost) keeps the fact that was true latest; at the same
//!   moment, the greater value, so a tie is settled the same way everywhere;
//! - a member a source only infers gives way to the member a source that
//!   knows it upserts, whichever arrived first;
//! - presence is kept apart from the member it belongs to, and signals
//!   apart from their subjects, so a change that arrives before what it
//!   changes isn't lost;
//! - messages are kept by id, so they are listed in id order and a
//!   message delivered twice is kept once;
//! - permission decisions are kept by request, so a decision that
//!   arrives before its request still applies; of two conflicting
//!   decisions, Deny wins;
//! - a tool call's output is kept by call, so one that arrives before
//!   the call still applies;
//! - memberships only grow, and read markers only move forward;
//! - questions are kept by id, and an answer closes one even if it
//!   arrives first.
//!
//! Nothing is ever removed: there are no deletions yet.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use jiff::Timestamp;

use crate::cost::Spend;
use crate::event::DomainEvent;
use crate::form::Question;
use crate::host::Host;
use crate::id::{
    GroupId, HostId, MemberId, MessageId, PageId, PermissionId, ProjectId, QuestionId, SignalId,
    ToolCallId,
};
use crate::member::{Member, MemberKind, Presence};
use crate::message::{
    About, Content, Decision, Message, PermissionRequest, PermissionState, ToolOutput,
};
use crate::page::PageContent;
use crate::project::Project;
use crate::room::{DirectId, Group, Room};
use crate::runtime::{Known, Process, Runtime, Task, Worktree};
use crate::signal::{Subject, Value};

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
    hosts: BTreeMap<HostId, Latest<Host>>,
    projects: BTreeMap<ProjectId, Latest<Project>>,
    groups: BTreeMap<GroupId, Latest<Group>>,
    signals: BTreeMap<(Subject, SignalId), Latest<Value>>,
    pages: BTreeMap<(Subject, PageId), Latest<PageContent>>,
    members: BTreeMap<MemberId, Latest<Member>>,
    /// Members as sources that don't know them guess them: shown only
    /// while no source that knows them has upserted them.
    inferred: BTreeMap<MemberId, Latest<Member>>,
    presence: BTreeMap<MemberId, Latest<Presence>>,
    joined: BTreeMap<ProjectId, BTreeSet<MemberId>>,
    /// What members are writing, and where.
    drafts: BTreeMap<MemberId, Latest<(About, String)>>,
    messages: BTreeMap<MessageId, Message>,
    decisions: BTreeMap<PermissionId, Decision>,
    withdrawn: BTreeSet<PermissionId>,
    /// What tool calls gave back, by call.
    outputs: BTreeMap<ToolCallId, ToolOutput>,
    questions: BTreeMap<QuestionId, Question>,
    answered: BTreeSet<QuestionId>,
    read: BTreeMap<(MemberId, Room), MessageId>,
    /// Sessions' runtimes, by member.
    runtimes: BTreeMap<MemberId, Latest<Runtime>>,
    /// Subagents and background commands, by session and id.
    tasks: BTreeMap<(MemberId, ToolCallId), Latest<Task>>,
    /// The processes under each agent's own.
    processes: BTreeMap<MemberId, Latest<Vec<Process>>>,
    /// Each project's worktrees.
    worktrees: BTreeMap<ProjectId, Latest<Vec<Worktree>>>,
    /// What each project's agents have spent.
    spend: BTreeMap<ProjectId, Latest<Spend>>,
    /// Members as shown: with their latest presence.
    shown_members: BTreeMap<MemberId, Member>,
}

/// A fact and when it was true.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Latest<T> {
    at: Timestamp,
    value: T,
}

/// Keeps under `key` whichever of what is there and `value` was true
/// latest, or at the same moment, the greater one.
fn keep_latest<K: Ord, T: Ord>(map: &mut BTreeMap<K, Latest<T>>, key: K, at: Timestamp, value: T) {
    let new = Latest { at, value };
    match map.get_mut(&key) {
        Some(old) if (&old.at, &old.value) >= (&new.at, &new.value) => {}
        Some(old) => *old = new,
        None => {
            map.insert(key, new);
        }
    }
}

impl World {
    /// Folds one event into the world.
    ///
    /// `apply` never fails: an event about something unknown is kept for
    /// when it shows up, or changes nothing, and the order events arrive
    /// in doesn't matter (see the module docs).
    pub fn apply(&mut self, event: DomainEvent) {
        match event {
            DomainEvent::Snapshot(world) => self.merge(*world),
            DomainEvent::HostUpserted { host, at } => {
                keep_latest(&mut self.hosts, host.id.clone(), at, host);
            }
            DomainEvent::ProjectUpserted { project, at } => {
                keep_latest(&mut self.projects, project.id.clone(), at, project);
            }
            DomainEvent::GroupUpserted { group, at } => {
                keep_latest(&mut self.groups, group.id.clone(), at, group);
            }
            DomainEvent::Signal {
                subject,
                signal,
                value,
                at,
            } => keep_latest(&mut self.signals, (subject, signal), at, value),
            DomainEvent::Page {
                subject,
                page,
                content,
                at,
            } => keep_latest(&mut self.pages, (subject, page), at, content),
            DomainEvent::MemberUpserted { member, at } => {
                let id = member.id.clone();
                if let Some(agent) = member.agent() {
                    keep_latest(&mut self.presence, id.clone(), at, agent.presence.clone());
                }
                keep_latest(&mut self.members, id.clone(), at, member);
                self.show_member(&id);
            }
            DomainEvent::MemberInferred { member, at } => {
                let id = member.id.clone();
                if let Some(agent) = member.agent() {
                    keep_latest(&mut self.presence, id.clone(), at, agent.presence.clone());
                }
                keep_latest(&mut self.inferred, id.clone(), at, member);
                self.show_member(&id);
            }
            DomainEvent::PresenceChanged {
                member,
                presence,
                at,
            } => {
                keep_latest(&mut self.presence, member.clone(), at, presence);
                self.show_member(&member);
            }
            DomainEvent::Typing {
                about,
                member,
                text,
                at,
            } => {
                keep_latest(&mut self.drafts, member, at, (about, text));
            }
            DomainEvent::Joined { project, member } => {
                self.joined.entry(project).or_default().insert(member);
            }
            DomainEvent::Posted(message) => self.post(message),
            DomainEvent::PermissionResolved {
                permission,
                decision,
            } => self.decide(permission, decision),
            DomainEvent::Read {
                room,
                member,
                up_to,
            } => self.read(room, member, up_to),
            DomainEvent::PermissionWithdrawn { permission } => {
                self.withdrawn.insert(permission.clone());
                self.settle(&permission);
            }
            DomainEvent::ToolFinished { call, output } => {
                self.outputs.insert(call.clone(), output);
                self.finish(&call);
            }
            DomainEvent::Asked(question) => {
                self.questions
                    .entry(question.id.clone())
                    .or_insert(question);
            }
            DomainEvent::Answered { question } => {
                self.answered.insert(question);
            }
            DomainEvent::RuntimeChanged { runtime, at } => {
                keep_latest(&mut self.runtimes, runtime.member.clone(), at, *runtime);
            }
            DomainEvent::TaskChanged { task, at } => {
                let key = (task.session.clone(), task.id.clone());
                keep_latest(&mut self.tasks, key, at, *task);
            }
            DomainEvent::ProcessesChanged {
                member,
                processes,
                at,
            } => keep_latest(&mut self.processes, member, at, processes),
            DomainEvent::WorktreesChanged {
                project,
                worktrees,
                at,
            } => keep_latest(&mut self.worktrees, project, at, worktrees),
            DomainEvent::SpendChanged { project, spend, at } => {
                keep_latest(&mut self.spend, project, at, *spend);
            }
        }
    }

    /// Folds in everything `other` knows, as if its facts arrived one by
    /// one.
    fn merge(&mut self, other: World) {
        for (id, Latest { at, value }) in other.hosts {
            keep_latest(&mut self.hosts, id, at, value);
        }
        for (id, Latest { at, value }) in other.projects {
            keep_latest(&mut self.projects, id, at, value);
        }
        for (id, Latest { at, value }) in other.groups {
            keep_latest(&mut self.groups, id, at, value);
        }
        for (key, Latest { at, value }) in other.signals {
            keep_latest(&mut self.signals, key, at, value);
        }
        for (key, Latest { at, value }) in other.pages {
            keep_latest(&mut self.pages, key, at, value);
        }
        for (id, Latest { at, value }) in other.members {
            keep_latest(&mut self.members, id, at, value);
        }
        for (id, Latest { at, value }) in other.inferred {
            keep_latest(&mut self.inferred, id, at, value);
        }
        for (id, Latest { at, value }) in other.drafts {
            keep_latest(&mut self.drafts, id, at, value);
        }
        for (id, Latest { at, value }) in other.presence {
            keep_latest(&mut self.presence, id, at, value);
        }
        for (project, members) in other.joined {
            self.joined.entry(project).or_default().extend(members);
        }
        for message in other.messages.into_values() {
            self.post(message);
        }
        for (permission, decision) in other.decisions {
            self.decide(permission, decision);
        }
        for permission in other.withdrawn {
            self.withdrawn.insert(permission.clone());
            self.settle(&permission);
        }
        for (call, output) in other.outputs {
            self.outputs.insert(call.clone(), output);
            self.finish(&call);
        }
        for (id, question) in other.questions {
            self.questions.entry(id).or_insert(question);
        }
        self.answered.extend(other.answered);
        for ((member, room), up_to) in other.read {
            self.read(room, member, up_to);
        }
        for (id, Latest { at, value }) in other.runtimes {
            keep_latest(&mut self.runtimes, id, at, value);
        }
        for (key, Latest { at, value }) in other.tasks {
            keep_latest(&mut self.tasks, key, at, value);
        }
        for (id, Latest { at, value }) in other.processes {
            keep_latest(&mut self.processes, id, at, value);
        }
        for (id, Latest { at, value }) in other.worktrees {
            keep_latest(&mut self.worktrees, id, at, value);
        }
        for (id, Latest { at, value }) in other.spend {
            keep_latest(&mut self.spend, id, at, value);
        }
        let members: Vec<_> = self
            .members
            .keys()
            .chain(self.inferred.keys())
            .cloned()
            .collect();
        members.iter().for_each(|id| self.show_member(id));
    }

    /// Keeps `message`, once, with its request settled if a decision or
    /// a withdrawal came first, and its tool call's output if that did.
    fn post(&mut self, message: Message) {
        let request = match &message.content {
            Content::Permission(request) => Some(request.id.clone()),
            _ => None,
        };
        let call = match &message.content {
            Content::Tool(call) => Some(call.id.clone()),
            _ => None,
        };
        self.messages.entry(message.id.clone()).or_insert(message);
        if let Some(request) = request {
            self.settle(&request);
        }
        if let Some(call) = call {
            self.finish(&call);
        }
    }

    /// Gives tool call `call` its output, if both are known.
    fn finish(&mut self, call: &ToolCallId) {
        let Some(output) = self.outputs.get(call) else {
            return;
        };
        let posted = self
            .messages
            .values_mut()
            .find_map(|m| match &mut m.content {
                Content::Tool(posted) if posted.id == *call => Some(posted),
                _ => None,
            });
        if let Some(posted) = posted {
            posted.output = Some(output.clone());
        }
    }

    /// Sets `permission`'s request to what is known of it: its decision,
    /// else withdrawn, else as it was posted.
    fn settle(&mut self, permission: &PermissionId) {
        let state = match self.decisions.get(permission) {
            Some(decision) => Some(decision.outcome()),
            None => self
                .withdrawn
                .contains(permission)
                .then_some(PermissionState::Withdrawn),
        };
        let Some(state) = state else {
            return;
        };
        let request = self
            .messages
            .values_mut()
            .find_map(|m| match &mut m.content {
                Content::Permission(request) if request.id == *permission => Some(request),
                _ => None,
            });
        if let Some(request) = request {
            request.state = state;
        }
    }

    /// Keeps `decision` on `permission`, Deny over Approve, and applies
    /// it to the request if it is known.
    fn decide(&mut self, permission: PermissionId, decision: Decision) {
        let kept = self
            .decisions
            .entry(permission.clone())
            .and_modify(|d| *d = (*d).max(decision))
            .or_insert(decision);
        let _ = kept;
        self.settle(&permission);
    }

    /// Moves `member`'s marker in `room` up to `up_to`, never back.
    fn read(&mut self, room: Room, member: MemberId, up_to: MessageId) {
        let marker = self
            .read
            .entry((member, room))
            .or_insert_with(|| up_to.clone());
        if up_to > *marker {
            *marker = up_to;
        }
    }

    /// Recomputes how member `id` shows: the latest member upserted, else
    /// the latest inferred, and if it is an agent, its latest presence. A
    /// presence for a member not known yet waits for it; a person's
    /// presence is kept but never shown.
    fn show_member(&mut self, id: &MemberId) {
        let Some(member) = self.members.get(id).or_else(|| self.inferred.get(id)) else {
            return;
        };
        let mut shown = member.value.clone();
        if let (Some(agent), Some(presence)) = (shown.agent_mut(), self.presence.get(id)) {
            agent.presence = presence.value.clone();
        }
        self.shown_members.insert(id.clone(), shown);
    }

    /// The latest value of `signal` about `subject`, if one was reported.
    pub fn signal(&self, subject: &Subject, signal: &SignalId) -> Option<&Value> {
        self.signals
            .get(&(subject.clone(), signal.clone()))
            .map(|latest| &latest.value)
    }

    /// What `page` shows about `subject`, as last reported, if it was.
    pub fn page(&self, subject: &Subject, page: &PageId) -> Option<&PageContent> {
        self.pages
            .get(&(subject.clone(), page.clone()))
            .map(|latest| &latest.value)
    }

    /// Questions from connectors not answered yet, oldest id first. An
    /// answer that arrives before its question still closes it.
    pub fn questions(&self) -> impl Iterator<Item = &Question> {
        self.questions
            .values()
            .filter(|q| !self.answered.contains(&q.id))
    }

    /// All machines, by id.
    pub fn hosts(&self) -> impl Iterator<Item = &Host> {
        self.hosts.values().map(|latest| &latest.value)
    }

    /// All projects, by id.
    pub fn projects(&self) -> impl Iterator<Item = &Project> {
        self.projects.values().map(|latest| &latest.value)
    }

    /// All group rooms, by id.
    pub fn groups(&self) -> impl Iterator<Item = &Group> {
        self.groups.values().map(|latest| &latest.value)
    }

    /// One group room.
    pub fn group(&self, id: &GroupId) -> Option<&Group> {
        self.groups.get(id).map(|latest| &latest.value)
    }

    /// One project.
    pub fn project(&self, id: &ProjectId) -> Option<&Project> {
        self.projects.get(id).map(|latest| &latest.value)
    }

    /// All members, by id.
    pub fn members(&self) -> impl Iterator<Item = &Member> {
        self.shown_members.values()
    }

    /// One member.
    pub fn member(&self, id: &MemberId) -> Option<&Member> {
        self.shown_members.get(id)
    }

    /// Member `id`'s name, if a source that knows the member gave it: not
    /// while it is only inferred ([`DomainEvent::MemberInferred`]). What
    /// sources route a mention by.
    pub fn known_name(&self, id: &MemberId) -> Option<&str> {
        self.members
            .get(id)
            .map(|latest| latest.value.name.as_str())
    }

    /// The members who joined `project`, known ones only. An agent known
    /// only by its name (`liet`, as a mesh reports it) gives its place to
    /// a session of it here: an agent of the same name on the same host,
    /// under another id (`claude:liet`). It's the same agent, shown once.
    pub fn members_of(&self, project: &ProjectId) -> impl Iterator<Item = &Member> {
        let here: Vec<&Member> = self
            .joined
            .get(project)
            .into_iter()
            .flatten()
            .filter_map(|id| self.shown_members.get(id))
            .collect();
        let sessions: Vec<(String, HostId)> = here
            .iter()
            .filter(|m| m.here() && !is_by_name(m))
            .filter_map(|m| agent_of(m))
            .collect();
        here.into_iter().filter(move |m| {
            !(is_by_name(m) && agent_of(m).is_some_and(|agent| sessions.contains(&agent)))
        })
    }

    /// Every message, in id order; `rev` walks back from the newest.
    pub fn all_messages(&self) -> impl DoubleEndedIterator<Item = &Message> {
        self.messages.values()
    }

    /// The messages `room` shows, in id order; `rev` walks back from the
    /// newest.
    pub fn messages<'a>(&'a self, room: &'a Room) -> impl DoubleEndedIterator<Item = &'a Message> {
        self.messages.values().filter(move |m| room.matches(m))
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

    /// What members are writing in `about`, before it is a message.
    pub fn drafts<'a>(&'a self, about: &'a About) -> impl Iterator<Item = (&'a MemberId, &'a str)> {
        self.drafts
            .iter()
            .filter_map(move |(member, Latest { value, .. })| {
                let (at, text) = value;
                (at == about && !text.is_empty()).then_some((member, text.as_str()))
            })
    }

    /// Undecided permission requests, in `room` or everywhere, with their
    /// messages.
    pub fn pending<'a>(
        &'a self,
        room: Option<&'a Room>,
    ) -> impl Iterator<Item = (&'a Message, &'a PermissionRequest)> {
        self.messages
            .values()
            .filter(move |m| room.is_none_or(|room| room.matches(m)))
            .filter_map(|m| match &m.content {
                Content::Permission(request) if request.state == PermissionState::Pending => {
                    Some((m, request))
                }
                _ => None,
            })
    }

    /// The runtime of session `member`, if a source told it.
    pub fn runtime(&self, member: &MemberId) -> Option<&Runtime> {
        self.runtimes.get(member).map(|latest| &latest.value)
    }

    /// How much is known about session `member`'s runtime.
    pub fn known(&self, member: &MemberId) -> Known {
        self.runtime(member).map_or(Known::Unknown, |r| r.known)
    }

    /// Every runtime told, by member.
    pub fn runtimes(&self) -> impl Iterator<Item = &Runtime> {
        self.runtimes.values().map(|latest| &latest.value)
    }

    /// The subagents and background commands session `member` started,
    /// by id; running or not.
    pub fn tasks<'a>(&'a self, member: &'a MemberId) -> impl Iterator<Item = &'a Task> {
        self.tasks
            .iter()
            .filter(move |((session, _), _)| session == member)
            .map(|(_, latest)| &latest.value)
    }

    /// The processes under agent `member`'s own, its own first, each
    /// after its parent; none when not told or gone.
    pub fn processes(&self, member: &MemberId) -> &[Process] {
        self.processes
            .get(member)
            .map_or(&[], |latest| latest.value.as_slice())
    }

    /// `project`'s worktrees, its main working copy first; none when not
    /// told.
    pub fn worktrees(&self, project: &ProjectId) -> &[Worktree] {
        self.worktrees
            .get(project)
            .map_or(&[], |latest| latest.value.as_slice())
    }

    /// What `project`'s agents have spent, if a source told it.
    pub fn spend(&self, project: &ProjectId) -> Option<&Spend> {
        self.spend.get(project).map(|latest| &latest.value)
    }

    /// The worktree of `project` that `cwd` is in: the deepest that holds
    /// it, as linked worktrees often live inside the main one
    /// (`.claude/worktrees/…`).
    pub fn worktree_at(&self, project: &ProjectId, cwd: &Path) -> Option<&Worktree> {
        self.worktrees(project)
            .iter()
            .filter(|w| w.holds(cwd))
            .max_by_key(|w| w.path.components().count())
    }

    /// The sessions still here working in `worktree` of `project`: those
    /// whose folder is in it and in no deeper worktree.
    pub fn working_in<'a>(
        &'a self,
        project: &'a ProjectId,
        worktree: &'a Worktree,
    ) -> impl Iterator<Item = &'a Runtime> {
        self.runtimes().filter(move |runtime| {
            let here = self.member(&runtime.member).is_some_and(Member::here);
            here && runtime
                .cwd
                .as_deref()
                .and_then(|cwd| self.worktree_at(project, cwd))
                .is_some_and(|w| w.path == worktree.path)
        })
    }

    /// The direct conversations `member` takes part in, by id.
    pub fn directs<'a>(&'a self, member: &'a MemberId) -> impl Iterator<Item = &'a DirectId> {
        let ids: BTreeSet<&DirectId> = self
            .messages
            .values()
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

/// Whether `member` is known by its name alone: its id is its name.
fn is_by_name(member: &Member) -> bool {
    member.id.to_string() == member.name.to_lowercase()
}

/// An agent's name, in lowercase, and host; none for a person.
fn agent_of(member: &Member) -> Option<(String, HostId)> {
    match &member.kind {
        MemberKind::Agent(agent) => Some((member.name.to_lowercase(), agent.host.clone())),
        MemberKind::Human { .. } => None,
    }
}
