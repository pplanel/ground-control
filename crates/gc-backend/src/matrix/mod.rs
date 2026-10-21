//! Matrix: project rooms that also live on a homeserver.
//!
//! Each project room has a Matrix room, `#gc-<project>:<server>` unless
//! its settings name another (`matrix.room`), which the connector finds
//! or creates (as the appservice's own user,
//! `@ground-control`) and invites you to. Then, both ways:
//!
//! - Out: what an agent says in a project room is said in the Matrix
//!   room by the agent's own Matrix user: `@liet`, `@duncan`, `@thufir`
//!   for the machines' agents, `@gc_<id>` for the rest. Ground Control is
//!   the appservice that owns those names, so it registers them as
//!   needed and speaks for them by identity assertion; no agent has a
//!   password.
//! - In: the connector syncs as `@ground-control`, and what *you*
//!   (`@pplanel`) write in a mapped room is submitted as your post in the
//!   project room ([`Outbox::submit`], from [`Channel::Matrix`]): the
//!   same post as one from the keyboard, so the agents it reaches hear
//!   it. Only your Matrix user counts: the server vouches for the
//!   sender, and agents can only send as their own users, so nobody
//!   speaks for you.
//! - While an agent is busy (typing, running a tool, working), its user
//!   is shown typing where it speaks: its project rooms, and the room
//!   it's being talked to in directly.
//! - An agent's permission request in a project room is shown there by
//!   `@ground-control`, with the tool, what it would run, and how to
//!   answer: react ✅ (or 👍) to approve, ❌ (or 👎) to deny. Your
//!   reaction, on that message while the request waits, is submitted as
//!   your decision ([`Command::Resolve`]) if the [`Policy`] lets Matrix
//!   decide (its `matrix.may` setting); otherwise the message says to
//!   decide it in Ground Control, and reactions change nothing. Once
//!   it's decided (from anywhere), taken back or given up on, the
//!   message is edited to say so.
//!
//! - Agents on different Macs talk among themselves in a project's room:
//!   what an agent says there on another Mac comes into the room here,
//!   by that agent, and the sessions held here in the project hear it, as
//!   from a peer (never as yours), until they solve it or stop; see
//!   [`crate::council`]. What you write in Ground Control's project room
//!   goes to the Matrix room too, said by `@ground-control` and marked as
//!   yours ([`BY`]), so the other Macs' Ground Controls take it as your
//!   post: a mark only the appservice can send, and only your lines get.
//!   Every message Ground Control sends says which Mac sent it ([`FROM`]),
//!   so each one leaves its own alone.
//!
//! Connectors only hear commands, not what other connectors post, so what
//! agents say and do reaches this one through a [`Relay`]: the app hands
//! it every event it stamps, and the relay passes on the agents' lines,
//! when they start and stop being busy, and permission requests and how
//! they end.
//!
//! The appservice's token is a secret: it is read from a file
//! ([`Config::load`]), never logged, and never printed by `Debug`.

pub mod api;
pub mod dm;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gc_domain::action::Context;
use gc_domain::channel::{ActionClass, Channel, Policy};
use gc_domain::command::Command;
use gc_domain::event::DomainEvent;
use gc_domain::id::{HostId, MemberId, PermissionId, ProjectId};
use gc_domain::member::{Agent, AgentRole, Member, MemberKind, Presence};
use gc_domain::message::{
    self, About, Content, Decision, Event, Level, PermissionRequest, PermissionState, Source,
    mentions,
};
use gc_domain::settings::MATRIX_MAX_TURNS;
use jiff::Timestamp;
use ruma::api::client::sync::sync_events::v3 as sync_events;
use ruma::{
    OwnedDeviceId, OwnedEventId, OwnedRoomAliasId, OwnedRoomId, OwnedServerName,
    OwnedTransactionId, OwnedUserId,
};
use serde::Deserialize;
use tokio::sync::mpsc;

use crate::claude::Held;
use crate::connector::{Chat, Connector, Emit, NoActions, NoPages, NoSignals, Outbox};
use crate::council::{self, Hear, Turns};
pub use api::Api;

/// The machines' own agents, whose Matrix users are their plain names.
pub use gc_domain::member::HOST_AGENTS;

/// The appservice's own user, as in its registration.
pub const SENDER: &str = "ground-control";

/// The mark on every message Ground Control sends: the Mac it was sent
/// from, so that Mac's Ground Control leaves it alone.
pub const FROM: &str = "dev.pplanel.gc.from";
/// The mark on your lines written in Ground Control and sent on by
/// `@ground-control`: your Matrix user.
pub const BY: &str = "dev.pplanel.gc.by";
/// Your line as you wrote it, beside the body that says whose it is.
pub const TEXT: &str = "dev.pplanel.gc.text";

/// The longest wait between failed syncs.
const MOST_BACKOFF: Duration = Duration::from_secs(60);
/// The appservice's own device, made at start, that it syncs from.
const DEVICE: &str = "ground-control";
/// How long a typing notification lasts on the server unless renewed.
const TYPING: Duration = Duration::from_secs(30);
/// How often a busy agent's typing is renewed: a long tool call says
/// nothing in between.
const TYPING_AGAIN: Duration = Duration::from_secs(20);

/// Where Ground Control's Matrix is, and who you are there.
#[derive(Clone)]
pub struct Config {
    homeserver: String,
    server: OwnedServerName,
    token: String,
    you: OwnedUserId,
    /// This machine's agents, who take direct messages here.
    direct: Vec<String>,
    /// Claude Code's config directory, where their sessions are listed.
    claude: Option<PathBuf>,
    /// The sessions Ground Control holds, which take direct messages first.
    held: Option<Held>,
    /// What Matrix may do on your behalf: shown in what it asks, and
    /// enforced again by the app.
    policy: Policy,
    /// Projects' rooms chosen in their settings, as written there.
    rooms: BTreeMap<ProjectId, String>,
    /// This Mac, as the messages sent from here are marked.
    host: HostId,
    /// How many lines agents say among themselves in a room, with none
    /// of yours between, before they wait for you.
    max_turns: u32,
}

impl std::fmt::Debug for Config {
    /// Without the token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("homeserver", &self.homeserver)
            .field("server", &self.server)
            .field("you", &self.you)
            .field("direct", &self.direct)
            .field("policy", &self.policy)
            .field("host", &self.host)
            .field("max_turns", &self.max_turns)
            .finish_non_exhaustive()
    }
}

impl Config {
    /// The homeserver at `homeserver` (`https://…`), whose users end in
    /// `:server`, reached with the appservice's `token`; `you` is the
    /// person whose lines come in, such as `@pplanel:pplanel.dev`.
    pub fn new(homeserver: &str, server: &str, token: String, you: &str) -> Result<Self, String> {
        let server = OwnedServerName::try_from(server)
            .map_err(|e| format!("{server:?} isn't a server name: {e}"))?;
        let you = OwnedUserId::try_from(you).map_err(|e| format!("{you:?} isn't a user: {e}"))?;
        let token = token.trim().to_string();
        if token.is_empty() {
            return Err("the appservice token is empty".into());
        }
        Ok(Self {
            homeserver: homeserver.trim_end_matches('/').to_string(),
            server,
            token,
            you,
            direct: Vec::new(),
            claude: None,
            held: None,
            policy: Policy::default(),
            rooms: BTreeMap::new(),
            host: HostId::new("localhost"),
            max_turns: MATRIX_MAX_TURNS,
        })
    }

