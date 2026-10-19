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
//! - [`peers`]: terminal sessions (the machines' own agents) hear what is
//!   written to them in a room through their Claude Code inbox.
//! - [`mod@transcripts`]: what those terminal sessions say, read from their
//!   transcripts and posted in the room, read-only.
//!
//! Sessions Ground Control holds don't go through the hook (the holder
//! marks them, and `ground-control hook` steps aside), so nothing is asked
//! twice.

pub mod held;
pub mod peers;
pub mod runtime;
pub mod transcripts;

use std::future::Future;
use std::path::PathBuf;

use gc_domain::action::{Context, Scope};
use gc_domain::form::Field;
use gc_domain::id::{MemberId, PermissionId};
use gc_domain::message::{self, About, Content, Decision, Event, Level, Source, mentions};
use strum::{Display, EnumString, VariantArray};

pub use held::Held;
pub use peers::Peers;
pub use transcripts::{ClaudeSessions, Said, said, transcripts};

use crate::connector::{Actions, Agents, Chat, Connector, Emit, NoPages, NoSignals, Outbox, Spec};
use crate::permissions::AgentPermissions;

/// What Claude lets you do from Ground Control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Display, EnumString, VariantArray)]
pub enum ClaudeAction {
    /// Start a session held by Ground Control in the room's project.
    #[strum(serialize = "new")]
    New,
    /// End a held session in the room: the one named, else the one spoken
    /// to last.
    #[strum(serialize = "end")]
    End,
    /// Interrupt the turn of a held session in the room, as Esc does: the
    /// one named, else the one selected in the members bar, else the one
    /// spoken to last. The session goes on.
    #[strum(serialize = "stop")]
    Stop,
    /// Switch a held session in the room to another permission mode
    /// (`claude mode plan [session]`): the one named, else the one
    /// selected in the members bar, else the one spoken to last. Only [`held::MODES`] pass, never `bypassPermissions`:
    /// anything that can write in a room could then turn approvals off.
    #[strum(serialize = "mode")]
    Mode,
    /// Switch a held session in the room to another model (`claude model
    /// sonnet [session]`): the one named, else the one selected in the
    /// members bar, else the one spoken to last. Only [`held::MODELS`]
    /// pass.
    #[strum(serialize = "model")]
    Model,
}

impl Actions for ClaudeAction {
    fn spec(self) -> Spec {
        match self {
            Self::New => Spec::new("start a Claude session here", Scope::Project)
                .command("claude new")
                .keys("g a c")
                .form(vec![
                    Field::choice(
                        "mode",
                        "Mode (dontAsk, auto: it won't ask you)",
                        held::MODES,
                    ),
                    Field::choice("model", "Model", held::MODELS),
                    Field::choice("effort", "Effort", held::EFFORTS),
                    Field::text(
                        "name",
                        "Name (an agent's, such as liet; empty: claude-<project>-<n>)",
                        "",
                        false,
                    ),
                    Field::text(
                        "resume",
                        "Resume (empty: new; last, or an id: an earlier session of that name)",
                        "",
                        false,
                    ),
                ]),
            // Asked first, `no` by default: a key off from `g a c`, and the
            // session's context goes with it.
            // The agent selected in the members bar, and only it.
            Self::End => Spec::new("end this Claude session", Scope::Member)
                .command("claude end")
                .keys("g a shift-c")
                .form(vec![Field::choice(
                    "end",
                    "End the session?",
                    &["no", "yes"],
                )]),
            // `g a s` is GitHub's Secrets tab.
            Self::Stop => Spec::new("interrupt a Claude session here", Scope::Project)
                .command("claude stop")
                .keys("g a x"),
            // What's typed after the command wins over the form's answer.
            Self::Mode => Spec::new("change a Claude session's mode here", Scope::Project)
                .command("claude mode")
                .keys("g a p")
                .form(vec![Field::choice("mode", "Mode", held::MODES)]),
            Self::Model => Spec::new("change a Claude session's model here", Scope::Project)
                .command("claude model")
                .keys("g a m")
                .form(vec![Field::choice("model", "Model", held::MODELS)]),
        }
    }
}

/// Claude Code: held sessions, terminal sessions' permission requests, and
/// their transcripts.
#[derive(Debug)]
pub struct Claude {
    binary: PathBuf,
    held: Held,
    peers: Option<Peers>,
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
        // Its own sessions are told by the held side alone.
        let transcripts = transcripts.map(|t| t.without(held.clone()));
        Self {
            binary: binary.into(),
            held,
            peers: None,
            hook,
            transcripts,
        }
    }

    /// The same, also reaching the sessions in `peers` (Claude Code
    /// sessions it doesn't hold) through their inboxes.
    pub fn with_peers(mut self, peers: Peers) -> Self {
        self.peers = Some(peers.without(self.held.clone()));
        self
    }
}

