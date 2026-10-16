//! Facts that change the world. Backends produce them; [`World`] folds them.
//!
//! Facts about state (a machine, a project, a member, a presence, CI) say
//! when they were true, so the world keeps the latest whatever order they
//! arrive in.
//!
//! [`World`]: crate::world::World

use jiff::Timestamp;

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
    /// Everything a source knows, all at once, usually its first report;
    /// it merges with what is known, as its parts would one by one.
    Snapshot(Box<World>),
    /// A machine appeared or changed.
    HostUpserted {
        /// The machine.
        host: Host,
        /// When this was true.
        at: Timestamp,
    },
    /// A project appeared or changed.
    ProjectUpserted {
        /// The project.
        project: Project,
        /// When this was true.
        at: Timestamp,
    },
    /// A project's CI moved on. Separate from [`DomainEvent::ProjectUpserted`]
    /// so that CI's source changes only what it owns.
    CiChanged {
        /// The project.
        project: ProjectId,
        /// Its latest run's state.
        ci: CiState,
        /// When this was true.
        at: Timestamp,
    },
    /// A member appeared or changed.
    MemberUpserted {
        /// The member.
        member: Member,
        /// When this was true.
        at: Timestamp,
    },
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
        /// When this was true.
        at: Timestamp,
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