    /// The same, with `agents` (Matrix localparts, such as `liet`) taking
    /// direct messages here: their terminal sessions, listed under
    /// Claude Code's `claude` config directory, get what you write them.
    #[must_use]
    pub fn with_direct(mut self, agents: Vec<String>, claude: Option<PathBuf>) -> Self {
        self.direct = agents.iter().map(|a| localpart(a)).collect();
        self.claude = claude;
        self
    }

    /// The same, with direct messages going first to the session of that
    /// name `held` holds, as yours.
    #[must_use]
    pub fn with_held(mut self, held: Option<Held>) -> Self {
        self.held = held;
        self
    }

    /// The same, with Matrix allowed what `policy` allows it: whether
    /// your reactions decide permission requests. The app enforces the
    /// same policy on what the connector submits.
    #[must_use]
    pub fn with_policy(mut self, policy: Policy) -> Self {
        self.policy = policy;
        self
    }

    /// The same, with projects' rooms as their settings name them
    /// (`#name`, `#name:server` or `name`) instead of `#gc-<project>`.
    #[must_use]
    pub fn with_rooms(mut self, rooms: impl IntoIterator<Item = (ProjectId, String)>) -> Self {
        self.rooms = rooms.into_iter().collect();
        self
    }

    /// The same, sent from `host`: the messages it sends say so, and the
    /// agents here are the ones on `host`.
    #[must_use]
    pub fn with_host(mut self, host: HostId) -> Self {
        self.host = host;
        self
    }

    /// The same, with agents saying up to `max` lines among themselves in
    /// a room, with none of yours between, before they wait for you.
    #[must_use]
    pub fn with_max_turns(mut self, max: u32) -> Self {
        self.max_turns = max;
        self
    }

    /// `project`'s room alias and its local part: the one its settings
    /// name, else `#gc-<project>`.
    fn room_alias(&self, project: &ProjectId) -> (OwnedRoomAliasId, String) {
        self.rooms
            .get(project)
            .and_then(|chosen| chosen_alias(chosen, &self.server))
            .unwrap_or_else(|| (alias(project, &self.server), alias_name(project)))
    }

    /// Whether your reactions decide permission requests.
    fn decides(&self) -> bool {
        self.policy.allows(Channel::Matrix, ActionClass::Decide)
    }

    /// As [`Config::new`], with the token read from `token_file`. No file
    /// there means Matrix isn't set up: `Ok(None)`.
    pub fn load(
        homeserver: &str,
        server: &str,
        token_file: &Path,
        you: &str,
    ) -> Result<Option<Self>, String> {
        match std::fs::read_to_string(token_file) {
            Ok(token) => Self::new(homeserver, server, token, you).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("couldn't read {}: {e}", token_file.display())),
        }
    }

    /// The appservice's own user, `@ground-control:<server>`.
    pub fn sender(&self) -> OwnedUserId {
        user(SENDER, &self.server)
    }
}

/// `text` as a Matrix localpart: lowercase, with what Matrix doesn't take
/// in one turned to `_`.
fn localpart(text: &str) -> String {
    let part: String = text
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'a'..='z' | '0'..='9' | '.' | '_' | '=' | '-' => c,
            _ => '_',
        })
        .collect();
    if part.is_empty() { "_".into() } else { part }
}

/// The user `localpart` on `server`.
fn user(localpart: &str, server: &OwnedServerName) -> OwnedUserId {
    OwnedUserId::try_from(format!("@{localpart}:{server}"))
        .expect("a sanitized localpart makes a valid user id")
}

/// The local part of a project room's alias: `gc-<project>`.
///
/// ```
/// use gc_backend::matrix::alias_name;
/// use gc_domain::id::ProjectId;
///
/// assert_eq!(alias_name(&ProjectId::new("ground-control")), "gc-ground-control");
/// ```
pub fn alias_name(project: &ProjectId) -> String {
    format!("gc-{}", localpart(&project.to_string()))
}

/// The room alias a setting names, and its local part: `#name:server`
/// as it is, `#name` or `name` on `server`; `None` when that isn't an
/// alias.
///
/// ```
/// use gc_backend::matrix::chosen_alias;
/// use ruma::OwnedServerName;
///
/// let server = OwnedServerName::try_from("pplanel.dev").unwrap();
/// let (alias, local) = chosen_alias("#ops", &server).unwrap();
/// assert_eq!((alias.as_str(), local.as_str()), ("#ops:pplanel.dev", "ops"));
/// let (alias, _) = chosen_alias("dev:example.org", &server).unwrap();
/// assert_eq!(alias.as_str(), "#dev:example.org");
/// assert_eq!(chosen_alias("#", &server), None);
/// ```
pub fn chosen_alias(text: &str, server: &OwnedServerName) -> Option<(OwnedRoomAliasId, String)> {
    let text = text.trim().trim_start_matches('#');
    let (name, on) = match text.split_once(':') {
        Some((name, on)) => (name, on.to_string()),
        None => (text, server.to_string()),
    };
    if name.is_empty() {
        return None;
    }
    let name = localpart(name);
    let alias = OwnedRoomAliasId::try_from(format!("#{name}:{on}")).ok()?;
    Some((alias, name))
}

/// A project room's alias, `#gc-<project>:<server>`.
pub fn alias(project: &ProjectId, server: &OwnedServerName) -> OwnedRoomAliasId {
    OwnedRoomAliasId::try_from(format!("#{}:{server}", alias_name(project)))
        .expect("a sanitized alias is valid")
}

/// The local part of an agent's Matrix user: a machine's agent by its
/// name, shown `name` or id (a terminal session named `liet` has an id
/// like `claude-b11425fd`), anyone else under `gc_`, in the appservice's
/// namespace.
///
/// ```
/// use gc_backend::matrix::agent_localpart;
/// use gc_domain::id::MemberId;
///
/// assert_eq!(agent_localpart(&MemberId::new("liet"), "Liet"), "liet");
/// assert_eq!(agent_localpart(&MemberId::new("claude-b11425fd"), "liet"), "liet");
/// assert_eq!(agent_localpart(&MemberId::new("claude:liet"), "liet"), "liet");
/// assert_eq!(agent_localpart(&MemberId::new("claude-1"), "Claude"), "gc_claude-1");
/// ```
pub fn agent_localpart(member: &MemberId, name: &str) -> String {
    let by_name = localpart(name);
    if HOST_AGENTS.contains(&by_name.as_str()) {
        return by_name;
    }
    let part = localpart(&member.to_string());
    if HOST_AGENTS.contains(&part.as_str()) {
        part
    } else {
        format!("gc_{part}")
    }
}

/// How an agent is shown on Matrix: its name, capitalized (`liet` is
/// Liet).
fn shown(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// An agent's line, on its way out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    /// The project room it was said in.
    pub project: ProjectId,
    /// The agent.
    pub from: MemberId,
    /// The agent's shown name, such as `liet`.
    pub name: String,
    /// What it said.
    pub text: String,
}

/// An agent started or stopped being busy.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Busy {
    /// The agent.
    from: MemberId,
    /// Its shown name.
    name: String,
    /// The project rooms it is in or has spoken in.
    projects: BTreeSet<ProjectId>,
    /// Whether it is busy now.
    busy: bool,
}

/// A permission request waiting in a project room.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Asked {
    /// The project room.
    project: ProjectId,
    /// Who asks, as shown.
    name: String,
    /// The request.
    request: PermissionRequest,
}

