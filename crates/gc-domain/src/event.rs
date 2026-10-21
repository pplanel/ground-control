//! Facts that change the world. Backends produce them; [`World`] folds them.
//!
//! Facts about state (a machine, a project, a group room, a member, a presence, a signal,
//! a session's runtime, a task, processes, worktrees, what a project
//! cost) say when they were
//! true, so the world keeps the latest whatever order they arrive in.
//!
//! [`World`]: crate::world::World

use jiff::Timestamp;

use crate::cost::Spend;
use crate::form::Question;
use crate::host::Host;
use crate::id::{
    MemberId, MessageId, PageId, PermissionId, ProjectId, QuestionId, SignalId, ToolCallId,
};
use crate::member::{Member, Presence};
use crate::message::{About, Decision, Message, ToolOutput};
use crate::page::PageContent;
use crate::project::Project;
use crate::room::{Group, Room};
use crate::runtime::{Process, Runtime, Task, Worktree};
use crate::signal::{Subject, Value};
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
    /// A connector's signal has a new value.
    Signal {
        /// What it is about.
        subject: Subject,
        /// Which signal.
        signal: SignalId,
        /// Its value.
        value: Value,
        /// When this was true.
        at: Timestamp,
    },
    /// What a connector's page shows about a subject, whole.
    Page {
        /// What it is about.
        subject: Subject,
        /// Which page.
        page: PageId,
        /// Its blocks, per region.
        content: PageContent,
        /// When this was true.
        at: Timestamp,
    },
    /// A group room appeared or changed: its name, its members.
    GroupUpserted {
        /// The group.
        group: Group,
        /// When this was true.
        at: Timestamp,
    },
    /// A member appeared or changed, as a source that knows it says: its
    /// name and role are the member's own.
    MemberUpserted {
        /// The member.
        member: Member,
        /// When this was true.
        at: Timestamp,
    },
    /// A member as a source guesses it, without knowing its name: an agent
    /// session by its agent and folder, say. It shows only until a source
    /// that knows the member upserts it, whichever arrives first; its
    /// presence counts like any other.
    MemberInferred {
        /// The member, as guessed.
        member: Member,
        /// When this was true.
        at: Timestamp,
    },
    /// What a member is writing, before it is a message: an agent's reply
    /// as it streams in. Empty when they're done (the message follows).
    /// Each carries the whole text so far, so the latest wins.
    Typing {
        /// Where.
        about: About,
        /// Who.
        member: MemberId,
        /// Everything written so far; empty when done.
        text: String,
        /// When, for keeping the latest.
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
    /// A tool call ended, with what came out; it may arrive before the
    /// call is posted, and waits for it.
    ToolFinished {
        /// The call.
        call: ToolCallId,
        /// What came out.
        output: ToolOutput,
    },
    /// A connector asks something and waits for the answer.
    Asked(Question),
    /// A question was answered (or dropped by the connector that asked).
    Answered {
        /// The question.
        question: QuestionId,
    },
    /// A permission request was taken back undecided; a decision, if one
    /// comes anyway, still wins.
    PermissionWithdrawn {
        /// The request.
        permission: PermissionId,
    },
    /// A session's runtime, whole: what it runs as, its context and
    /// tokens, its process (see [`crate::runtime`]).
    RuntimeChanged {
        /// The runtime, of the member it names.
        runtime: Box<Runtime>,
        /// When this was true.
        at: Timestamp,
    },
    /// A subagent or background command, whole, as it starts, goes on
    /// and ends.
    TaskChanged {
        /// The task, of the session it names.
        task: Box<Task>,
        /// When this was true.
        at: Timestamp,
    },
    /// The processes under an agent's own, all of them; none once it's
    /// gone.
    ProcessesChanged {
        /// The agent.
        member: MemberId,
        /// Its process and those under it, each after its parent.
        processes: Vec<Process>,
        /// When this was true.
        at: Timestamp,
    },
    /// A project's worktrees, all of them.
    WorktreesChanged {
        /// The project.
        project: ProjectId,
        /// Its main working copy first, then the linked ones.
        worktrees: Vec<Worktree>,
        /// When this was true.
        at: Timestamp,
    },
    /// What a project's agents have spent on this machine, all of it,
    /// as its Claude Code transcripts tell (see [`crate::cost`]).
    SpendChanged {
        /// The project.
        project: ProjectId,
        /// Its tokens, by day, model family and feature.
        spend: Box<Spend>,
        /// When this was true.
        at: Timestamp,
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
