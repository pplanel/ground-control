//! What rooms are made of: chat, events from the world, and permission
//! requests that wait for a person.
//!
//! Messages are shaped like Matrix events, so a Matrix transport could carry
//! them later: each has a namespaced [`Content::event_type`] and a plain-text
//! [`Message::fallback_body`] for clients that don't know the type. Both are
//! derived from the content, never stored.

use jiff::Timestamp;

use crate::id::{MemberId, MessageId, PermissionId};

/// One entry in a room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// Its identifier; later messages have larger ones.
    pub id: MessageId,
    /// When it happened.
    pub at: Timestamp,
    /// What it says.
    pub content: Content,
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
}

/// A person's answer to a permission request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Allow it.
    Approve,
    /// Refuse it.
    Deny,
}

impl Decision {
    /// The state a request ends in after this decision.
    pub fn outcome(self) -> PermissionState {
        match self {
            Self::Approve => PermissionState::Approved,
            Self::Deny => PermissionState::Denied,
        }
    }
}

impl Content {
    /// The namespaced event type a Matrix transport would use.
    ///
    /// ```
    /// use gc_domain::message::{Content, Event, Source};
    ///
    /// let ci = Content::Event(Event { source: Source::Ci, text: "cargo test failed".into() });
    /// assert_eq!(ci.event_type(), "dev.groundcontrol.event");
    /// ```
    pub fn event_type(&self) -> &'static str {
        match self {
            Self::Chat(_) => "dev.groundcontrol.chat",
            Self::Event(_) => "dev.groundcontrol.event",
            Self::Permission(_) => "dev.groundcontrol.permission_request",
        }
    }

    /// The member who wrote it, for chat and permission requests.
    pub fn author(&self) -> Option<&MemberId> {
        match self {
            Self::Chat(chat) => Some(&chat.from),
            Self::Permission(request) => Some(&request.from),
            Self::Event(_) => None,
        }
    }
}

impl Message {
    /// Plain text for clients that don't understand the event type.
    ///
    /// ```
    /// use gc_domain::id::{MemberId, MessageId, PermissionId};
    /// use gc_domain::message::{Content, Message, PermissionRequest, PermissionState};
    ///
    /// let message = Message {
    ///     id: MessageId::new(1u64),
    ///     at: "2026-10-16T12:00:00Z".parse().unwrap(),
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
            },
        }
    }
}