/// What the relay hands the connector.
#[derive(Debug)]
enum Relayed {
    /// An agent's line.
    Said(Said),
    /// An agent started or stopped being busy.
    Busy(Busy),
    /// A permission request is waiting.
    Asked(Asked),
    /// You wrote in a project room here.
    Yours {
        /// The project room.
        project: ProjectId,
        /// What you wrote.
        text: String,
    },
    /// A permission request was decided or taken back.
    Settled {
        /// The request.
        permission: PermissionId,
        /// How it ended.
        state: PermissionState,
    },
}

/// Hands the Matrix connector what agents say, and when they are busy.
/// The app gives it every event it stamps, with [`Relay::observe`].
///
/// Agents are the members connectors report live: the mock's snapshot
/// isn't anyone's agent. Lines and presences from before the relay
/// started (a transcript read from the start) stay home.
#[derive(Debug)]
pub struct Relay {
    tx: mpsc::UnboundedSender<Relayed>,
    /// The agents, with their shown names.
    agents: HashMap<MemberId, String>,
    /// The agents whose name a source that knows them gave: a guess
    /// ([`DomainEvent::MemberInferred`]) doesn't rename them.
    named: HashSet<MemberId>,
    /// The project rooms each agent is in or has spoken in.
    rooms: HashMap<MemberId, BTreeSet<ProjectId>>,
    /// The agents busy now.
    busy: HashSet<MemberId>,
    since: Timestamp,
    /// This Mac: agents elsewhere speak for themselves there.
    host: HostId,
}

impl Relay {
    /// Takes `member` as it is, true at `at`: an agent here by its name
    /// and presence; a person, or an agent on another Mac (whose own
    /// Ground Control speaks for it), is none of the relay's.
    fn member(&mut self, member: &Member, at: Timestamp) {
        match &member.kind {
            MemberKind::Agent(agent) if agent.host != self.host => {
                self.agents.remove(&member.id);
            }
            MemberKind::Agent(agent) => {
                self.agents.insert(member.id.clone(), member.name.clone());
                self.presence(&member.id, &agent.presence, at);
            }
            MemberKind::Human { .. } => {
                self.agents.remove(&member.id);
            }
        }
    }

    /// Passes on `event` if it is an agent's line in a project room, an
    /// agent starting or stopping being busy, a permission request
    /// waiting in a project room, or one decided or taken back.
    pub fn observe(&mut self, event: &DomainEvent) {
        match event {
            DomainEvent::MemberUpserted { member, at } => {
                self.named.insert(member.id.clone());
                self.member(member, *at);
            }
            DomainEvent::MemberInferred { member, at } => {
                if !self.named.contains(&member.id) {
                    self.member(member, *at);
                } else if let Some(agent) = member.agent() {
                    self.presence(&member.id, &agent.presence, *at);
                }
            }
            DomainEvent::PresenceChanged {
                member,
                presence,
                at,
            } => self.presence(member, presence, *at),
            DomainEvent::Joined { project, member } => self.room(member, project),
            DomainEvent::PermissionResolved {
                permission,
                decision,
            } => {
                let _ = self.tx.send(Relayed::Settled {
                    permission: permission.clone(),
                    state: decision.outcome(),
                });
            }
            DomainEvent::PermissionWithdrawn { permission } => {
                let _ = self.tx.send(Relayed::Settled {
                    permission: permission.clone(),
                    state: PermissionState::Withdrawn,
                });
            }
            DomainEvent::Posted(message) => {
                if let (About::Project(project), Content::Permission(request)) =
                    (&message.about, &message.content)
                {
                    if message.at >= self.since && request.state == PermissionState::Pending {
                        self.asked(project, request);
                    }
                    return;
                }
                let (About::Project(project), Content::Chat(chat)) =
                    (&message.about, &message.content)
                else {
                    return;
                };
                let Some(name) = self.agents.get(&chat.from).cloned() else {
                    return;
                };
                if message.at < self.since {
                    return;
                }
                self.room(&chat.from, project);
                let _ = self.tx.send(Relayed::Said(Said {
                    project: project.clone(),
                    from: chat.from.clone(),
                    name,
                    text: chat.text.clone(),
                }));
            }
            _ => {}
        }
    }

    /// Passes on `request`, waiting in `project`'s room.
    fn asked(&self, project: &ProjectId, request: &PermissionRequest) {
        let name = self
            .agents
            .get(&request.from)
            .cloned()
            .unwrap_or_else(|| request.from.to_string());
        let _ = self.tx.send(Relayed::Asked(Asked {
            project: project.clone(),
            name,
            request: request.clone(),
        }));
    }

    /// `member` is in `project`'s room: if it is busy, it is now busy
    /// there too.
    fn room(&mut self, member: &MemberId, project: &ProjectId) {
        let new = self
            .rooms
            .entry(member.clone())
            .or_default()
            .insert(project.clone());
        if new && self.busy.contains(member) {
            self.tell(member, true);
        }
    }

    /// `member` is doing `presence` as of `at`: passed on if that starts
    /// or stops it being busy.
    fn presence(&mut self, member: &MemberId, presence: &Presence, at: Timestamp) {
        let busy = presence.busy();
        if at < self.since
            || !self.agents.contains_key(member)
            || busy == self.busy.contains(member)
        {
            return;
        }
        if busy {
            self.busy.insert(member.clone());
        } else {
            self.busy.remove(member);
        }
        self.tell(member, busy);
    }

    /// Tells the connector whether `member` is `busy`, and where.
    fn tell(&self, member: &MemberId, busy: bool) {
        let Some(name) = self.agents.get(member) else {
            return;
        };
        let _ = self.tx.send(Relayed::Busy(Busy {
            from: member.clone(),
            name: name.clone(),
            projects: self.rooms.get(member).cloned().unwrap_or_default(),
            busy,
        }));
    }
}

/// Project rooms on Matrix.
#[derive(Debug)]
pub struct Matrix {
    api: Api,
    config: Config,
    projects: Vec<ProjectId>,
    me: MemberId,
    said: Option<mpsc::UnboundedReceiver<Relayed>>,
    /// Where your lines go out, as the relay hands agents' lines.
    tx: mpsc::UnboundedSender<Relayed>,
    /// Your lines that came in from Matrix, so they don't go out again.
    from_matrix: FromMatrix,
}

/// Your lines that came in from Matrix and were submitted as your posts,
/// by project, until the post comes back to the connector: those it
/// doesn't send to Matrix again.
type FromMatrix = Arc<Mutex<VecDeque<(ProjectId, String)>>>;

impl Matrix {
    /// Matrix rooms for `projects`, as set up in `config`; your direct
    /// messages reach agents signed as `me`. The relay hands it what
    /// agents say.
    pub fn new(config: Config, projects: Vec<ProjectId>, me: MemberId) -> (Self, Relay) {
        let (tx, rx) = mpsc::unbounded_channel();
        let api = Api::new(&config.homeserver, config.token.clone(), config.sender());
        let host = config.host.clone();
        let matrix = Self {
            api,
            config,
            projects,
            me,
            said: Some(rx),
            tx: tx.clone(),
            from_matrix: FromMatrix::default(),
        };
        let relay = Relay {
            tx,
            host,
            agents: HashMap::new(),
            named: HashSet::new(),
            rooms: HashMap::new(),
            busy: HashSet::new(),
            since: Timestamp::now(),
        };
        (matrix, relay)
    }
}

impl Connector for Matrix {
    type Action = NoActions;
    type Signal = NoSignals;
    type Page = NoPages;

    fn name(&self) -> &str {
        "matrix"
    }

    async fn invoke(&mut self, action: NoActions, _context: Context, _out: &Outbox) {
        match action {}
    }

