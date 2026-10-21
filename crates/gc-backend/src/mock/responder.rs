//! The mock's chat: scripted agents that reply to what is posted.

use std::collections::{BTreeMap, BTreeSet};

use gc_domain::action::Context;
use gc_domain::event::DomainEvent;
use gc_domain::id::{MemberId, ProjectId};
use gc_domain::member::{AgentRole, Member, Presence};
use gc_domain::message::{self, About, Content, mentions};
use jiff::SignedDuration;
use textwrap::{Options, WordSplitter};

use crate::connector::{
    Change, Chat, Connector, Emit, NoActions, NoPages, NoSignals, Outbox, Timed,
};

/// When an agent starts working on a message, after it is posted.
const PICKUP: SignedDuration = SignedDuration::from_millis(300);
/// When the first agent replies, after the message is posted.
const FIRST_REPLY: SignedDuration = SignedDuration::from_millis(1500);
/// How much later each further agent replies than the one before.
const STAGGER: SignedDuration = SignedDuration::from_millis(900);
/// How much of the message a reply quotes, in columns.
const QUOTE_WIDTH: usize = 40;

/// The chat connector of the mock: posts what is written, and the fixture
/// agents answer.
///
/// It keeps only what the mock owns: its members and who joined which
/// project. It never keeps a copy of the world, which would go stale as
/// soon as another connector adds to it.
///
/// Who replies to a post:
/// - in a project, each agent of the project mentioned with `@name`
///   (`@coordinator` is the project's coordinator), in the order
///   mentioned; with no such mention, the coordinator;
/// - in a direct conversation, the other member, if it is an agent;
/// - people never reply, since the mock shouldn't put words in their
///   mouths.
///
/// The mock owns presence too, as claude-mesh would, so an agent's reply
/// and the mesh's own script can cross: a draft limit of the mock.
#[derive(Clone)]
pub struct Responder {
    me: MemberId,
    members: BTreeMap<MemberId, Member>,
    joined: BTreeMap<ProjectId, BTreeSet<MemberId>>,
    /// Replies given so far, to rotate their wording.
    replies: usize,
    /// Where something real carries the chat, and the mock stays out.
    quiet: Option<Quiet>,
}

impl std::fmt::Debug for Responder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Responder")
            .field("me", &self.me)
            .field("replies", &self.replies)
            .finish_non_exhaustive()
    }
}

/// Tells where the mock stays out.
type Quiet = std::sync::Arc<dyn Fn(&About) -> bool + Send + Sync>;

impl Responder {
    /// A responder for `me`, owning the members and memberships in
    /// `events`.
    pub fn new(me: MemberId, events: &[DomainEvent]) -> Self {
        let mut members = BTreeMap::new();
        let mut joined: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
        for event in events {
            match event {
                DomainEvent::MemberUpserted { member, .. } => {
                    members.insert(member.id.clone(), member.clone());
                }
                DomainEvent::Joined { project, member } => {
                    joined
                        .entry(project.clone())
                        .or_default()
                        .insert(member.clone());
                }
                _ => {}
            }
        }
        Self {
            me,
            members,
            joined,
            replies: 0,
            quiet: None,
        }
    }

    /// The post itself, at once, then each replying agent at work and its
    /// reply.
    pub fn answer(&mut self, about: &About, text: &str) -> Vec<Timed> {
        let responders = self.responders(about, text);
        let quote = quote(text);
        let mut timeline = vec![Timed::new(
            SignedDuration::ZERO,
            chat(about, self.me.clone(), text.to_string()),
        )];
        for (i, agent) in responders.into_iter().enumerate() {
            let before = self.presence(&agent);
            let replies_at = FIRST_REPLY + STAGGER * i32::try_from(i).unwrap_or(i32::MAX);
            let reply = self.reply(&agent, &quote);
            timeline.push(Timed::new(
                PICKUP,
                self.presence_changed(&agent, Presence::Working),
            ));
            timeline.push(Timed::new(replies_at, chat(about, agent.clone(), reply)));
            timeline.push(Timed::new(
                replies_at,
                self.presence_changed(&agent, before),
            ));
        }
        // Stable, so what happens at the same moment keeps its order.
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
            // The demo has no group rooms yet.
            About::Group(_) | About::Host(_) => Vec::new(),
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
            .map(|a| a.presence.clone())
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

    /// `agent` now doing `presence`, kept here too since the mock owns it.
    fn presence_changed(&mut self, agent: &MemberId, presence: Presence) -> Emit {
        if let Some(a) = self.members.get_mut(agent).and_then(Member::agent_mut) {
            a.presence = presence.clone();
        }
        Emit::Change(Change::Presence {
            member: agent.clone(),
            presence,
        })
    }
}

impl Connector for Responder {
    /// None: writing in the bar is the chat's only way in.
    type Action = NoActions;
    type Signal = NoSignals;
    type Page = NoPages;

    fn name(&self) -> &str {
        "chat"
    }

    async fn invoke(&mut self, action: NoActions, _context: Context, _out: &Outbox) {
        match action {}
    }
}

impl Responder {
    /// The same responder, staying out of the rooms where `quiet` says
    /// something real carries the chat, such as a Claude session.
    pub fn quiet_where(mut self, quiet: impl Fn(&About) -> bool + Send + Sync + 'static) -> Self {
        self.quiet = Some(std::sync::Arc::new(quiet));
        self
    }
}

impl Chat for Responder {
    async fn post(&mut self, about: About, text: String, out: &Outbox) {
        if self.quiet.as_ref().is_some_and(|quiet| quiet(&about)) {
            return;
        }
        out.play(self.answer(&about, &text));
    }
}

/// A chat line from `from` in `about`.
fn chat(about: &About, from: MemberId, text: String) -> Emit {
    Emit::Post {
        about: about.clone(),
        content: Content::Chat(message::Chat {
            from,
            mentions: mentions(&text),
            text,
        }),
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
