//! Facts that change the world. Backends produce them; [`World`] folds them.
//!
//! [`World`]: crate::world::World

use crate::host::Host;
use crate::id::{MemberId, MessageId, PermissionId, ProjectId};
use crate::member::{Member, Presence};
use crate::message::{Decision, Message};
use crate::project::{CiState, Project};
use crate::room::Room;
use crate::world::World;

/// Something that happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomainEvent {
    /// The whole world, replacing what was known; sent first by a backend.
    Snapshot(Box<World>),
    /// A machine appeared or changed.
    HostUpserted(Host),
    /// A project appeared or changed.
    ProjectUpserted(Project),
    /// A project's CI moved on. Separate from [`DomainEvent::ProjectUpserted`]
    /// so that CI's source changes only what it owns.
    CiChanged {
        /// The project.
        project: ProjectId,
        /// Its latest run's state.
        ci: CiState,
    },
    /// A member appeared or changed.
    MemberUpserted(Member),
    /// A member joined a project.
    Joined {
        /// The project.
        project: ProjectId,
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
    /// A message arrived.
    Posted(Message),
    /// Someone decided a permission request.
    PermissionResolved {
        /// The request.
        permission: PermissionId,
        /// The decision.
        decision: Decision,
    },
    /// A member has seen a room up to a message.
    Read {
        /// The room.
        room: Room,
        /// Who.
        member: MemberId,
        /// The last message they have seen there.
        up_to: MessageId,
    },
}
