//! Rooms: a project's conversation, or a direct one between two members.

use std::collections::{BTreeMap, BTreeSet};

use crate::id::{MemberId, MessageId, PermissionId, ProjectId};
use crate::message::{Content, Decision, Message, PermissionRequest, PermissionState};

/// Which room.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RoomId {
    /// A project's room.
    Project(ProjectId),
    /// A conversation between two members.
    Direct(DirectId),
}

/// The two members of a direct conversation, in no particular order: the
/// same conversation has the same id from either side.
///
/// ```
/// use gc_domain::id::MemberId;
/// use gc_domain::room::DirectId;
///
/// let (pedro, liet) = (MemberId::new("pedro"), MemberId::new("liet"));
/// let dm = DirectId::between(pedro.clone(), liet.clone());
/// assert_eq!(dm, DirectId::between(liet.clone(), pedro.clone()));
/// assert_eq!(dm.other(&pedro), Some(&liet));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DirectId {
    low: MemberId,
    high: MemberId,
}

impl DirectId {
    /// The conversation between `a` and `b`.
    pub fn between(a: MemberId, b: MemberId) -> Self {
        if a <= b {
            Self { low: a, high: b }
        } else {
            Self { low: b, high: a }
        }
    }

    /// The member other than `me`, or `None` if `me` isn't in it.
    pub fn other(&self, me: &MemberId) -> Option<&MemberId> {
        match me {
            m if *m == self.low => Some(&self.high),
            m if *m == self.high => Some(&self.low),
            _ => None,
        }
    }
}

/// A room's members, messages, and how far each member has read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Room {
    members: BTreeSet<MemberId>,
    messages: Vec<Message>,
    read: BTreeMap<MemberId, MessageId>,
}

impl Room {
    /// Its members.
    pub fn members(&self) -> impl Iterator<Item = &MemberId> {
        self.members.iter()
    }

    /// Its messages, oldest first.
    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    /// The newest message, if any.
    pub fn last(&self) -> Option<&Message> {
        self.messages.last()
    }

    /// The last message `member` has read, if any.
    pub fn read_up_to(&self, member: &MemberId) -> Option<&MessageId> {
        self.read.get(member)
    }

    /// Messages `member` hasn't read yet, leaving out what they wrote.
    pub fn unread<'a>(&'a self, member: &'a MemberId) -> impl Iterator<Item = &'a Message> {
        let seen = self.read.get(member);
        self.messages
            .iter()
            .filter(move |m| seen.is_none_or(|seen| m.id > *seen))
            .filter(move |m| m.content.author() != Some(member))
    }

    /// Permission requests nobody has decided yet, with their messages.
    pub fn pending(&self) -> impl Iterator<Item = (&Message, &PermissionRequest)> {
        self.messages.iter().filter_map(|m| match &m.content {
            Content::Permission(request) if request.state == PermissionState::Pending => {
                Some((m, request))
            }
            _ => None,
        })
    }

    pub(crate) fn join(&mut self, member: MemberId) {
        self.members.insert(member);
    }

    pub(crate) fn post(&mut self, message: Message) {
        self.messages.push(message);
    }

    /// Moves `member`'s read marker forward to `up_to`; never backwards.
    pub(crate) fn mark_read(&mut self, member: MemberId, up_to: MessageId) {
        let marker = self.read.entry(member).or_insert_with(|| up_to.clone());
        if up_to > *marker {
            *marker = up_to;
        }
    }

    /// Settles `permission` if it is in this room; reports whether it was.
    pub(crate) fn resolve(&mut self, permission: &PermissionId, decision: Decision) -> bool {
        let found = self.messages.iter_mut().find_map(|m| match &mut m.content {
            Content::Permission(request) if request.id == *permission => Some(request),
            _ => None,
        });
        found
            .map(|request| request.state = decision.outcome())
            .is_some()
    }
}