/// The session an action names: the one typed after its command, else
/// the agent selected in the members bar (`claude:<name>`), else none, for
/// the one spoken to last.
fn named(typed: &str, selected: Option<&MemberId>) -> String {
    match (typed.trim(), selected) {
        ("", Some(member)) => member.to_string(),
        (typed, _) => typed.to_string(),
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
    type Page = NoPages;

    fn name(&self) -> &str {
        "claude"
    }

    fn agent_actions(&self) -> Vec<ClaudeAction> {
        vec![
            ClaudeAction::Stop,
            ClaudeAction::Mode,
            ClaudeAction::Model,
            ClaudeAction::End,
        ]
    }

    async fn invoke(&mut self, action: ClaudeAction, context: Context, out: &Outbox) {
        match action {
            ClaudeAction::New => {
                let Some(project) = context.project else {
                    return;
                };
                let about = About::Project(project.clone());
                let (held, binary) = (self.held.clone(), self.binary.clone());
                let answers = context.answers.clone();
                let started =
                    tokio::task::spawn_blocking(move || held.start(&binary, &project, &answers))
                        .await;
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
            ClaudeAction::End => {
                let (Some(project), Some(member)) = (context.project, context.member) else {
                    return;
                };
                let about = About::Project(project);
                if context.answers.get("end").map(String::as_str) != Some("yes") {
                    return;
                }
                match self.held.end(&member).await {
                    Some(name) => note(out, about, format!("ending {name}"), Level::Info).await,
                    None => {
                        note(
                            out,
                            about,
                            format!("{member} isn't a session held here: end it where it runs"),
                            Level::Info,
                        )
                        .await;
                    }
                }
            }
            ClaudeAction::Stop => {
                let Some(project) = context.project else {
                    return;
                };
                let about = About::Project(project.clone());
                let name = named(&context.args, context.member.as_ref());
                let text = match self.held.stop(&project, &name) {
                    Some(name) => format!("interrupting {name}"),
                    None => "no Claude session here to stop".into(),
                };
                note(out, about, text, Level::Info).await;
            }
            ClaudeAction::Mode | ClaudeAction::Model => {
                let Some(project) = context.project else {
                    return;
                };
                let about = About::Project(project.clone());
                let (field, allowed) = match action {
                    ClaudeAction::Mode => ("mode", held::MODES),
                    _ => ("model", held::MODELS),
                };
                let answer = context.answers.get(field).map(String::as_str);
                let Some((value, name)) = held::choose(&context.args, answer, allowed) else {
                    let text = format!("no such {field}; one of {}", allowed.join(", "));
                    note(out, about, text, Level::Alert).await;
                    return;
                };
                let name = named(&name, context.member.as_ref());
                let (set, now) = match action {
                    ClaudeAction::Mode => (self.held.set_mode(&project, &name, &value), "in"),
                    _ => (self.held.set_model(&project, &name, &value), "on"),
                };
                match set {
                    Some(name) => {
                        note(out, about, format!("{name} now {now} {value}"), Level::Info).await;
                    }
                    None => {
                        let text = format!("no Claude session here to change the {field} of");
                        note(out, about, text, Level::Alert).await;
                    }
                }
            }
        }
    }

    fn watch(&mut self, out: Outbox) -> impl Future<Output = ()> + Send + 'static {
        tokio::spawn(self.held.watch(out.clone()));
        if let Some(peers) = &self.peers {
            tokio::spawn(peers.watch(out.clone()));
        }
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
    async fn post(&mut self, about: About, text: String, out: &Outbox) {
        // A held session takes what is written to it; sessions in their
        // own terminals hear what mentions them, even when a held session
        // is mentioned too.
        self.held.post(&about, &text);
        if let Some(peers) = &self.peers {
            peers.post(&about, &text, self.held.me());
        }
        // The mock stays quiet where a session is held, so what you wrote
        // is posted here, at once: a busy session would echo it only when
        // it reads it.
        if let About::Project(project) = &about
            && self.held.has_session(project)
        {
            out.emit(Emit::Post {
                about: about.clone(),
                content: Content::Chat(message::Chat {
                    from: self.held.me().clone(),
                    mentions: mentions(&text),
                    text,
                }),
            })
            .await;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_action_names_the_session_typed_else_the_agent_selected() {
        let liet = MemberId::new("claude:liet");
        assert_eq!(named("rooms", Some(&liet)), "rooms", "what is typed wins");
        assert_eq!(named("  ", Some(&liet)), "claude:liet");
        assert_eq!(named("", None), "", "the one spoken to last");
    }
}
