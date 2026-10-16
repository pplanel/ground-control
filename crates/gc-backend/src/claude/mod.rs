//! Claude Code, in one connector.
//!
//! Claude sessions reach Ground Control three ways, all through here:
//!
//! - [`held`]: sessions Ground Control holds, headless in stream-json.
//!   The room is their interface: chat both ways, permission requests as
//!   cards over the protocol, presence from the stream. Started with
//!   `/claude new` in a room.
//! - The permission hook ([`crate::permissions`]): sessions running in
//!   Claude Code's own terminal ask through the hook, decided in the room.
//! - [`mod@transcripts`]: what those terminal sessions say, read from their
//!   transcripts and posted in the room, read-only.
//!
//! Sessions Ground Control holds don't go through the hook (the holder
//! marks them, and `ground-control hook` steps aside), so nothing is asked
//! twice.

pub mod held;
pub mod transcripts;

use std::future::Future;
use std::path::PathBuf;

use gc_domain::action::{Context, Scope};
use gc_domain::id::PermissionId;
use gc_domain::message::{About, Content, Decision, Event, Level, Source};
use strum::{Display, EnumString, VariantArray};

pub use held::Held;
pub use transcripts::{ClaudeSessions, Said, said, transcripts};

use crate::connector::{Actions, Agents, Chat, Connector, Emit, NoSignals, NoTabs, Outbox, Spec};
use crate::permissions::AgentPermissions;

/// What Claude lets you do from Ground Control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, EnumString, VariantArray)]
pub enum ClaudeAction {
    /// Start a session held by Ground Control in the room's project.
    #[strum(serialize = "new")]
    New,
}

impl Actions for ClaudeAction {
    fn spec(self) -> Spec {
        match self {
            Self::New => Spec::new("start a Claude session here", Scope::Project)
                .command("claude new")
                .keys("g a c"),
        }
    }
}

/// Claude Code: held sessions, terminal sessions' permission requests, and
/// their transcripts.
#[derive(Debug)]
pub struct Claude {
    binary: PathBuf,
    held: Held,
    hook: Option<AgentPermissions>,
    transcripts: Option<ClaudeSessions>,
}

impl Claude {
    /// Claude through `held` sessions, started with `binary` (Ground
    /// Control's own); terminal sessions' requests through `hook` and
    /// their talk through `transcripts`, when given.
    pub fn new(
        binary: impl Into<PathBuf>,
        held: Held,
        hook: Option<AgentPermissions>,
        transcripts: Option<ClaudeSessions>,
    ) -> Self {
        Self {
            binary: binary.into(),
            held,
            hook,
            transcripts,
        }
    }
}

/// Posts an event about `about`.
async fn note(out: &Outbox, about: About, text: String, level: Level) {
    out.emit(Emit::Post {
        about,
        content: Content::Event(Event {
            source: Source::Process,
            text,
            level,
        }),
    })
    .await;
}

impl Connector for Claude {
    type Action = ClaudeAction;
    type Signal = NoSignals;
    type Tab = NoTabs;

    fn name(&self) -> &str {
        "claude"
    }

    async fn invoke(&mut self, action: ClaudeAction, context: Context, out: &Outbox) {
        match action {
            ClaudeAction::New => {
                let Some(project) = context.project else {
                    return;
                };
                let about = About::Project(project.clone());
                let (held, binary) = (self.held.clone(), self.binary.clone());
                let started =
                    tokio::task::spawn_blocking(move || held.start(&binary, &project)).await;
                match started {
                    Ok(Ok(name)) => note(out, about, format!("started {name}"), Level::Info).await,
                    Ok(Err(e)) => {
                        note(
                            out,
                            about,
                            format!("couldn't start Claude: {e}"),
                            Level::Alert,
                        )
                        .await;
                    }
                    Err(_) => {}
                }
            }
        }
    }

    fn watch(&mut self, out: Outbox) -> impl Future<Output = ()> + Send + 'static {
        tokio::spawn(self.held.watch(out.clone()));
        if let Some(hook) = &mut self.hook {
            tokio::spawn(hook.watch(out.clone()));
        }
        if let Some(transcripts) = &mut self.transcripts {
            tokio::spawn(transcripts.watch(out));
        }
        async {}
    }
}

impl Chat for Claude {
    async fn post(&mut self, about: About, text: String, _out: &Outbox) {
        self.held.post(&about, &text);
    }
}

impl Agents for Claude {
    async fn resolve(&mut self, permission: PermissionId, decision: Decision, out: &Outbox) {
        if self.held.resolve(&permission, decision, out).await {
            return;
        }
        if let Some(hook) = &mut self.hook {
            hook.resolve(permission, decision, out).await;
        }
    }
}
