//! Facts that change the world. Backends produce them; [`World`] folds them.
//!
//! [`World`]: crate::world::World

use crate::host::Host;
use crate::id::{MemberId, MessageId, PermissionId};
use crate::member::{Member, Presence};
use crate::message::{Decision, Message};
use crate::project::Project;
use crate::room::RoomId;
use crate::world::World;

/// Something that happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomainEvent {
    /// The whole world, replacing what was known; sent first by a backend.
    Snapshot(Box<World>),
    /// A machine appeared or changed.
    HostUpserted(Host),
    /// A project appeared or changed; its room exists from then on.
    ProjectUpserted(Project),
    /// A member appeared or changed.
    MemberUpserted(Member),
    /// A member joined a room.
    Joined {
        /// The room.
        room: RoomId,
        /// Who joined.
        member: MemberId,
    },
    /// An agent's presence changed.
    PresenceChanged {
        /// The agent.
        member: MemberId,
        /// What it is doing now.
        presence: Presence,
    },
    /// A message arrived in a room.
    Posted {
        /// The room.
        room: RoomId,
        /// The message.
        message: Message,
    },
    /// Someone decided a permission request.
    PermissionResolved {
        /// The request.
        permission: PermissionId,
        /// The decision.
        decision: Decision,
    },
    /// A member read a room up to a message.
    Read {
        /// The room.
        room: RoomId,
        /// Who read it.
        member: MemberId,
        /// The last message they have seen.
        up_to: MessageId,
    },
}
