//! Connectors: the integrations plugged into Ground Control.
//!
//! A connector (GitHub, Linear, an MCP server, a terminal, claude-mesh…)
//! does two things. It tells: it reports what it sees, on its own, as it
//! happens. And it acts: it offers actions, each reachable by a
//! `/command` and a key, and carries them out when invoked. A connector
//! that isn't plugged brings neither its events nor its commands.
//!
//! # Writing one
//!
//! A connector's actions are an enum implementing [`Actions`]: each
//! variant is an action, and [`Actions::spec`] says how it is reached.
//! The values it keeps about things (a project's CI) are an enum
//! implementing [`Signals`], reported with [`Change::Signal`]; the pages
//! it adds to rooms (a project's workflows), an enum implementing
//! [`Pages`], what they show reported with [`Change::Page`]. A page is
//! data, blocks Ground Control knows how to draw (see
//! [`gc_domain::page`]): a connector never draws.
//! The connector implements [`Connector`]: [`Connector::invoke`] gets a
//! variant, already parsed, and [`Connector::watch`] reports what happens
//! without being asked. `spec` and `invoke` are exhaustive `match`es, so
//! an action can't be offered without being handled, or the other way
//! round. A connector that carries what is written in the bar also
//! implements [`Chat`]; one that speaks for agents, deciding their
//! permission requests, implements [`Agents`].
//!
//! Everything a connector makes happen goes to its [`Outbox`]. It may
//! take its time (call an API, wait for a run), but what takes long
//! should go on in the background, as [`Outbox::play`] does, so the next
//! command isn't kept waiting.
//!
//! A connector that hears you somewhere else than the keyboard (Matrix)
//! submits what you ask there with [`Outbox::submit`], as a
//! [`Submission`] tagged with its [`Channel`]. The app lets it through
//! only as far as that channel's [`Policy`] allows, then carries it out
//! as it would the same command from the keyboard: a line you write on
//! Matrix is a post like any other, heard by the agents it reaches.
//!
//! ```
//! use gc_backend::connector::{Actions, Connector, NoPages, NoSignals, Outbox, Spec};
//! use gc_domain::action::{Context, Scope};
//! use strum::{Display, EnumString, VariantArray};
//!
//! #[derive(Debug, Clone, Copy, Display, EnumString, VariantArray)]
//! enum Linear {
//!     #[strum(serialize = "issue.assign")]
//!     Assign,
//! }
//!
//! impl Actions for Linear {
//!     fn spec(self) -> Spec {
//!         match self {
//!             Linear::Assign => Spec::new("assign an issue", Scope::Project).command("linear assign"),
//!         }
//!     }
//! }
//!
//! struct MockLinear;
//!
//! impl Connector for MockLinear {
//!     type Action = Linear;
//!     type Signal = NoSignals;
//!     type Page = NoPages;
//!     fn name(&self) -> &str {
//!         "linear"
//!     }
//!     async fn invoke(&mut self, action: Linear, _context: Context, _out: &Outbox) {
//!         match action {
//!             Linear::Assign => {}
//!         }
//!     }
//! }
//! ```
//!
//! # Running them
//!
//! Each plugged connector runs as tasks of its own: one carries out the
//! commands that arrive in its inbox, one runs its watch. [`spawn`] (or
//! [`spawn_chat`]) starts them and returns a [`Plugged`]: what the app
//! needs to know about the connector, and where to send it commands.
//! Every command goes to every connector, and each one answers what is
//! its own and ignores the rest, as listeners on a bus do. A slow
//! connector slows only itself, never the screen.
//!
//! A connector keeps only the state it owns (CI runs, sessions, pull
//! requests), never a copy of the world, and it never picks message ids:
//! it emits posts, and the [`Stamper`] gives them ids and times as they
//! are delivered, so ids from different connectors never collide and
//! follow the order messages arrive in.

use std::fmt::Display;
use std::future::Future;
use std::str::FromStr;
use std::time::Duration;

use gc_domain::action::{ActionSpec, Capabilities, Context, Icon, Scope};
use gc_domain::card::{CardSpec, Source as CardSource, View};
use gc_domain::channel::{Channel, Policy};
use gc_domain::command::Command;
use gc_domain::event::DomainEvent;
use gc_domain::form::{Answers, Field, FormSpec};
use gc_domain::id::{ActionId, MemberId, MessageId, PageId, PermissionId, QuestionId, SignalId};
use gc_domain::member::Presence;
use gc_domain::message::{About, Content, Decision, Message};
use gc_domain::page::{Block, PageContent, PageSpec, Sidebar};
use gc_domain::plug::Plug;
use gc_domain::signal::{SignalSpec, Subject, SubjectKind, Value};
use jiff::{SignedDuration, Timestamp};
use strum::VariantArray;
use tokio::sync::mpsc;
use tokio::time::Instant;