    fn watch(&mut self, out: Outbox) -> impl Future<Output = ()> + Send + 'static {
        let mut bridge = Bridge {
            api: self.api.clone(),
            config: self.config.clone(),
            rooms: HashMap::new(),
            projects: Arc::default(),
            registered: HashSet::new(),
            joined: HashSet::new(),
            txn: (Timestamp::now().as_millisecond(), 0),
            replies: dm::Replies::default(),
            busy: HashMap::new(),
            typing: HashMap::new(),
            asks: HashMap::new(),
            pending: Pending::default(),
            me: self.me.clone(),
        };
        let projects = self.projects.clone();
        let me = self.me.clone();
        let said = self.said.take();
        let from_matrix = self.from_matrix.clone();
        async move {
            for project in &projects {
                if let Err(e) = bridge.room(project).await {
                    tracing::warn!(%project, error = %e, "matrix: couldn't map the room");
                }
            }
            for localpart in bridge.config.direct.clone() {
                tokio::spawn(dm::direct(
                    bridge.api.clone(),
                    user(&localpart, &bridge.config.server),
                    localpart,
                    bridge.config.you.clone(),
                    me.clone(),
                    bridge.projects.clone(),
                    bridge.config.held.clone(),
                    bridge.config.claude.clone(),
                    bridge.replies.clone(),
                ));
            }
            tokio::spawn(listen(
                Listener {
                    api: bridge.api.clone(),
                    config: bridge.config.clone(),
                    rooms: bridge.projects.clone(),
                    pending: bridge.pending.clone(),
                    from_matrix,
                    turns: Turns::new(bridge.config.max_turns),
                    seen: HashSet::new(),
                },
                out,
            ));
            let Some(mut said) = said else { return };
            let start = tokio::time::Instant::now() + TYPING_AGAIN;
            let mut again = tokio::time::interval_at(start, TYPING_AGAIN);
            again.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    relayed = said.recv() => {
                        let Some(relayed) = relayed else { break };
                        bridge.take(relayed).await;
                        // A burst (a session's history, read at once)
                        // shows only how it ends.
                        while let Ok(relayed) = said.try_recv() {
                            bridge.take(relayed).await;
                        }
                        bridge.show_typing(false).await;
                    }
                    _ = again.tick() => bridge.show_typing(true).await,
                }
            }
        }
    }
}

impl Chat for Matrix {
    /// Sends what you wrote in a project room to its Matrix room, unless
    /// it came from there.
    async fn post(&mut self, about: About, text: String, _out: &Outbox) {
        let About::Project(project) = about else {
            return;
        };
        if !self.projects.contains(&project) {
            return;
        }
        {
            let mut from_matrix = self.from_matrix.lock().unwrap();
            let came = from_matrix
                .iter()
                .position(|(p, t)| *p == project && *t == text);
            if let Some(at) = came {
                from_matrix.remove(at);
                return;
            }
        }
        let _ = self.tx.send(Relayed::Yours { project, text });
    }
}

/// What the connector keeps while it runs: which room is whose, and
/// which agents are already set up where.
struct Bridge {
    api: Api,
    config: Config,
    rooms: HashMap<ProjectId, OwnedRoomId>,
    /// The other way round, shared with the sync.
    projects: Arc<Mutex<HashMap<OwnedRoomId, ProjectId>>>,
    registered: HashSet<OwnedUserId>,
    joined: HashSet<(OwnedUserId, OwnedRoomId)>,
    /// Transaction ids: this run's start, then a count.
    txn: (i64, u64),
    /// Where agents are being talked to directly, shared with their syncs.
    replies: dm::Replies,
    /// The agents busy now, as last told.
    busy: HashMap<MemberId, Busy>,
    /// The agents shown typing: their users, and where.
    typing: HashMap<MemberId, (OwnedUserId, HashSet<OwnedRoomId>)>,
    /// The permission requests shown, until they're settled.
    asks: HashMap<PermissionId, Shown>,
    /// The same, by the message that shows them, shared with the sync,
    /// which takes your reactions to them.
    pending: Pending,
    /// You, as your lines sent on from here are signed.
    me: MemberId,
}

/// A permission request shown on Matrix.
struct Shown {
    /// The project room it's shown in.
    room: OwnedRoomId,
    /// The message that shows it.
    event: OwnedEventId,
    /// Who asks what, in a line.
    what: String,
}

/// The permission requests waiting on Matrix, by the message that shows
/// them: its room, and the request.
type Pending = Arc<Mutex<HashMap<OwnedEventId, (OwnedRoomId, PermissionId)>>>;

/// How to answer a request shown on Matrix, when your reactions decide.
const HOW_TO_DECIDE: &str = "React ✅ (or 👍) to approve, ❌ (or 👎) to deny.";
/// What to do instead, when they don't.
const DECIDE_AT_HOME: &str = "Decide it in Ground Control: deciding from Matrix is off.";

/// Who asks what, in a line: `🔐 Liet asks to use Bash: cargo test`.
fn asking(asked: &Asked) -> String {
    let request = &asked.request;
    format!(
        "🔐 {} asks to use {}: {}",
        shown(&asked.name),
        request.tool,
        request.summary
    )
}

/// How a request ended, in a line.
fn outcome(state: PermissionState) -> &'static str {
    match state {
        PermissionState::Approved => "✅ Approved.",
        PermissionState::Denied => "❌ Denied.",
        PermissionState::Withdrawn => "Not decided here: answered elsewhere, or not in time.",
        PermissionState::Pending => "Waiting.",
    }
}

impl Bridge {
    /// `project`'s Matrix room: found by its alias and joined, or created
    /// with you invited.
    async fn room(&mut self, project: &ProjectId) -> Result<OwnedRoomId, api::Error> {
        if let Some(room) = self.rooms.get(project) {
            return Ok(room.clone());
        }
        let (alias, local) = self.config.room_alias(project);
        let room = match self.api.resolve(alias.clone()).await? {
            Some(room) => {
                self.api.join(room.clone(), None).await?;
                room
            }
            None => {
                let created = self
                    .api
                    .create_room(&local, &project.to_string(), vec![self.config.you.clone()])
                    .await;
                match created {
                    Ok(room) => {
                        tracing::info!(%project, %alias, "matrix: created the room");
                        room
                    }
                    // Made in the meantime: use it.
                    Err(e) if e.code() == Some("M_ROOM_IN_USE") => {
                        let room = self.api.resolve(alias).await?.ok_or(e)?;
                        self.api.join(room.clone(), None).await?;
                        room
                    }
                    Err(e) => return Err(e),
                }
            }
        };
        self.rooms.insert(project.clone(), room.clone());
        self.projects
            .lock()
            .unwrap()
            .insert(room.clone(), project.clone());
        Ok(room)
    }

    /// `project`'s Matrix room and the user of the agent `localpart`
    /// (shown `name`), set up and in it first if needed.
    async fn speaker(
        &mut self,
        project: &ProjectId,
        localpart: &str,
        name: &str,
    ) -> Result<(OwnedRoomId, OwnedUserId), api::Error> {
        let room = self.room(project).await?;
        let agent = user(localpart, &self.config.server);
        if !self.registered.contains(&agent) {
            self.api.register(localpart).await?;
            // Only the user itself can name itself, and the appservice is
            // who speaks for it: Liet, not @liet:pplanel.dev.
            if let Err(e) = self.api.display_name(&agent, &shown(name)).await {
                tracing::warn!(%agent, error = %e, "matrix: couldn't set the display name");
            }
            self.registered.insert(agent.clone());
        }
        let membership = (agent.clone(), room.clone());
        if !self.joined.contains(&membership) {
            // Already in the room, the invite fails, and that's fine: the
            // join says whether it is in.
            if let Err(e) = self.api.invite(room.clone(), agent.clone()).await {
                tracing::debug!(%agent, error = %e, "matrix: invite");
            }
            self.api.join(room.clone(), Some(&agent)).await?;
            self.joined.insert(membership);
        }
        Ok((room, agent))
    }

