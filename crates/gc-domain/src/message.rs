//! What rooms are made of: chat, events from the world, and permission
//! requests that wait for a person.
//!
//! Messages are shaped like Matrix events, so a Matrix transport could carry
//! them later: each has a namespaced [`Content::event_type`] and a plain-text
//! [`Message::fallback_body`] for clients that don't know the type. Both are
//! derived from the content, never stored.

use jiff::Timestamp;

use crate::id::{GroupId, HostId, MemberId, MessageId, PermissionId, ProjectId, ToolCallId};
use crate::room::DirectId;

/// The members `text` addresses with `@name`, in order, without trailing
/// punctuation.
///
/// ```
/// use gc_domain::id::MemberId;
/// use gc_domain::message::mentions;
///
/// assert_eq!(mentions("@liet run the tests, @tail-fix."), [MemberId::new("liet"), MemberId::new("tail-fix")]);
/// assert!(mentions("no one here").is_empty());
/// ```
pub fn mentions(text: &str) -> Vec<MemberId> {
    text.split_whitespace()
        .filter_map(|word| word.strip_prefix('@'))
        .map(|name| name.trim_end_matches(|c: char| !c.is_alphanumeric() && c != '-'))
        .filter(|name| !name.is_empty())
        .map(MemberId::new)
        .collect()
}

/// One entry in a room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// Its identifier; later messages have larger ones.
    pub id: MessageId,
    /// When it happened.
    pub at: Timestamp,
    /// What it is about; rooms select messages by it.
    pub about: About,
    /// What it says.
    pub content: Content,
}

/// What a message relates to. A room is a query, and most rooms select
/// messages by this.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum About {
    /// A project: its chat, CI, pull requests, agents.
    Project(ProjectId),
    /// A conversation between two members.
    Direct(DirectId),
    /// A group of chosen members.
    Group(GroupId),
    /// A machine, outside any project.
    Host(HostId),
}

/// What a message carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    /// Someone said something.
    Chat(Chat),
    /// Something happened around the project.
    Event(Event),
    /// An agent asks a person before going on.
    Permission(PermissionRequest),
    /// An agent called a tool: what it ran, and once it ended, what came
    /// out.
    Tool(ToolCall),
}

/// A chat line from a member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chat {
    /// Who said it.
    pub from: MemberId,
    /// What they said.
    pub text: String,
    /// Members it addresses with `@`.
    pub mentions: Vec<MemberId>,
}

/// Something that happened, reported by a source rather than said by a member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// Where it comes from.
    pub source: Source,
    /// What happened, in one line.
    pub text: String,
    /// Whether it calls for attention.
    pub level: Level,
}

/// How much an [`Event`] matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Level {
    /// Worth knowing: a push, a merged pull request, a passing run.
    #[default]
    Info,
    /// Worth acting on: a failed run, a machine gone offline, a crash.
    Alert,
}

/// An agent's call of a tool, such as running `cargo test` in Bash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCall {
    /// Its id, as the agent names it; its output arrives by it
    /// ([`DomainEvent::ToolFinished`]).
    ///
    /// [`DomainEvent::ToolFinished`]: crate::event::DomainEvent::ToolFinished
    pub id: ToolCallId,
    /// The agent calling it.
    pub from: MemberId,
    /// The tool, such as `Bash`.
    pub tool: String,
    /// What it runs on, whole: a command with all its lines, a file's
    /// path, a URL.
    pub input: String,
    /// What came out, once the call ended.
    pub output: Option<ToolOutput>,
}

/// What a tool call gave back: its last lines, at most
/// [`ToolOutput::LINES`] of them and [`ToolOutput::BYTES`] in all, as the
/// end of a run says the most (a test's failures, a build's error).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ToolOutput {
    /// The text kept.
    pub text: String,
    /// Whether the call failed.
    pub error: bool,
    /// Whether earlier lines were left out.
    pub cut: bool,
}

impl ToolOutput {
    /// The most lines kept.
    pub const LINES: usize = 200;
    /// The most bytes kept.
    pub const BYTES: usize = 16 * 1024;

    /// The output `text`, failed or not, kept to its last lines.
    ///
    /// ```
    /// use gc_domain::message::ToolOutput;
    ///
    /// let short = ToolOutput::new("ok\n", false);
    /// assert_eq!((short.text.as_str(), short.cut), ("ok", false));
    /// let long: String = (1..=500).map(|n| format!("line {n}\n")).collect();
    /// let kept = ToolOutput::new(&long, true);
    /// assert!(kept.cut && kept.error);
    /// assert_eq!(kept.text.lines().count(), ToolOutput::LINES);
    /// assert_eq!(kept.text.lines().last(), Some("line 500"));
    /// ```
    pub fn new(text: &str, error: bool) -> Self {
        let text = text.trim_end();
        let lines: Vec<&str> = text.lines().collect();
        let mut start = lines.len().saturating_sub(Self::LINES);
        let mut kept = lines[start..].join("\n");
        // Lines too long for the bytes: keep the end of the last ones.
        while kept.len() > Self::BYTES && start < lines.len() {
            start += 1;
            kept = lines[start..].join("\n");
        }
        if kept.is_empty() && !lines.is_empty() {
            let last = lines[lines.len() - 1];
            let mut at = last.len().saturating_sub(Self::BYTES);
            while !last.is_char_boundary(at) {
                at += 1;
            }
            kept = last[at..].to_string();
        }
        let cut = kept.len() < text.len();
        Self {
            text: kept,
            error,
            cut,
        }
    }
}