/// A connector's actions, as an enum: one variant per action. Its
/// `Display` and `FromStr` (derive them with strum) name each action
/// within the connector, such as `ci.rerun`.
pub trait Actions: Copy + Display + FromStr + VariantArray + Send + 'static {
    /// How the action is reached and what it needs.
    fn spec(self) -> Spec;
}

/// A connector's signals, as an enum: one variant per value it keeps
/// about things, such as `ci` about each project. Like [`Actions`], its
/// `Display` names each within the connector.
pub trait Signals: Copy + Display + VariantArray + Send + 'static {
    /// How the screens label it, and what it is about.
    fn spec(self) -> Signal;
}

/// How a signal is described: [`SignalSpec`] without the id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signal {
    label: String,
    about: SubjectKind,
    on_card: bool,
}

impl Signal {
    /// A signal labelled `label`, about things of kind `about`.
    pub fn new(label: impl Into<String>, about: SubjectKind) -> Self {
        Self {
            label: label.into(),
            about,
            on_card: false,
        }
    }

    /// Shown as the marker of project cards.
    pub fn on_card(mut self) -> Self {
        self.on_card = true;
        self
    }
}

/// No signals, for a connector that keeps none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoSignals {}

impl Display for NoSignals {
    fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {}
    }
}

impl VariantArray for NoSignals {
    const VARIANTS: &'static [Self] = &[];
}

impl Signals for NoSignals {
    fn spec(self) -> Signal {
        match self {}
    }
}

/// A connector's pages, as an enum: one variant per page it adds to
/// rooms, such as `workflows`. Like [`Signals`], its `Display` names each
/// within the connector.
pub trait Pages: Copy + Display + VariantArray + Send + 'static {
    /// How the page is labelled, what it is about, its regions.
    fn spec(self) -> Page;
}

/// How a page is described: [`PageSpec`] without the id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    label: String,
    about: SubjectKind,
    keys: Option<String>,
    left: Option<Sidebar>,
    right: Option<Sidebar>,
    actions_beside: bool,
    cards: Vec<(String, View, usize)>,
}

impl Page {
    /// A page labelled `label`, about things of kind `about`, with a main
    /// region only.
    pub fn new(label: impl Into<String>, about: SubjectKind) -> Self {
        Self {
            label: label.into(),
            about,
            keys: None,
            left: None,
            right: None,
            actions_beside: false,
            cards: Vec::new(),
        }
    }

    /// With suggested keys for going to it, space-separated (`g a w`).
    pub fn keys(mut self, keys: impl Into<String>) -> Self {
        self.keys = Some(keys.into());
        self
    }

    /// With a sidebar on the left, always showing `blocks`, then what is
    /// reported for it.
    pub fn left(mut self, blocks: Vec<Block>) -> Self {
        self.left = Some(Sidebar { blocks });
        self
    }

    /// With a sidebar on the right, always showing `blocks`, then what is
    /// reported for it.
    pub fn right(mut self, blocks: Vec<Block>) -> Self {
        self.right = Some(Sidebar { blocks });
        self
    }

    /// With the connector's actions in the sidebar on the right, after
    /// what it always shows.
    pub fn actions_beside(mut self) -> Self {
        self.actions_beside = true;
        self
    }

    /// Suggesting a card titled `title` for projects' overviews, showing
    /// `limit` items of the page at most, drawn as `view` (its first
    /// table's rows, as a table or a list, or the block the view draws).
    /// Settings may leave it out.
    pub fn card(mut self, title: impl Into<String>, view: View, limit: usize) -> Self {
        self.cards.push((title.into(), view, limit));
        self
    }
}

/// No pages, for a connector that adds none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoPages {}

impl Display for NoPages {
    fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {}
    }
}

impl VariantArray for NoPages {
    const VARIANTS: &'static [Self] = &[];
}

impl Pages for NoPages {
    fn spec(self) -> Page {
        match self {}
    }
}

