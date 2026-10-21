//! Rooms are queries over the world's messages.
//!
//! A room doesn't hold messages; it selects them. A project's room is
//! "everything about this project", a direct room is "everything between
//! these two members", and views such as [`Room::Alerts`] cut across
//! projects. New rooms are new queries, with no change to the data.

use std::collections::BTreeSet;

use crate::id::{GroupId, MemberId, ProjectId};
use crate::message::{About, Content, Level, Message, PermissionState};

/// A room: which messages it shows.
///
/// ```
/// use gc_domain::id::{MessageId, ProjectId};
/// use gc_domain::message::{About, Content, Event, Level, Message, Source};
/// use gc_domain::room::Room;
///
/// let failed = Message {
///     id: MessageId::new(1u64),
///     at: "2026-10-16T12:00:00Z".parse().unwrap(),
///     about: About::Project(ProjectId::new("claude-mesh")),
///     content: Content::Event(Event {
///         source: Source::Ci,
///         text: "#38 cargo test failed".into(),
///         level: Level::Alert,
///     }),
/// };
/// assert!(Room::Project(ProjectId::new("claude-mesh")).matches(&failed));
/// assert!(Room::Alerts.matches(&failed), "an alert shows in Alerts too");
/// assert!(!Room::Project(ProjectId::new("airshell")).matches(&failed));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Room {
    /// Everything about a project.
    Project(ProjectId),
    /// Everything between two members.
    Direct(DirectId),
    /// Everything said in a group of chosen members.
    Group(GroupId),
    /// What calls for attention anywhere: undecided permission requests
    /// and events at [`Level::Alert`].
    Alerts,
}

impl Room {
    /// What a message written in this room is about: the project, or the
    /// direct conversation. Views such as Alerts only gather messages, so
    /// nothing is written in them.
    ///
    /// ```
    /// use gc_domain::id::ProjectId;
    /// use gc_domain::message::About;
    /// use gc_domain::room::Room;
    ///
    /// let gc = ProjectId::new("ground-control");
    /// assert_eq!(Room::Project(gc.clone()).about(), Some(About::Project(gc)));
    /// assert_eq!(Room::Alerts.about(), None);
    /// ```
    pub fn about(&self) -> Option<About> {
        match self {
            Self::Project(project) => Some(About::Project(project.clone())),
            Self::Direct(direct) => Some(About::Direct(direct.clone())),
            Self::Group(group) => Some(About::Group(group.clone())),
            Self::Alerts => None,
        }
    }

    /// Whether this room shows `message`.
    pub fn matches(&self, message: &Message) -> bool {
        match self {
            Self::Project(project) => message.about == About::Project(project.clone()),
            Self::Direct(direct) => message.about == About::Direct(direct.clone()),
            Self::Group(group) => message.about == About::Group(group.clone()),
            Self::Alerts => match &message.content {
                Content::Permission(request) => request.state == PermissionState::Pending,
                Content::Event(event) => event.level == Level::Alert,
                Content::Chat(_) | Content::Tool(_) => false,
            },
        }
    }
}

/// A chat room of chosen members, outside any project: you, the machines'
/// agents, colleagues. It lives on Matrix, which carries what is said in
/// it between the Macs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Group {
    /// Its identifier.
    pub id: GroupId,
    /// How it is shown, such as `council`.
    pub name: String,
    /// Who is in it.
    pub members: BTreeSet<MemberId>,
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
