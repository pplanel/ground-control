//! Where your commands come from besides the keyboard, and what each of
//! those places may do.
//!
//! At the keyboard you may do anything. A [`Channel`] is another way in,
//! such as Matrix, where a connector hears you and submits commands on
//! your behalf. Each channel's authority is bounded by a [`Policy`], by
//! [`ActionClass`]: Matrix may post by default, and deciding permission
//! requests from it is off until allowed. The policy is set where Ground
//! Control starts (its flags), never from the channel it bounds, so
//! nothing said on Matrix can widen what Matrix may do.

use std::collections::{BTreeMap, BTreeSet};

use crate::command::Command;

/// A way in for your commands other than the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, derive_more::Display)]
pub enum Channel {
    /// A project's Matrix room, where you write and react from your phone.
    #[display("matrix")]
    Matrix,
}

/// What kind of thing a command does, which is what a [`Policy`] allows
/// or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, derive_more::Display)]
pub enum ActionClass {
    /// Say something in a room ([`Command::Post`]).
    #[display("post")]
    Post,
    /// Decide an agent's permission request ([`Command::Resolve`]).
    #[display("decide")]
    Decide,
    /// Answer a connector's question ([`Command::Answer`]).
    #[display("answer")]
    Answer,
    /// Run a connector's action ([`Command::Invoke`]).
    #[display("invoke")]
    Invoke,
}

impl Command {
    /// What kind of thing it does.
    ///
    /// ```
    /// use gc_domain::channel::ActionClass;
    /// use gc_domain::command::Command;
    /// use gc_domain::id::{PermissionId, ProjectId};
    /// use gc_domain::message::{About, Decision};
    ///
    /// let post = Command::Post { about: About::Project(ProjectId::new("airshell")), text: "hi".into() };
    /// assert_eq!(post.class(), ActionClass::Post);
    /// let resolve = Command::Resolve { permission: PermissionId::new(1u64), decision: Decision::Approve };
    /// assert_eq!(resolve.class(), ActionClass::Decide);
    /// ```
    pub fn class(&self) -> ActionClass {
        match self {
            Self::Post { .. } => ActionClass::Post,
            Self::Resolve { .. } => ActionClass::Decide,
            Self::Answer { .. } => ActionClass::Answer,
            Self::Invoke { .. } => ActionClass::Invoke,
        }
    }
}

/// What each channel may do on your behalf. By default, Matrix may post
/// and nothing else.
///
/// ```
/// use gc_domain::channel::{ActionClass, Channel, Policy};
///
/// let policy = Policy::default();
/// assert!(policy.allows(Channel::Matrix, ActionClass::Post));
/// assert!(!policy.allows(Channel::Matrix, ActionClass::Decide));
///
/// let policy = Policy::none().allow(Channel::Matrix, ActionClass::Decide);
/// assert!(policy.allows(Channel::Matrix, ActionClass::Decide));
/// assert!(!policy.allows(Channel::Matrix, ActionClass::Post));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    allowed: BTreeMap<Channel, BTreeSet<ActionClass>>,
}

impl Default for Policy {
    /// Matrix may post.
    fn default() -> Self {
        Self::none().allow(Channel::Matrix, ActionClass::Post)
    }
}

impl Policy {
    /// No channel may do anything.
    pub fn none() -> Self {
        Self {
            allowed: BTreeMap::new(),
        }
    }

    /// The same, with `channel` also allowed `class`.
    #[must_use]
    pub fn allow(mut self, channel: Channel, class: ActionClass) -> Self {
        self.allowed.entry(channel).or_default().insert(class);
        self
    }

    /// Whether `channel` may do things of `class`.
    pub fn allows(&self, channel: Channel, class: ActionClass) -> bool {
        self.allowed
            .get(&channel)
            .is_some_and(|classes| classes.contains(&class))
    }

    /// Whether `channel` may submit `command`.
    pub fn admits(&self, channel: Channel, command: &Command) -> bool {
        self.allows(channel, command.class())
    }
}