/// The full id of `connector`'s `page`, such as `github.workflows`, for
/// reporting what it shows in a [`Change::Page`].
pub fn page_id<C: Connector>(connector: &C, page: C::Page) -> PageId {
    PageId::new(format!("{}.{page}", connector.name()))
}

/// The full id of `connector`'s `signal`, such as `github.ci`, for
/// reporting its value in a [`Change::Signal`].
pub fn signal_id<C: Connector>(connector: &C, signal: C::Signal) -> SignalId {
    SignalId::new(format!("{}.{signal}", connector.name()))
}

/// How an action is described and reached: [`ActionSpec`] without the
/// id, which comes from the connector and the variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    summary: String,
    scope: Scope,
    command: Option<String>,
    keys: Option<String>,
    form: Option<FormSpec>,
    primary: bool,
    icon: Option<Icon>,
}

impl Spec {
    /// An action that does `summary`, needing `scope`.
    pub fn new(summary: impl Into<String>, scope: Scope) -> Self {
        Self {
            summary: summary.into(),
            scope,
            command: None,
            keys: None,
            form: None,
            primary: false,
            icon: None,
        }
    }

    /// The connector's main action, first in line among its buttons.
    /// Mark one at most.
    pub fn primary(mut self) -> Self {
        self.primary = true;
        self
    }

    /// Its button shows `icon` beside its label, drawn in the terminal's
    /// icon set.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Asks `fields` first, in the app's form; the answers come in the
    /// [`Context`].
    pub fn form(mut self, fields: Vec<Field>) -> Self {
        self.form = Some(FormSpec { fields });
        self
    }

    /// Reached by `/command`.
    pub fn command(mut self, command: impl Into<String>) -> Self {
        self.command = Some(command.into());
        self
    }

    /// With suggested keys, space-separated (`g a r`).
    pub fn keys(mut self, keys: impl Into<String>) -> Self {
        self.keys = Some(keys.into());
        self
    }
}

/// An integration: actions out, events in.
pub trait Connector: Send + 'static {
    /// Its actions.
    type Action: Actions;

    /// The values it keeps about things.
    type Signal: Signals;

    /// The pages it adds to rooms.
    type Page: Pages;

    /// Its name, such as `github`; the first part of its action ids.
    fn name(&self) -> &str;

    /// How screens title it, such as `GitHub`: by default, its name with
    /// a capital.
    fn title(&self) -> String {
        let mut chars = self.name().chars();
        chars
            .next()
            .map(|first| first.to_uppercase().chain(chars).collect())
            .unwrap_or_default()
    }

    /// Carries out `action` in `context`, reporting what happens to `out`.
    fn invoke(
        &mut self,
        action: Self::Action,
        context: Context,
        out: &Outbox,
    ) -> impl Future<Output = ()> + Send;

    /// Those of its actions that act on one of its agents (the one
    /// selected in the members bar), such as ending or interrupting a
    /// session; an agent's details list them. By default, none.
    fn agent_actions(&self) -> Vec<Self::Action> {
        Vec::new()
    }

    /// What the connector reports on its own, from the moment it is
    /// plugged: a first picture of what it sees, then changes as they
    /// happen. It runs beside [`Connector::invoke`], so it can't borrow
    /// the connector: it takes what it needs along. By default, nothing.
    fn watch(&mut self, out: Outbox) -> impl Future<Output = ()> + Send + 'static {
        drop(out);
        async {}
    }

    /// The answer to a question this connector asked (with
    /// [`DomainEvent::Asked`]); it should report the question
    /// [`DomainEvent::Answered`] and whatever follows. Connectors that
    /// never ask keep this default, which does nothing.
    fn answered(
        &mut self,
        question: QuestionId,
        answers: Answers,
        out: &Outbox,
    ) -> impl Future<Output = ()> + Send {
        let _ = (question, answers, out);
        async {}
    }
}

/// A connector that carries what is written in the bar: it posts it, and
/// whatever follows, such as replies. Plug it with [`spawn_chat`].
pub trait Chat: Connector {
    /// Posts `text` in `about`, reporting what happens to `out`.
    fn post(&mut self, about: About, text: String, out: &Outbox)
    -> impl Future<Output = ()> + Send;
}

