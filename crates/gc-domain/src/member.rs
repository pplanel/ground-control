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

/// The machines' own agents, by name: Liet on arrakis, Duncan on caladan,
/// Thufir on imperium.
pub const HOST_AGENTS: [&str; 3] = ["liet", "duncan", "thufir"];

impl AgentRole {
    /// The role of an agent session named `name`: a machine's own agent
    /// when it has one of their names (see [`HOST_AGENTS`]), whatever
    /// runs it, else `otherwise`.
    ///
    /// ```
    /// use gc_domain::member::AgentRole;
    ///
    /// assert_eq!(AgentRole::named("Liet", AgentRole::Worker), AgentRole::HostAgent);
    /// assert_eq!(AgentRole::named("tail-fix", AgentRole::Worker), AgentRole::Worker);
    /// ```
    pub fn named(name: &str, otherwise: Self) -> Self {
        if HOST_AGENTS.contains(&name.to_lowercase().as_str()) {
            Self::HostAgent
        } else {
            otherwise
        }
    }
}

/// What an agent is doing. Matches workmux's statuses, plus idle, and
/// typing and running a tool for agents that say that much (held Claude
/// Code sessions).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Presence {
    /// Running: thinking, editing, calling tools.
    Working,
    /// Writing a reply, which is streaming in.
    Typing,
    /// Running a tool.
    Running(Tool),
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

/// A tool an agent is running.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Tool {
    /// Its name, such as `Bash`.
    pub name: String,
    /// What it runs on, short: a command's first words, a file's path.
    pub summary: String,
}

impl Tool {
    /// The most of a summary kept: a few words, a short line.
    const WORDS: usize = 6;
    const CHARS: usize = 60;

    /// Tool `name` running on `summary`, kept to its first line's first
    /// few words.
    ///
    /// ```
    /// use gc_domain::member::Tool;
    ///
    /// let tool = Tool::new("Bash", "cargo test --workspace -- --nocapture --test-threads 1\necho ok");
    /// assert_eq!(tool.summary, "cargo test --workspace -- --nocapture --test-threads…");
    /// ```
    pub fn new(name: impl Into<String>, summary: &str) -> Self {
        let summary = summary.trim();
        let line = summary.lines().next().unwrap_or_default();
        let words: Vec<&str> = line.split_whitespace().collect();
        let kept = words[..words.len().min(Self::WORDS)].join(" ");
        let mut short: String = kept.chars().take(Self::CHARS).collect();
        if short.len() < kept.len() || words.len() > Self::WORDS || line.len() < summary.len() {
            short.push('…');
        }
        Self {
            name: name.into(),
            summary: short,
        }
    }
}

impl Presence {
    /// Whether the agent is busy: working, typing or running a tool.
    pub fn busy(&self) -> bool {
        matches!(self, Self::Working | Self::Typing | Self::Running(_))
    }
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