/// Where an [`Event`] comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The repository: pushes, branches.
    Git,
    /// Pull requests, reviews and issues on GitHub.
    GitHub,
    /// Linear issues.
    Linear,
    /// CI runs.
    Ci,
    /// A machine: online, offline, rebuilt.
    Host,
    /// A long-running process: started, crashed, exited.
    Process,
}

/// An agent's request to do something, waiting for a person's decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionRequest {
    /// Its identifier.
    pub id: PermissionId,
    /// The agent asking.
    pub from: MemberId,
    /// The tool it wants to use, such as `Bash`.
    pub tool: String,
    /// What exactly, in one line, such as `cargo test`.
    pub summary: String,
    /// Whether someone has decided.
    pub state: PermissionState,
}

/// Where a permission request stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionState {
    /// Nobody has decided yet.
    Pending,
    /// Allowed.
    Approved,
    /// Refused.
    Denied,
    /// Taken back undecided: the agent asked elsewhere instead, such as in
    /// its own terminal after nobody answered here.
    Withdrawn,
}

/// A person's answer to a permission request. Ordered so that Deny is
/// the greater: when two decisions on one request conflict, Deny wins,
/// whatever order they arrive in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Decision {
    /// Allow it.
    Approve,
    /// Allow it, and don't ask again: the agent keeps the rule its
    /// request suggested (such as `Bash(cargo test:*)`), or, with none,
    /// allows the tool for the rest of its session.
    Always,
    /// Refuse it.
    Deny,
}

impl Decision {
    /// The state a request ends in after this decision.
    pub fn outcome(self) -> PermissionState {
        match self {
            Self::Approve | Self::Always => PermissionState::Approved,
            Self::Deny => PermissionState::Denied,
        }
    }
}

impl Content {
    /// The namespaced event type a Matrix transport would use.
    ///
    /// ```
    /// use gc_domain::message::{Content, Event, Level, Source};
    ///
    /// let ci = Content::Event(Event {
    ///     source: Source::Ci,
    ///     text: "cargo test failed".into(),
    ///     level: Level::Alert,
    /// });
    /// assert_eq!(ci.event_type(), "dev.groundcontrol.event");
    /// ```
    pub fn event_type(&self) -> &'static str {
        match self {
            Self::Chat(_) => "dev.groundcontrol.chat",
            Self::Event(_) => "dev.groundcontrol.event",
            Self::Permission(_) => "dev.groundcontrol.permission_request",
            Self::Tool(_) => "dev.groundcontrol.tool_call",
        }
    }

    /// The member who wrote it, for chat, permission requests and tool
    /// calls.
    pub fn author(&self) -> Option<&MemberId> {
        match self {
            Self::Chat(chat) => Some(&chat.from),
            Self::Permission(request) => Some(&request.from),
            Self::Tool(call) => Some(&call.from),
            Self::Event(_) => None,
        }
    }
}

impl Message {
    /// Plain text for clients that don't understand the event type.
    ///
    /// ```
    /// use gc_domain::id::{MemberId, MessageId, PermissionId, ProjectId};
    /// use gc_domain::message::{About, Content, Message, PermissionRequest, PermissionState};
    ///
    /// let message = Message {
    ///     id: MessageId::new(1u64),
    ///     at: "2026-10-16T12:00:00Z".parse().unwrap(),
    ///     about: About::Project(ProjectId::new("ground-control")),
    ///     content: Content::Permission(PermissionRequest {
    ///         id: PermissionId::new(7u64),
    ///         from: MemberId::new("liet"),
    ///         tool: "Bash".into(),
    ///         summary: "cargo test".into(),
    ///         state: PermissionState::Pending,
    ///     }),
    /// };
    /// assert_eq!(message.fallback_body(), "Bash: cargo test (react ✅ to approve, ❌ to deny)");
    /// ```
    pub fn fallback_body(&self) -> String {
        match &self.content {
            Content::Chat(chat) => chat.text.clone(),
            Content::Event(event) => event.text.clone(),
            Content::Tool(call) => format!("{}: {}", call.tool, call.input),
            Content::Permission(request) => match request.state {
                PermissionState::Pending => {
                    format!(
                        "{}: {} (react ✅ to approve, ❌ to deny)",
                        request.tool, request.summary
                    )
                }
                PermissionState::Approved => {
                    format!("{}: {} (approved)", request.tool, request.summary)
                }
                PermissionState::Denied => {
                    format!("{}: {} (denied)", request.tool, request.summary)
                }
                PermissionState::Withdrawn => {
                    format!("{}: {} (answered elsewhere)", request.tool, request.summary)
                }
            },
        }
    }
}