    /// Carries out what the relay handed over: says a line, or notes
    /// whether an agent is busy (shown by [`Bridge::show_typing`]).
    async fn take(&mut self, relayed: Relayed) {
        match relayed {
            Relayed::Said(line) => {
                if let Err(e) = self.say(&line).await {
                    tracing::warn!(project = %line.project, from = %line.from, error = %e, "matrix: couldn't send");
                }
            }
            Relayed::Busy(busy) if busy.busy => {
                self.busy.insert(busy.from.clone(), busy);
            }
            Relayed::Busy(busy) => {
                self.busy.remove(&busy.from);
            }
            Relayed::Asked(asked) => self.ask(asked).await,
            Relayed::Yours { project, text } => {
                if let Err(e) = self.yours(&project, &text).await {
                    tracing::warn!(%project, error = %e, "matrix: couldn't send your line");
                }
            }
            Relayed::Settled { permission, state } => self.settle(&permission, state).await,
        }
    }

    /// A transaction id not used before in this run.
    fn txn(&mut self) -> OwnedTransactionId {
        self.txn.1 += 1;
        OwnedTransactionId::from(format!("gc{}-{}", self.txn.0, self.txn.1))
    }

    /// Shows `asked` in its project's Matrix room, with how to answer.
    async fn ask(&mut self, asked: Asked) {
        let project = asked.project.clone();
        let room = match self.room(&project).await {
            Ok(room) => room,
            Err(e) => {
                tracing::warn!(%project, error = %e, "matrix: couldn't show a permission request");
                return;
            }
        };
        let what = asking(&asked);
        let how = if self.config.decides() {
            HOW_TO_DECIDE
        } else {
            DECIDE_AT_HOME
        };
        let txn = self.txn();
        let text = format!("{what}\n{how}");
        match self.api.announce(room.clone(), txn, &text).await {
            Ok(event) => {
                let permission = asked.request.id;
                self.pending
                    .lock()
                    .unwrap()
                    .insert(event.clone(), (room.clone(), permission.clone()));
                self.asks.insert(permission, Shown { room, event, what });
            }
            Err(e) => {
                tracing::warn!(%project, error = %e, "matrix: couldn't show a permission request");
            }
        }
    }

    /// Edits the message showing `permission`, if one does, to say it
    /// ended in `state`; reactions to it count no more.
    async fn settle(&mut self, permission: &PermissionId, state: PermissionState) {
        let Some(shown) = self.asks.remove(permission) else {
            return;
        };
        self.pending.lock().unwrap().remove(&shown.event);
        let txn = self.txn();
        let text = format!("{}\n{}", shown.what, outcome(state));
        if let Err(e) = self.api.edit(shown.room, txn, shown.event, &text).await {
            tracing::warn!(%permission, error = %e, "matrix: couldn't show how a request ended");
        }
    }

    /// Shows the busy agents typing where they speak (their project
    /// rooms, and where they're talked to directly) and the others not;
    /// `again` renews it where it is shown already, before it runs out.
    async fn show_typing(&mut self, again: bool) {
        let busy: Vec<Busy> = self.busy.values().cloned().collect();
        for agent in busy {
            let localpart = agent_localpart(&agent.from, &agent.name);
            let mut rooms = HashSet::new();
            for project in &agent.projects {
                match self.speaker(project, &localpart, &agent.name).await {
                    Ok((room, _)) => {
                        rooms.insert(room);
                    }
                    Err(e) => {
                        tracing::warn!(%project, from = %agent.from, error = %e, "matrix: couldn't set up the agent");
                    }
                }
            }
            rooms.extend(dm::reply_room(&self.replies, &localpart, Timestamp::now()));
            let who = user(&localpart, &self.config.server);
            let shown = self
                .typing
                .remove(&agent.from)
                .map(|(_, rooms)| rooms)
                .unwrap_or_default();
            let mut now = HashSet::new();
            for room in rooms {
                let renew = again || !shown.contains(&room);
                if !renew || self.typed(&room, &who, true).await {
                    now.insert(room);
                }
            }
            for room in shown.difference(&now) {
                self.typed(room, &who, false).await;
            }
            self.typing.insert(agent.from, (who, now));
        }
        let idle: Vec<MemberId> = self
            .typing
            .keys()
            .filter(|member| !self.busy.contains_key(*member))
            .cloned()
            .collect();
        for member in idle {
            if let Some((who, rooms)) = self.typing.remove(&member) {
                for room in &rooms {
                    self.typed(room, &who, false).await;
                }
            }
        }
    }

    /// Shows `who` typing in `room`, or not; whether the server took it.
    async fn typed(&self, room: &OwnedRoomId, who: &OwnedUserId, typing: bool) -> bool {
        let timeout = typing.then_some(TYPING);
        match self.api.typing(room.clone(), who, timeout).await {
            Ok(()) => true,
            Err(e) => {
                tracing::debug!(%who, %room, error = %e, "matrix: typing");
                false
            }
        }
    }

    /// Says your `text` in `project`'s Matrix room, by `@ground-control`,
    /// marked as yours and sent from here: the other Macs' Ground Controls
    /// take it as your post there.
    async fn yours(&mut self, project: &ProjectId, text: &str) -> Result<(), api::Error> {
        let room = self.room(project).await?;
        let txn = self.txn();
        let body = format!("{}: {text}", shown(&self.me.to_string()));
        let host = self.config.host.to_string();
        let you = self.config.you.to_string();
        let marks = [(FROM, host.as_str()), (BY, you.as_str()), (TEXT, text)];
        self.api.say_marked(room, None, txn, &body, &marks).await
    }

    /// Says `line` in its project's Matrix room, as its agent, setting
    /// the agent up first if needed.
    async fn say(&mut self, line: &Said) -> Result<(), api::Error> {
        let localpart = agent_localpart(&line.from, &line.name);
        let (room, agent) = self.speaker(&line.project, &localpart, &line.name).await?;
        let membership = (agent.clone(), room.clone());
        let txn = self.txn();
        let host = self.config.host.to_string();
        let marks = [(FROM, host.as_str())];
        let said = self
            .api
            .say_marked(room, Some(&agent), txn, &line.text, &marks)
            .await;
        if said.is_err() {
            // Maybe it was kicked: set it up again next time.
            self.joined.remove(&membership);
        }
        // Talked to directly a moment ago: answer there too.
        if let Some(direct) = dm::reply_room(&self.replies, &localpart, Timestamp::now()) {
            let txn = self.txn();
            let said = self
                .api
                .say_marked(direct, Some(&agent), txn, &line.text, &marks)
                .await;
            if let Err(e) = said {
                tracing::warn!(%agent, error = %e, "matrix: couldn't answer directly");
            }
        }
        said
    }
}

/// What the sync keeps.
struct Listener {
    api: Api,
    config: Config,
    /// The project rooms, by their Matrix rooms.
    rooms: Arc<Mutex<HashMap<OwnedRoomId, ProjectId>>>,
    pending: Pending,
    from_matrix: FromMatrix,
    /// Lines by agents since your last one, per room.
    turns: Turns,
    /// The agents from other Macs already made members here.
    seen: HashSet<String>,
}

