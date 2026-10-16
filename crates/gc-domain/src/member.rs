//! Members of rooms: people and agents.

use crate::id::{HostId, MemberId};

/// Someone who can be in a room: a person or an agent.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Member {
    /// Its identifier.
    pub id: MemberId,
    /// How it is shown, such as `Liet`.
    pub name: String,
    /// Person or agent, with what only that kind has.
    pub kind: MemberKind,
}

/// What kind of member, with the data that only that kind has.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum MemberKind {
    /// A person.
    Human {
        /// Their handle, such as `pplanel`.
        handle: String,
    },
    /// An agent session.
    Agent(Agent),
}

/// An agent: where it runs, what it is for, and what it is doing.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Agent {
    /// The machine it runs on.
    pub host: HostId,
    /// What it is for.
    pub role: AgentRole,
    /// What it is doing now.
    pub presence: Presence,
    /// Whose agent it is, when known.
    pub provider: Option<Provider>,
}

/// Whose agent: the program a session runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Provider {
    /// Claude Code.
    Claude,
    /// Gemini CLI.
    Gemini,
    /// Pi.
    Pi,
    /// Antigravity's agent, `agy`.
    Agy,
}

impl Provider {
    /// The provider of the agent hooks call `name` (`claude`, `gemini`,
    /// `pi`, `agy`), if known.
    pub fn from_agent(name: &str) -> Option<Self> {
        match name {
            "claude" => Some(Self::Claude),
            "gemini" => Some(Self::Gemini),
            "pi" => Some(Self::Pi),
            "agy" => Some(Self::Agy),
            _ => None,
        }
    }
}

/// What an agent is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AgentRole {
    /// Coordinates a project's room: takes requests, dispatches workers,
    /// reports back.
    Coordinator,
    /// Works on one task in a project.
    Worker,
    /// A machine's own named agent (Liet on arrakis, Duncan on caladan,
    /// Thufir on imperium), present across projects.
    HostAgent,
}

/// What an agent is doing. Matches workmux's statuses, plus idle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Presence {
    /// Running: thinking, editing, calling tools.
    Working,
    /// Stopped until a person acts, such as answering a permission request.
    Waiting,
    /// Present, with nothing to do.
    #[default]
    Idle,
    /// Finished its task.
    Done,
    /// Its session ended: it isn't there anymore, and the screens leave
    /// it out. A presence like any other, so a later session coming back
    /// wins over it.
    Gone,
}

impl Member {
    /// Whether the member is still there: people always are, agents
    /// until their session ends.
    pub fn here(&self) -> bool {
        self.agent().is_none_or(|a| a.presence != Presence::Gone)
    }

    /// The agent part, if this member is an agent.
    pub fn agent(&self) -> Option<&Agent> {
        match &self.kind {
            MemberKind::Agent(agent) => Some(agent),
            MemberKind::Human { .. } => None,
        }
    }

    /// The agent part, to change, if this member is an agent.
    pub fn agent_mut(&mut self) -> Option<&mut Agent> {
        match &mut self.kind {
            MemberKind::Agent(agent) => Some(agent),
            MemberKind::Human { .. } => None,
        }
    }
}