/// A connector that speaks for agents: it hears their permission
/// requests decided, passes the decision on, and reports what follows.
/// Plug it with [`spawn_agents`].
pub trait Agents: Connector {
    /// Passes `decision` on `permission` to the agent that asked,
    /// reporting what happens to `out`.
    fn resolve(
        &mut self,
        permission: PermissionId,
        decision: Decision,
        out: &Outbox,
    ) -> impl Future<Output = ()> + Send;
}

/// No actions, for a connector that offers none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoActions {}

impl Display for NoActions {
    fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {}
    }
}

impl FromStr for NoActions {
    type Err = ();
    fn from_str(_: &str) -> Result<Self, ()> {
        Err(())
    }
}

impl VariantArray for NoActions {
    const VARIANTS: &'static [Self] = &[];
}

impl Actions for NoActions {
    fn spec(self) -> Spec {
        match self {}
    }
}

/// Where a connector sends what it makes happen. Cheap to clone, so a
/// connector can hand it to work that goes on in the background.
///
/// It also carries the pace scripted connectors keep: at speed 4, a
/// timeline plays four times faster, which `--speed` uses to watch the
/// mock go by quickly. Real connectors report as things happen and pay
/// it no mind.
#[derive(Debug, Clone)]
pub struct Outbox {
    tx: mpsc::Sender<Emit>,
    speed: f64,
    /// Where what you ask from other channels goes, if anywhere.
    submissions: Option<mpsc::UnboundedSender<Submission>>,
}

impl Outbox {
    /// An outbox, and where what is sent to it comes out, holding up to
    /// `backlog` before senders wait.
    pub fn channel(backlog: usize) -> (Self, mpsc::Receiver<Emit>) {
        let (tx, rx) = mpsc::channel(backlog);
        let out = Self {
            tx,
            speed: 1.0,
            submissions: None,
        };
        (out, rx)
    }

    /// The same outbox, with what connectors submit on your behalf going
    /// to `submissions`; without, it goes nowhere.
    pub fn with_submissions(mut self, submissions: mpsc::UnboundedSender<Submission>) -> Self {
        self.submissions = Some(submissions);
        self
    }

    /// Submits `command` on your behalf, as heard on `channel`. Whether it
    /// is carried out is the app's to decide, by the channel's [`Policy`].
    pub fn submit(&self, channel: Channel, command: Command) {
        let sent = self
            .submissions
            .as_ref()
            .is_some_and(|tx| tx.send(Submission { channel, command }).is_ok());
        if !sent {
            tracing::debug!(%channel, "nowhere to submit to");
        }
    }

    /// The same outbox, with scripted time running `speed` times as fast.
    /// Speeds that aren't positive and finite are taken as 1.
    pub fn with_speed(mut self, speed: f64) -> Self {
        self.speed = if speed.is_finite() && speed > 0.0 {
            speed
        } else {
            1.0
        };
        self
    }

    /// How long `delay` of scripted time takes at this outbox's speed.
    ///
    /// ```
    /// use std::time::Duration;
    /// use gc_backend::connector::Outbox;
    ///
    /// let (out, _) = Outbox::channel(1);
    /// assert_eq!(out.with_speed(4.0).scaled(Duration::from_secs(8)), Duration::from_secs(2));
    /// ```
    pub fn scaled(&self, delay: Duration) -> Duration {
        delay.div_f64(self.speed)
    }

    /// Sends `emit`. If the app is gone, it goes nowhere.
    pub async fn emit(&self, emit: Emit) {
        let _ = self.tx.send(emit).await;
    }

    /// Sends each of `timeline` at its time, counted from now and scaled
    /// to the outbox's speed, in order, in the background.
    pub fn play(&self, timeline: Vec<Timed>) {
        let out = self.clone();
        let start = Instant::now();
        tokio::spawn(async move {
            for timed in timeline {
                let at = start + out.scaled(timed.after.unsigned_abs());
                tokio::time::sleep_until(at).await;
                out.emit(timed.emit).await;
            }
        });
    }
}

/// What the app needs to know about a plugged connector, and where its
/// commands go.
#[derive(Debug)]
pub struct Plugged {
    /// How it looks to the app.
    pub plug: Plug,
    inbox: mpsc::UnboundedSender<Command>,
}

impl Plugged {
    /// Hands `command` to the connector. If it has stopped, it goes
    /// nowhere.
    pub fn send(&self, command: Command) {
        let _ = self.inbox.send(command);
    }
}