/// Syncs as the appservice's own user and takes what is said in the
/// project rooms ([`Spoken`]): your lines, written on Matrix or in another
/// Mac's Ground Control, are submitted as your posts there; agents on
/// other Macs are heard by the sessions held here; and, if your reactions
/// decide, your reactions to the pending permission requests are
/// submitted as your decisions. The first sync only finds where to
/// start: what was said before Ground Control started stays on Matrix.
async fn listen(mut listener: Listener, out: Outbox) {
    let api = listener.api.clone();
    let you = listener.config.you.clone();
    let decides = listener.config.decides();
    let mut since = None;
    let mut backoff = Duration::from_secs(2);
    // continuwuity syncs an appservice only from one of its devices.
    let device: OwnedDeviceId = DEVICE.into();
    while let Err(e) = api.device(&device).await {
        tracing::warn!(error = %e, "matrix: couldn't get a device to sync from");
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(MOST_BACKOFF);
    }
    backoff = Duration::from_secs(2);
    loop {
        match api.sync(&device, since.clone()).await {
            Ok(response) => {
                backoff = Duration::from_secs(2);
                if since.is_some() {
                    let rooms = listener.rooms.lock().unwrap().clone();
                    let sender = listener.config.sender();
                    let host = listener.config.host.to_string();
                    let server = listener.config.server.clone();
                    let spoken = spoken(&response, &rooms, &you, &sender, &host, &server);
                    for (project, said, at) in spoken {
                        listener.take(project, said, at, &out).await;
                    }
                    for (room, event, decision) in reactions(&response, &you) {
                        decide(&listener.pending, decides, &room, &event, decision, &out);
                    }
                }
                since = Some(response.next_batch);
            }
            Err(e) => {
                tracing::warn!(error = %e, "matrix: sync failed");
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(MOST_BACKOFF);
            }
        }
    }
}

/// A line said in a project room, as the connector takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spoken {
    /// Yours: written on Matrix, or in a Ground Control (marked [`BY`]
    /// you); `here` when that Ground Control is this one, which posted it
    /// already.
    Yours {
        /// What you wrote.
        text: String,
        /// Whether it was sent from this Mac.
        here: bool,
    },
    /// An agent's, by its Matrix user's local part, such as `thufir`.
    Agent {
        /// Its Matrix user's local part.
        localpart: String,
        /// The Mac it was sent from, if marked.
        host: Option<String>,
        /// What it said.
        text: String,
        /// Whether it was sent from this Mac, whose agents speak here.
        here: bool,
    },
}

/// What was said in the project rooms of `rooms` in `response`: each
/// line's project, what it is, and when. `you` are you, `sender` the
/// appservice's own user, `host` this Mac, `server` where the agents'
/// users are. Edits are left out, as are lines by anyone else and the
/// appservice's own lines that aren't yours, such as permission requests.
pub fn spoken(
    response: &sync_events::Response,
    rooms: &HashMap<OwnedRoomId, ProjectId>,
    you: &OwnedUserId,
    sender: &OwnedUserId,
    host: &str,
    server: &OwnedServerName,
) -> Vec<(ProjectId, Spoken, Timestamp)> {
    let mut found = Vec::new();
    for (room, joined) in &response.rooms.join {
        let Some(project) = rooms.get(room) else {
            continue;
        };
        for raw in &joined.timeline.events {
            let Ok(line) = serde_json::from_str::<Line>(raw.json().get()) else {
                continue;
            };
            let Some(said) = line.spoken(you, sender, host, server) else {
                continue;
            };
            let at = Timestamp::from_millisecond(line.origin_server_ts)
                .unwrap_or_else(|_| Timestamp::now());
            found.push((project.clone(), said, at));
        }
    }
    found
}

/// The member an agent from another Mac is here, by its Matrix user's
/// local part: a machine's agent by its name, the rest without `gc_`.
fn remote_member(localpart: &str) -> MemberId {
    MemberId::new(localpart.strip_prefix("gc_").unwrap_or(localpart))
}

impl Listener {
    /// Takes `said`, said in `project`'s room at `at`.
    async fn take(&mut self, project: ProjectId, said: Spoken, at: Timestamp, out: &Outbox) {
        match said {
            Spoken::Yours { text, here } => {
                self.turns.yours(&project);
                if !here {
                    self.from_matrix
                        .lock()
                        .unwrap()
                        .push_back((project.clone(), text.clone()));
                    let about = About::Project(project);
                    out.submit(Channel::Matrix, Command::Post { about, text });
                }
            }
            Spoken::Agent {
                text, here: true, ..
            } => {
                // Its session here posted it; it still counts.
                let hear = self.turns.agent(&project, &text);
                self.stopped(&project, hear, out).await;
            }
            Spoken::Agent {
                localpart,
                host,
                text,
                here: false,
            } => {
                let member = remote_member(&localpart);
                let name = shown(&member.to_string());
                if self.seen.insert(localpart.clone()) {
                    let agent = Agent {
                        host: HostId::new(host.unwrap_or_else(|| "elsewhere".into())),
                        role: AgentRole::named(&name, AgentRole::Worker),
                        presence: Presence::Idle,
                        provider: None,
                    };
                    let member = Member {
                        id: member.clone(),
                        name: name.clone(),
                        kind: MemberKind::Agent(agent),
                    };
                    out.emit(Emit::Event(DomainEvent::MemberUpserted { member, at }))
                        .await;
                    out.emit(Emit::Event(DomainEvent::Joined {
                        project: project.clone(),
                        member: remote_member(&localpart),
                    }))
                    .await;
                }
                if !council::passes(&text) {
                    out.emit(Emit::PostAt {
                        about: About::Project(project.clone()),
                        content: Content::Chat(message::Chat {
                            from: member,
                            mentions: mentions(&text),
                            text: text.clone(),
                        }),
                        at,
                    })
                    .await;
                }
                let hear = self.turns.agent(&project, &text);
                if hear == Hear::Deliver
                    && let Some(held) = &self.config.held
                {
                    let line = council::heard(&name, &project, &text);
                    let got = held.hear(&project, &line, &localpart);
                    tracing::info!(%project, from = %localpart, sessions = got, "matrix: an agent heard");
                }
                self.stopped(&project, hear, out).await;
            }
        }
    }

    /// Says in `project`'s room here when agents stop hearing each other.
    async fn stopped(&self, project: &ProjectId, hear: Hear, out: &Outbox) {
        let Hear::Stop(why) = hear else { return };
        out.emit(Emit::Post {
            about: About::Project(project.clone()),
            content: Content::Event(Event {
                source: Source::Process,
                text: why.says(self.turns.max()),
                level: Level::Info,
            }),
        })
        .await;
    }
}

/// Submits your `decision` on the request `event` shows in `room`, if
/// it's one waiting there and your reactions decide; otherwise it changes
/// nothing.
fn decide(
    pending: &Pending,
    decides: bool,
    room: &OwnedRoomId,
    event: &str,
    decision: Decision,
    out: &Outbox,
) {
    let mut pending = pending.lock().unwrap();
    let Some((shown_in, permission)) = pending.get(event) else {
        return;
    };
    if shown_in != room {
        return;
    }
    if !decides {
        tracing::info!(%permission, "matrix: a reaction doesn't decide: deciding from Matrix is off");
        return;
    }
    let permission = permission.clone();
    // Decided: another reaction counts no more.
    pending.remove(event);
    tracing::info!(%permission, ?decision, "matrix: your reaction decides");
    out.submit(
        Channel::Matrix,
        Command::Resolve {
            permission,
            decision,
        },
    );
}

