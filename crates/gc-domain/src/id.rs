//! Typed identifiers, so a member can't be passed where a project is meant.

use derive_more::{Display, From};

/// Defines a newtype identifier over `$inner`, ordered and printable as its
/// inner value.
macro_rules! id {
    ($(#[$doc:meta])* $name:ident($inner:ty)) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Display, From)]
        pub struct $name($inner);

        impl $name {
            /// The identifier made of `value`.
            pub fn new(value: impl Into<$inner>) -> Self {
                Self(value.into())
            }
        }
    };
}

id! {
    /// A machine agents run on, such as `arrakis`.
    HostId(String)
}

id! {
    /// A project, which is also the key of its room.
    ProjectId(String)
}

id! {
    /// A person or an agent.
    MemberId(String)
}

id! {
    /// A chat room of chosen members, outside any project: its Matrix
    /// room's id, such as `!abc:pplanel.dev`, the same on every Mac.
    GroupId(String)
}

id! {
    /// A message. Backends hand them out in increasing order, so a larger
    /// id is a later message.
    MessageId(u64)
}

id! {
    /// A permission request, unique across rooms.
    PermissionId(u64)
}

id! {
    /// Something that can be done, named `connector.thing.verb`, such as
    /// `core.quit` or `github.ci.rerun`. Keys and `/commands` point at it.
    ActionId(String)
}

id! {
    /// A value a connector keeps, named `connector.thing`, such as
    /// `github.ci`.
    SignalId(String)
}

id! {
    /// A page a connector adds to rooms, named `connector.thing`, such as
    /// `github.workflows`.
    PageId(String)
}

id! {
    /// A question a connector asks, named `connector.thing`, such as
    /// `github.deploy-39`: unique across connectors.
    QuestionId(String)
}

id! {
    /// An agent's call of a tool, as the agent names it (Claude Code's
    /// `tool_use` id, `toolu_…`): its result says which call it ends.
    ToolCallId(String)
}

impl MessageId {
    /// The id after this one. Provisional, like the single sequence it
    /// assumes (see the crate's draft notes).
    ///
    /// ```
    /// use gc_domain::id::MessageId;
    ///
    /// assert_eq!(MessageId::new(41u64).next(), MessageId::new(42u64));
    /// ```
    pub fn next(&self) -> Self {
        Self(self.0 + 1)
    }
}