/// How `connector` looks to the app: its name, its actions, signals and
/// pages with their full ids (`github.ci.rerun`, `github.ci`,
/// `github.workflows`), and the cards its pages suggest.
pub fn describe<C: Connector>(connector: &C) -> Plug {
    let name = connector.name().to_string();
    let actions: Vec<ActionSpec> = C::Action::VARIANTS
        .iter()
        .map(|&action| {
            let Spec {
                summary,
                scope,
                command,
                keys,
                form,
                primary,
                icon,
            } = action.spec();
            ActionSpec {
                id: ActionId::new(format!("{name}.{action}")),
                summary,
                scope,
                command,
                keys,
                form,
                primary,
                icon,
            }
        })
        .collect();
    let signals = C::Signal::VARIANTS
        .iter()
        .map(|&signal| {
            let Signal {
                label,
                about,
                on_card,
            } = signal.spec();
            SignalSpec {
                id: signal_id(connector, signal),
                label,
                about,
                on_card,
            }
        })
        .collect();
    let mut cards = Vec::new();
    let pages = C::Page::VARIANTS
        .iter()
        .map(|&page| {
            let Page {
                label,
                about,
                keys,
                left,
                mut right,
                actions_beside,
                cards: suggested,
            } = page.spec();
            cards.extend(suggested.into_iter().map(|(title, view, limit)| {
                CardSpec::new(title, CardSource::Page(page_id(connector, page)), view).limit(limit)
            }));
            if actions_beside {
                right.get_or_insert_default().blocks.push(Block::Actions {
                    title: Some("Actions".into()),
                    actions: actions.iter().map(|a| a.id.clone()).collect(),
                });
            }
            PageSpec {
                id: page_id(connector, page),
                label,
                about,
                keys,
                left,
                right,
            }
        })
        .collect();
    let agent_actions = connector
        .agent_actions()
        .into_iter()
        .map(|action| ActionId::new(format!("{name}.{action}")))
        .collect();
    Plug {
        title: connector.title(),
        name,
        actions,
        agent_actions,
        signals,
        pages,
        cards,
        capabilities: Capabilities::default(),
    }
}

/// How a chat connector looks to the app.
pub fn describe_chat<C: Chat>(connector: &C) -> Plug {
    Plug {
        capabilities: Capabilities {
            chat: true,
            ..Capabilities::default()
        },
        ..describe(connector)
    }
}

/// How a connector that speaks for agents looks to the app.
pub fn describe_agents<C: Agents>(connector: &C) -> Plug {
    Plug {
        capabilities: Capabilities {
            agents: true,
            ..Capabilities::default()
        },
        ..describe(connector)
    }
}

/// Plugs `connector` in: starts its watch and its inbox, sending what it
/// makes happen to `out`.
pub fn spawn<C: Connector>(connector: C, out: Outbox) -> Plugged {
    let plug = describe(&connector);
    run(Plain(connector), plug, out)
}

/// Plugs a chat connector in: as [`spawn`], and what is written in the
/// bar goes to it too.
pub fn spawn_chat<C: Chat>(connector: C, out: Outbox) -> Plugged {
    let plug = describe_chat(&connector);
    run(Chatty(connector), plug, out)
}

/// Plugs a connector that speaks for agents in: as [`spawn`], and
/// decisions on permission requests go to it too.
pub fn spawn_agents<C: Agents>(connector: C, out: Outbox) -> Plugged {
    let plug = describe_agents(&connector);
    run(Agency(connector), plug, out)
}

/// Plugs a connector that carries chat and speaks for agents, such as one
/// that holds agent sessions.
pub fn spawn_chat_agents<C: Chat + Agents>(connector: C, out: Outbox) -> Plugged {
    let plug = Plug {
        capabilities: Capabilities {
            chat: true,
            agents: true,
        },
        ..describe(&connector)
    };
    run(Both(connector), plug, out)
}

/// A connector as its inbox runs it: what to do with each command. What
/// isn't the connector's business (a post to a connector that isn't a
/// chat) does nothing.
trait Actor: Send + 'static {
    type Connector: Connector;
    fn connector(&mut self) -> &mut Self::Connector;
    fn post(&mut self, _: About, _: String, _: &Outbox) -> impl Future<Output = ()> + Send {
        async {}
    }
    fn resolve(
        &mut self,
        _: PermissionId,
        _: Decision,
        _: &Outbox,
    ) -> impl Future<Output = ()> + Send {
        async {}
    }
}

/// A connector that isn't a chat: posts aren't its business.
struct Plain<C>(C);