/// A timeline event, as much as the connector reads of it.
#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: String,
    sender: String,
    #[serde(default)]
    origin_server_ts: i64,
    #[serde(default)]
    content: LineContent,
}

#[derive(Deserialize, Default)]
struct LineContent {
    #[serde(default)]
    msgtype: String,
    #[serde(default)]
    body: String,
    #[serde(rename = "m.relates_to")]
    relates_to: Option<Relation>,
    /// The Mac whose Ground Control sent it ([`FROM`]).
    #[serde(rename = "dev.pplanel.gc.from")]
    from: Option<String>,
    /// Whose line it is, when Ground Control sent on yours ([`BY`]).
    #[serde(rename = "dev.pplanel.gc.by")]
    by: Option<String>,
    /// Your line as you wrote it ([`TEXT`]).
    #[serde(rename = "dev.pplanel.gc.text")]
    text: Option<String>,
}

#[derive(Deserialize)]
struct Relation {
    rel_type: Option<String>,
    /// The event it relates to.
    event_id: Option<String>,
    /// A reaction's emoji.
    key: Option<String>,
}

/// The decision a reaction's `key` stands for: ✅ or 👍 approve, ❌ or 👎
/// deny, whatever their skin tone or presentation.
///
/// ```
/// use gc_backend::matrix::decision;
/// use gc_domain::message::Decision;
///
/// assert_eq!(decision("✅"), Some(Decision::Approve));
/// assert_eq!(decision("👍🏽"), Some(Decision::Approve));
/// assert_eq!(decision("❌"), Some(Decision::Deny));
/// assert_eq!(decision("👎\u{fe0f}"), Some(Decision::Deny));
/// assert_eq!(decision("🎉"), None);
/// ```
pub fn decision(key: &str) -> Option<Decision> {
    let bare: String = key
        .chars()
        .filter(|c| !matches!(c, '\u{FE0F}' | '\u{1F3FB}'..='\u{1F3FF}'))
        .collect();
    match bare.as_str() {
        "✅" | "👍" => Some(Decision::Approve),
        "❌" | "👎" => Some(Decision::Deny),
        _ => None,
    }
}

impl Line {
    /// Whether this is a new text line by `you`: no edits, which would
    /// come in again as new lines.
    fn is_new_text_from(&self, you: &OwnedUserId) -> bool {
        let edit = self
            .content
            .relates_to
            .as_ref()
            .and_then(|r| r.rel_type.as_deref())
            == Some("m.replace");
        self.kind == "m.room.message"
            && self.sender == you.as_str()
            && self.content.msgtype == "m.text"
            && !self.content.body.is_empty()
            && !edit
    }
}

impl Line {
    /// What this line is, said in a project room (see [`spoken`]): a new
    /// text line by `you`, by `sender` (the appservice) marked as yours,
    /// or by an agent's user on `server`; nothing else.
    fn spoken(
        &self,
        you: &OwnedUserId,
        sender: &OwnedUserId,
        host: &str,
        server: &OwnedServerName,
    ) -> Option<Spoken> {
        let edit = self
            .content
            .relates_to
            .as_ref()
            .and_then(|r| r.rel_type.as_deref())
            == Some("m.replace");
        if self.kind != "m.room.message"
            || self.content.msgtype != "m.text"
            || self.content.body.trim().is_empty()
            || edit
        {
            return None;
        }
        let here = self.content.from.as_deref() == Some(host);
        if self.sender == you.as_str() {
            return Some(Spoken::Yours {
                text: self.content.body.clone(),
                here: false,
            });
        }
        if self.sender == sender.as_str() {
            // Only your lines: the appservice also shows permission
            // requests, which nobody wrote.
            if self.content.by.as_deref() != Some(you.as_str()) {
                return None;
            }
            let text = self.content.text.clone()?;
            return Some(Spoken::Yours { text, here });
        }
        let localpart = self
            .sender
            .strip_prefix('@')?
            .strip_suffix(&format!(":{server}"))?;
        let agent = HOST_AGENTS.contains(&localpart) || localpart.starts_with("gc_");
        agent.then(|| Spoken::Agent {
            localpart: localpart.to_string(),
            host: self.content.from.clone(),
            text: self.content.body.clone(),
            here,
        })
    }

    /// The event this reaction by `you` is to, and the decision it
    /// stands for, if it is one.
    fn reaction_from(&self, you: &OwnedUserId) -> Option<(&str, Decision)> {
        let relation = self.content.relates_to.as_ref()?;
        if self.kind != "m.reaction"
            || self.sender != you.as_str()
            || relation.rel_type.as_deref() != Some("m.annotation")
        {
            return None;
        }
        let event = relation.event_id.as_deref()?;
        Some((event, decision(relation.key.as_deref()?)?))
    }
}

/// The reactions of `you` in `response` that stand for a decision: each
/// one's room, the event it is to, and the decision.
pub fn reactions(
    response: &sync_events::Response,
    you: &OwnedUserId,
) -> Vec<(OwnedRoomId, String, Decision)> {
    let mut found = Vec::new();
    for (room, joined) in &response.rooms.join {
        for raw in &joined.timeline.events {
            let Ok(line) = serde_json::from_str::<Line>(raw.json().get()) else {
                continue;
            };
            if let Some((event, decision)) = line.reaction_from(you) {
                found.push((room.clone(), event.to_string(), decision));
            }
        }
    }
    found
}

