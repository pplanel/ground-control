//! The mock's answer to commands: scripted agents that reply.
//!
//! [`Responder::handle`] is pure. It takes a command and the time it was
//! sent, and returns the events that follow, each with how long after the
//! command it happens. The runtime waits those delays; tests just read
//! them.

use std::collections::{BTreeMap, BTreeSet};

use gc_domain::command::Command;
use gc_domain::event::DomainEvent;
use gc_domain::id::{MemberId, MessageId, ProjectId};
use gc_domain::member::{AgentRole, Member, Presence};
use gc_domain::message::{About, Chat, Content, Message, mentions};
use jiff::{SignedDuration, Timestamp};
use textwrap::{Options, WordSplitter};

/// When an agent starts working on a message, after it is posted.
const PICKUP: SignedDuration = SignedDuration::from_millis(300);
/// When the first agent replies, after the message is posted.
const FIRST_REPLY: SignedDuration = SignedDuration::from_millis(1500);
/// How much later each further agent replies than the one before.
const STAGGER: SignedDuration = SignedDuration::from_millis(900);
/// How much of the message a reply quotes, in columns.
const QUOTE_WIDTH: usize = 40;

/// An event and how long after the command it happens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timed {
    /// The delay since the command was sent.
    pub after: SignedDuration,
    /// What happens then.
    pub event: DomainEvent,
}

/// Answers commands as the fixture agents would.
///
/// It keeps only what the mock owns: its members, who joined which
/// project, and the next message id. It never keeps a copy of the world,
/// which would go stale as soon as another source adds to it.
///
/// Who replies to a post:
/// - in a project, each agent of the project mentioned with `@name`
///   (`@coordinator` is the project's coordinator), in the order
///   mentioned; with no such mention, the coordinator;
/// - in a direct conversation, the other member, if it is an agent;
/// - people never reply, since the mock shouldn't put words in their
///   mouths.
///
/// ```
/// use gc_backend::mock::{Responder, fixtures};
/// use gc_domain::command::Command;
/// use gc_domain::event::DomainEvent;
/// use gc_domain::id::{MemberId, ProjectId};
/// use gc_domain::message::About;
///
/// let now = "2026-10-16T12:00:00Z".parse().unwrap();
/// let mut mock = Responder::new(fixtures::me(), &fixtures::events(now));
/// let post = Command::Post {
///     about: About::Project(ProjectId::new("ground-control")),
///     text: "@liet run the tests".into(),
/// };
/// let posted: Vec<_> = mock
///     .handle(post, now)
///     .into_iter()
///     .filter_map(|t| match t.event {
///         DomainEvent::Posted(message) => message.content.author().cloned(),
///         _ => None,
///     })
///     .collect();
/// assert_eq!(posted, [fixtures::me(), MemberId::new("liet")], "the post, then Liet's reply");
/// ```
#[derive(Debug, Clone)]
pub struct Responder {
    me: MemberId,
    members: BTreeMap<MemberId, Member>,
    joined: BTreeMap<ProjectId, BTreeSet<MemberId>>,
    next_id: MessageId,
    /// Replies given so far, to rotate their wording.
    replies: usize,
}

impl Responder {
    /// A responder for `me`, owning the members and memberships in
    /// `events`, handing out message ids after the largest one there.
    pub fn new(me: MemberId, events: &[DomainEvent]) -> Self {
        let mut members = BTreeMap::new();
        let mut joined: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
        let mut last = None;
        for event in events {
            match event {
                DomainEvent::MemberUpserted(member) => {
                    members.insert(member.id.clone(), member.clone());
                }
                DomainEvent::Joined { project, member } => {
                    joined
                        .entry(project.clone())
                        .or_default()
                        .insert(member.clone());
                }
                DomainEvent::Posted(message) => last = last.max(Some(message.id.clone())),
                _ => {}
            }
        }
        Self {
            me,
            members,
            joined,
            next_id: last.map_or(MessageId::new(1u64), |id| id.next()),
            replies: 0,
        }
    }

    /// The events that follow `command`, sent at `now`, in the order they
    /// happen.
    pub fn handle(&mut self, command: Command, now: Timestamp) -> Vec<Timed> {
        match command {
            Command::Post { about, text } => self.post(about, text, now),
        }
    }