impl<C: Connector> Actor for Plain<C> {
    type Connector = C;
    fn connector(&mut self) -> &mut C {
        &mut self.0
    }
}

/// A connector that speaks for agents: decisions go to it.
struct Agency<C>(C);

impl<C: Agents> Actor for Agency<C> {
    type Connector = C;
    fn connector(&mut self) -> &mut C {
        &mut self.0
    }
    async fn resolve(&mut self, permission: PermissionId, decision: Decision, out: &Outbox) {
        self.0.resolve(permission, decision, out).await;
    }
}

/// A chat connector: posts go to it.
struct Both<C>(C);

impl<C: Chat + Agents> Actor for Both<C> {
    type Connector = C;
    fn connector(&mut self) -> &mut C {
        &mut self.0
    }
    async fn post(&mut self, about: About, text: String, out: &Outbox) {
        Chat::post(&mut self.0, about, text, out).await;
    }
    async fn resolve(&mut self, permission: PermissionId, decision: Decision, out: &Outbox) {
        Agents::resolve(&mut self.0, permission, decision, out).await;
    }
}

struct Chatty<C>(C);

impl<C: Chat> Actor for Chatty<C> {
    type Connector = C;
    fn connector(&mut self) -> &mut C {
        &mut self.0
    }
    async fn post(&mut self, about: About, text: String, out: &Outbox) {
        self.0.post(about, text, out).await;
    }
}

/// Starts `actor`'s watch and inbox tasks.
fn run<A: Actor>(mut actor: A, plug: Plug, out: Outbox) -> Plugged {
    let (inbox, mut commands) = mpsc::unbounded_channel();
    tokio::spawn(actor.connector().watch(out.clone()));
    let prefix = format!("{}.", plug.name);
    tokio::spawn(async move {
        while let Some(command) = commands.recv().await {
            tracing::debug!(connector = %prefix.trim_end_matches('.'), ?command, "command");
            match command {
                Command::Post { about, text } => actor.post(about, text, &out).await,
                Command::Resolve {
                    permission,
                    decision,
                } => actor.resolve(permission, decision, &out).await,
                Command::Answer {
                    question,
                    connector,
                    answers,
                } if format!("{connector}.") == prefix => {
                    actor.connector().answered(question, answers, &out).await;
                }
                Command::Answer { .. } => {}
                Command::Invoke { action, context } => {
                    let parsed = action
                        .to_string()
                        .strip_prefix(&prefix)
                        .and_then(|name| name.parse().ok());
                    if let Some(action) = parsed {
                        actor.connector().invoke(action, context, &out).await;
                    }
                }
            }
        }
    });
    Plugged { plug, inbox }
}

/// A command a connector heard you ask somewhere else than the
/// keyboard, on its way to the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Submission {
    /// Where you asked it.
    pub channel: Channel,
    /// What you asked.
    pub command: Command,
}

impl Submission {
    /// The command, if `policy` lets its channel submit it; a refusal
    /// goes to the log.
    ///
    /// ```
    /// use gc_backend::connector::Submission;
    /// use gc_domain::channel::{Channel, Policy};
    /// use gc_domain::command::Command;
    /// use gc_domain::id::{PermissionId, ProjectId};
    /// use gc_domain::message::{About, Decision};
    ///
    /// let post = Command::Post { about: About::Project(ProjectId::new("airshell")), text: "hi".into() };
    /// let resolve = Command::Resolve { permission: PermissionId::new(1u64), decision: Decision::Approve };
    /// let from_matrix = |command| Submission { channel: Channel::Matrix, command };
    /// assert_eq!(from_matrix(post.clone()).admitted(&Policy::default()), Some(post));
    /// assert_eq!(from_matrix(resolve).admitted(&Policy::default()), None);
    /// ```
    pub fn admitted(self, policy: &Policy) -> Option<Command> {
        if policy.admits(self.channel, &self.command) {
            Some(self.command)
        } else {
            tracing::info!(
                channel = %self.channel,
                class = %self.command.class(),
                "refused: the channel may not do that"
            );
            None
        }
    }
}