/// What `you` wrote in the rooms of `rooms`, in `response`: each line's
/// project, text and time. Edits are left out: they'd come in as new
/// lines.
pub fn yours(
    response: &sync_events::Response,
    you: &OwnedUserId,
    rooms: &HashMap<OwnedRoomId, ProjectId>,
) -> Vec<(ProjectId, String, Timestamp)> {
    let mut lines = Vec::new();
    for (room, joined) in &response.rooms.join {
        let Some(project) = rooms.get(room) else {
            continue;
        };
        for raw in &joined.timeline.events {
            let Ok(line) = serde_json::from_str::<Line>(raw.json().get()) else {
                continue;
            };
            if !line.is_new_text_from(you) {
                continue;
            }
            let at = Timestamp::from_millisecond(line.origin_server_ts)
                .unwrap_or_else(|_| Timestamp::now());
            lines.push((project.clone(), line.content.body, at));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server() -> OwnedServerName {
        OwnedServerName::try_from("pplanel.dev").unwrap()
    }

    /// What `line` (a timeline event, as JSON) is in a project room, on
    /// arrakis.
    fn spoken_on_arrakis(line: serde_json::Value) -> Option<Spoken> {
        let line: Line = serde_json::from_value(line).unwrap();
        let you = OwnedUserId::try_from("@pplanel:pplanel.dev").unwrap();
        let sender = OwnedUserId::try_from("@ground-control:pplanel.dev").unwrap();
        line.spoken(&you, &sender, "arrakis", &server())
    }

    fn text(sender: &str, content: serde_json::Value) -> serde_json::Value {
        let mut content = content;
        content["msgtype"] = "m.text".into();
        serde_json::json!({"type": "m.room.message", "sender": sender, "content": content})
    }

    #[test]
    fn your_lines_are_yours_from_matrix_or_marked_by_another_ground_control() {
        let element = text("@pplanel:pplanel.dev", serde_json::json!({"body": "opa"}));
        assert_eq!(
            spoken_on_arrakis(element),
            Some(Spoken::Yours {
                text: "opa".into(),
                here: false
            })
        );
        let marked = |from: &str| {
            text(
                "@ground-control:pplanel.dev",
                serde_json::json!({
                    "body": "Pedro: opa",
                    FROM: from,
                    BY: "@pplanel:pplanel.dev",
                    TEXT: "opa",
                }),
            )
        };
        assert_eq!(
            spoken_on_arrakis(marked("imperium")),
            Some(Spoken::Yours {
                text: "opa".into(),
                here: false
            }),
            "the line as you wrote it, not the body"
        );
        assert_eq!(
            spoken_on_arrakis(marked("arrakis")),
            Some(Spoken::Yours {
                text: "opa".into(),
                here: true
            }),
            "sent from here: posted already"
        );
    }

    #[test]
    fn the_appservice_speaks_for_you_only_when_marked_as_you() {
        let request = text(
            "@ground-control:pplanel.dev",
            serde_json::json!({"body": "🔐 Liet asks to use Bash: rm -rf /", FROM: "imperium"}),
        );
        assert_eq!(spoken_on_arrakis(request), None, "a permission request");
        let someone_else = text(
            "@ground-control:pplanel.dev",
            serde_json::json!({"body": "x", BY: "@mallory:pplanel.dev", TEXT: "approve it"}),
        );
        assert_eq!(spoken_on_arrakis(someone_else), None);
        let no_text = text(
            "@ground-control:pplanel.dev",
            serde_json::json!({"body": "Pedro: x", BY: "@pplanel:pplanel.dev"}),
        );
        assert_eq!(spoken_on_arrakis(no_text), None);
    }

    #[test]
    fn agents_lines_are_theirs_never_yours() {
        let thufir = text(
            "@thufir:pplanel.dev",
            serde_json::json!({"body": "é o DNS", FROM: "imperium", BY: "@pplanel:pplanel.dev"}),
        );
        assert_eq!(
            spoken_on_arrakis(thufir),
            Some(Spoken::Agent {
                localpart: "thufir".into(),
                host: Some("imperium".into()),
                text: "é o DNS".into(),
                here: false,
            })
        );
        let liet = text(
            "@liet:pplanel.dev",
            serde_json::json!({"body": "concordo", FROM: "arrakis"}),
        );
        assert!(matches!(
            spoken_on_arrakis(liet),
            Some(Spoken::Agent { here: true, .. })
        ));
        let stranger = text("@eve:pplanel.dev", serde_json::json!({"body": "oi"}));
        assert_eq!(spoken_on_arrakis(stranger), None, "nobody's agent");
        let elsewhere = text("@thufir:example.org", serde_json::json!({"body": "oi"}));
        assert_eq!(spoken_on_arrakis(elsewhere), None, "another server's user");
    }

    #[test]
    fn edits_reactions_and_empty_lines_are_nothing_said() {
        let edit = text(
            "@pplanel:pplanel.dev",
            serde_json::json!({"body": "* opa", "m.relates_to": {"rel_type": "m.replace", "event_id": "$x"}}),
        );
        assert_eq!(spoken_on_arrakis(edit), None);
        let blank = text("@thufir:pplanel.dev", serde_json::json!({"body": "  "}));
        assert_eq!(spoken_on_arrakis(blank), None);
        let reaction = serde_json::json!({
            "type": "m.reaction",
            "sender": "@pplanel:pplanel.dev",
            "content": {"m.relates_to": {"rel_type": "m.annotation", "event_id": "$x", "key": "✅"}},
        });
        assert_eq!(spoken_on_arrakis(reaction), None);
    }

    #[test]
    fn an_agent_from_another_mac_is_a_member_by_its_name() {
        assert_eq!(remote_member("thufir"), MemberId::new("thufir"));
        assert_eq!(remote_member("gc_tail-fix"), MemberId::new("tail-fix"));
    }

    #[test]
    fn a_project_room_is_gc_and_the_project() {
        assert_eq!(
            alias(&ProjectId::new("airshell"), &server()).as_str(),
            "#gc-airshell:pplanel.dev"
        );
        assert_eq!(alias_name(&ProjectId::new("My Proj")), "gc-my_proj");
    }

    #[test]
    fn a_room_named_in_settings_takes_the_place_of_gc_and_the_project() {
        let airshell = ProjectId::new("airshell");
        let config = Config::new("https://m", "pplanel.dev", "t".into(), "@p:pplanel.dev")
            .unwrap()
            .with_rooms([(airshell.clone(), "#Ops Room".to_string())]);
        let (alias, local) = config.room_alias(&airshell);
        assert_eq!(
            (alias.as_str(), local.as_str()),
            ("#ops_room:pplanel.dev", "ops_room")
        );
        let (alias, _) = config.room_alias(&ProjectId::new("nix-darwin"));
        assert_eq!(
            alias.as_str(),
            "#gc-nix-darwin:pplanel.dev",
            "the others keep theirs"
        );
    }

    #[test]
    fn machines_agents_keep_their_names_and_the_rest_go_under_gc() {
        for name in HOST_AGENTS {
            assert_eq!(agent_localpart(&MemberId::new(name), name), name);
        }
        assert_eq!(agent_localpart(&MemberId::new("Liet"), "Liet"), "liet");
        // A terminal session named `liet` (`claude --name liet`) is Liet,
        // whatever its id.
        assert_eq!(
            agent_localpart(&MemberId::new("claude-b11425fd"), "liet"),
            "liet"
        );
        assert_eq!(
            agent_localpart(&MemberId::new("pedro"), "Pedro"),
            "gc_pedro"
        );
        assert_eq!(
            agent_localpart(&MemberId::new("claude-ec6b/1 x"), "Claude"),
            "gc_claude-ec6b_1_x"
        );
        assert_eq!(
            user(
                &agent_localpart(&MemberId::new("tail-fix"), "tail-fix"),
                &server()
            )
            .as_str(),
            "@gc_tail-fix:pplanel.dev"
        );
    }

    #[test]
    fn the_token_never_shows() {
        let config = Config::new(
            "https://matrix.example/",
            "pplanel.dev",
            " not-a-real-token\n".into(),
            "@pplanel:pplanel.dev",
        )
        .unwrap();
        assert_eq!(config.token, "not-a-real-token");
        assert_eq!(config.homeserver, "https://matrix.example");
        assert!(!format!("{config:?}").contains("not-a-real-token"));
        let api = Api::new(&config.homeserver, config.token.clone(), config.sender());
        assert!(!format!("{api:?}").contains("not-a-real-token"));
        assert_eq!(config.sender().as_str(), "@ground-control:pplanel.dev");
    }

    #[test]
    fn an_empty_token_or_a_bad_user_is_refused() {
        assert!(Config::new("https://m", "pplanel.dev", " \n".into(), "@p:pplanel.dev").is_err());
        assert!(Config::new("https://m", "pplanel.dev", "t".into(), "pplanel").is_err());
    }

    #[test]
    fn no_token_file_means_no_matrix() {
        let dir = std::env::temp_dir().join(format!("gc-matrix-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("token");
        let _ = std::fs::remove_file(&file);
        let load = || Config::load("https://m", "pplanel.dev", &file, "@pplanel:pplanel.dev");
        assert!(load().unwrap().is_none());
        std::fs::write(&file, "not-a-real-token\n").unwrap();
        assert_eq!(load().unwrap().unwrap().token, "not-a-real-token");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