    /// The post itself, at once, then each replying agent at work and its
    /// reply.
    fn post(&mut self, about: About, text: String, now: Timestamp) -> Vec<Timed> {
        let responders = self.responders(&about, &text);
        let quote = quote(&text);
        let mut timeline = vec![Timed {
            after: SignedDuration::ZERO,
            event: self.chat(&about, now, self.me.clone(), text),
        }];
        for (i, agent) in responders.into_iter().enumerate() {
            let before = self.presence(&agent);
            let replies_at = FIRST_REPLY + STAGGER * i32::try_from(i).unwrap_or(i32::MAX);
            let reply = self.reply(&agent, &quote);
            timeline.push(Timed {
                after: PICKUP,
                event: self.presence_changed(&agent, Presence::Working),
            });
            timeline.push(Timed {
                after: replies_at,
                event: self.chat(&about, now + replies_at, agent.clone(), reply),
            });
            timeline.push(Timed {
                after: replies_at,
                event: self.presence_changed(&agent, before),
            });
        }
        // Stable, so events at the same moment keep their order.
        timeline.sort_by_key(|t| t.after);
        timeline
    }

    /// The agents that reply to `text` posted in `about`, in order.
    fn responders(&self, about: &About, text: &str) -> Vec<MemberId> {
        match about {
            About::Project(project) => {
                let coordinator = self.coordinator(project);
                let mut mentioned = Vec::new();
                for name in mentions(text) {
                    let agent = match name.to_string().as_str() {
                        "coordinator" => coordinator.clone(),
                        _ => Some(name),
                    };
                    if let Some(agent) = agent.filter(|a| self.is_agent_of(a, project))
                        && !mentioned.contains(&agent)
                    {
                        mentioned.push(agent);
                    }
                }
                if mentioned.is_empty() {
                    coordinator.into_iter().collect()
                } else {
                    mentioned
                }
            }
            About::Direct(direct) => direct
                .other(&self.me)
                .filter(|other| self.agent_role(other).is_some())
                .cloned()
                .into_iter()
                .collect(),
            About::Host(_) => Vec::new(),
        }
    }

    /// The coordinator who joined `project`.
    fn coordinator(&self, project: &ProjectId) -> Option<MemberId> {
        self.joined
            .get(project)?
            .iter()
            .find(|m| self.agent_role(m) == Some(AgentRole::Coordinator))
            .cloned()
    }

    /// Whether `member` is an agent that joined `project`.
    fn is_agent_of(&self, member: &MemberId, project: &ProjectId) -> bool {
        self.agent_role(member).is_some()
            && self.joined.get(project).is_some_and(|j| j.contains(member))
    }

    fn agent_role(&self, member: &MemberId) -> Option<AgentRole> {
        Some(self.members.get(member)?.agent()?.role)
    }

    fn presence(&self, member: &MemberId) -> Presence {
        self.members
            .get(member)
            .and_then(Member::agent)
            .map(|a| a.presence)
            .unwrap_or_default()
    }

    /// What `agent` says back, quoting the message. The wording rotates
    /// with each reply, so a conversation doesn't repeat itself and tests
    /// stay deterministic.
    fn reply(&mut self, agent: &MemberId, quote: &str) -> String {
        let lines: &[&str] = match self.agent_role(agent) {
            Some(AgentRole::Coordinator) => &[
                "On it: \"{}\". I'll dispatch someone and report back here.",
                "Noted \"{}\". Checking who's free.",
            ],
            _ => &[
                "Looking at \"{}\" now.",
                "Starting on \"{}\"; I'll post when there's something to see.",
            ],
        };
        let line = lines[self.replies % lines.len()];
        self.replies += 1;
        line.replace("{}", quote)
    }

    /// A chat message from `from`, with the next id.
    fn chat(&mut self, about: &About, at: Timestamp, from: MemberId, text: String) -> DomainEvent {
        let id = self.next_id.clone();
        self.next_id = id.next();
        DomainEvent::Posted(Message {
            id,
            at,
            about: about.clone(),
            content: Content::Chat(Chat {
                from,
                mentions: mentions(&text),
                text,
            }),
        })
    }

    /// `agent` now doing `presence`, kept here too since the mock owns it.
    fn presence_changed(&mut self, agent: &MemberId, presence: Presence) -> DomainEvent {
        if let Some(a) = self.members.get_mut(agent).and_then(Member::agent_mut) {
            a.presence = presence;
        }
        DomainEvent::PresenceChanged {
            member: agent.clone(),
            presence,
        }
    }
}

/// `text` without its mentions, cut at a word to fit [`QUOTE_WIDTH`]
/// columns.
fn quote(text: &str) -> String {
    let words: Vec<&str> = text
        .split_whitespace()
        .filter(|w| !w.starts_with('@'))
        .collect();
    let plain = words.join(" ");
    // Not at hyphens: "gc-…" reads worse than leaving the word out.
    let options = Options::new(QUOTE_WIDTH).word_splitter(WordSplitter::NoHyphenation);
    let lines = textwrap::wrap(&plain, options);
    match lines.as_slice() {
        [] => String::new(),
        [only] => only.to_string(),
        [first, ..] => format!("{first}…"),
    }
}