/// Something a connector makes happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Emit {
    /// A fact, as is, with the time it was true.
    Event(DomainEvent),
    /// A message, which the [`Stamper`] gives an id and a time.
    Post {
        /// What it is about.
        about: About,
        /// What it says.
        content: Content,
    },
    /// A message that already happened, such as a line of a transcript:
    /// the [`Stamper`] gives it an id and keeps its time.
    PostAt {
        /// What it is about.
        about: About,
        /// What it says.
        content: Content,
        /// When it was said.
        at: Timestamp,
    },
    /// A change of state happening now, which the [`Stamper`] gives the
    /// time it is delivered. For connectors that don't know better, such
    /// as scripted ones.
    Change(Change),
}

/// A change of state without its time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// An agent's presence.
    Presence {
        /// The agent.
        member: MemberId,
        /// What it is doing now.
        presence: Presence,
    },
    /// What a page shows about a subject, whole, such as a project's
    /// workflows.
    Page {
        /// What it is about.
        subject: Subject,
        /// Which page; see [`page_id`].
        page: PageId,
        /// Its blocks, per region.
        content: PageContent,
    },
    /// A signal's value, such as a project's CI.
    Signal {
        /// What it is about.
        subject: Subject,
        /// Which signal; see [`signal_id`].
        signal: SignalId,
        /// Its value.
        value: Value,
    },
}

/// Something a connector makes happen, and how long from now: a step of
/// a scripted timeline, for [`Outbox::play`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timed {
    /// How long from the start of the timeline.
    pub after: SignedDuration,
    /// What happens then.
    pub emit: Emit,
}

impl Timed {
    /// `emit`, `after` the start.
    pub fn new(after: SignedDuration, emit: Emit) -> Self {
        Self { after, emit }
    }
}

/// Gives messages their ids and times, and changes their times, as they
/// are delivered, one sequence for every connector. Messages that arrive with ids (a snapshot, a
/// posted message) move the sequence past theirs.
///
/// Provisional: one machine, one sequence. A hybrid logical clock takes
/// its place when the world orders messages by stamp (HGR-223).
///
/// ```
/// use gc_backend::connector::{Emit, Stamper};
/// use gc_domain::event::DomainEvent;
/// use gc_domain::id::{MemberId, MessageId, ProjectId};
/// use gc_domain::message::{About, Chat, Content};
///
/// let mut stamper = Stamper::default();
/// let post = Emit::Post {
///     about: About::Project(ProjectId::new("airshell")),
///     content: Content::Chat(Chat { from: MemberId::new("thufir"), text: "hi".into(), mentions: vec![] }),
/// };
/// let at = "2026-10-16T12:00:00Z".parse().unwrap();
/// let DomainEvent::Posted(message) = stamper.stamp(post, at) else { panic!() };
/// assert_eq!((message.id, message.at), (MessageId::new(1u64), at));
/// ```
#[derive(Debug, Clone)]
pub struct Stamper {
    next: MessageId,
}

impl Default for Stamper {
    /// Starting at 1.
    fn default() -> Self {
        Self {
            next: MessageId::new(1u64),
        }
    }
}

impl Stamper {
    /// The event `emit` amounts to, delivered `at`.
    pub fn stamp(&mut self, emit: Emit, at: Timestamp) -> DomainEvent {
        match emit {
            Emit::Event(event) => {
                self.observe(&event);
                event
            }
            Emit::Change(Change::Presence { member, presence }) => DomainEvent::PresenceChanged {
                member,
                presence,
                at,
            },
            Emit::Change(Change::Page {
                subject,
                page,
                content,
            }) => DomainEvent::Page {
                subject,
                page,
                content,
                at,
            },
            Emit::Change(Change::Signal {
                subject,
                signal,
                value,
            }) => DomainEvent::Signal {
                subject,
                signal,
                value,
                at,
            },
            Emit::PostAt {
                about,
                content,
                at: said,
            } => {
                let id = self.next.clone();
                self.next = id.next();
                DomainEvent::Posted(Message {
                    id,
                    at: said,
                    about,
                    content,
                })
            }
            Emit::Post { about, content } => {
                let id = self.next.clone();
                self.next = id.next();
                DomainEvent::Posted(Message {
                    id,
                    at,
                    about,
                    content,
                })
            }
        }
    }

    /// Moves the sequence past the ids `event` brings.
    fn observe(&mut self, event: &DomainEvent) {
        let last = match event {
            DomainEvent::Snapshot(world) => world.all_messages().map(|m| m.id.clone()).max(),
            DomainEvent::Posted(message) => Some(message.id.clone()),
            _ => None,
        };
        if let Some(last) = last.filter(|last| *last >= self.next) {
            self.next = last.next();
        }
    }
}
