//! The mock's claude-mesh: the agents across the Macs, and their comings
//! and goings.

use std::collections::BTreeMap;
use std::time::Duration;

use gc_domain::action::Context;
use gc_domain::event::DomainEvent;
use gc_domain::id::{MemberId, PermissionId};
use gc_domain::member::Presence;
use gc_domain::message::{About, Chat, Content, Decision};
use gc_domain::world::World;
use jiff::SignedDuration;

use crate::connector::{
    Agents, Change, Connector, Emit, NoActions, NoPages, NoSignals, Outbox, Timed,
};

/// How long an agent takes to answer a decision.
const REPLY: SignedDuration = SignedDuration::from_millis(600);

/// How long between two steps of the presence script.
pub const PACE: Duration = Duration::from_secs(8);

/// The presence script, played in a loop: Liet and Duncan, on the two
/// Macs that are online, start and stop work in turn.
const SCRIPT: [(&str, Presence); 4] = [
    ("liet", Presence::Idle),
    ("duncan", Presence::Idle),
    ("liet", Presence::Working),
    ("duncan", Presence::Working),
];

/// A pretend claude-mesh, which speaks for the agents. When plugged, it
/// reports the whole fixture
/// world as its first picture (for now it stands in for every source,
/// not just the agents), then agents start and stop work every [`PACE`]
/// (scaled to the outbox's speed),
/// on their own, without any command. Permission requests decided in
/// the app go to it, and the agent that asked answers.
///
/// ```
/// use gc_backend::connector::{Emit, Outbox, spawn_agents};
/// use gc_backend::mock::{MockMesh, fixtures};
/// use gc_domain::event::DomainEvent;
///
/// let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
/// runtime.block_on(async {
///     let now = "2026-10-16T12:00:00Z".parse().unwrap();
///     let (out, mut seen) = Outbox::channel(16);
///     let _mesh = spawn_agents(MockMesh::new(fixtures::world(now)), out);
///     let first = seen.recv().await.unwrap();
///     assert!(matches!(first, Emit::Event(DomainEvent::Snapshot(_))));
/// });
/// ```
#[derive(Debug, Clone)]
pub struct MockMesh {
    /// What it reports first, taken by the watch.
    world: Option<World>,
    /// The permission requests waiting, by id: who asked, where, and
    /// for what.
    pending: BTreeMap<PermissionId, Request>,
}

/// A permission request as the mesh remembers it.
#[derive(Debug, Clone)]
struct Request {
    from: MemberId,
    about: About,
    /// The tool and what for, such as `Bash cargo test`.
    what: String,
}

impl MockMesh {
    /// A mesh that starts by reporting `world`, and speaks for the agents
    /// whose requests wait in it.
    pub fn new(world: World) -> Self {
        let pending = world
            .pending(None)
            .map(|(message, request)| {
                let remembered = Request {
                    from: request.from.clone(),
                    about: message.about.clone(),
                    what: format!("{} {}", request.tool, request.summary),
                };
                (request.id.clone(), remembered)
            })
            .collect();
        Self {
            world: Some(world),
            pending,
        }
    }
}

impl Agents for MockMesh {
    /// The decision is reported, the agent gets back to work (or stands
    /// down), and says so in the room it asked in. A request it doesn't
    /// know, or one already decided, changes nothing.
    async fn resolve(&mut self, permission: PermissionId, decision: Decision, out: &Outbox) {
        let Some(request) = self.pending.remove(&permission) else {
            return;
        };
        let (presence, text) = match decision {
            Decision::Approve | Decision::Always => (
                Presence::Working,
                format!("Thanks, going ahead: {}.", request.what),
            ),
            Decision::Deny => (
                Presence::Idle,
                format!("Understood, leaving it: {}.", request.what),
            ),
        };
        out.play(vec![
            Timed::new(
                SignedDuration::ZERO,
                Emit::Event(DomainEvent::PermissionResolved {
                    permission,
                    decision,
                }),
            ),
            Timed::new(
                REPLY,
                Emit::Change(Change::Presence {
                    member: request.from.clone(),
                    presence,
                }),
            ),
            Timed::new(
                REPLY,
                Emit::Post {
                    about: request.about,
                    content: Content::Chat(Chat {
                        from: request.from,
                        mentions: Vec::new(),
                        text,
                    }),
                },
            ),
        ]);
    }
}

impl Connector for MockMesh {
    type Action = NoActions;
    type Signal = NoSignals;
    type Page = NoPages;

    fn name(&self) -> &str {
        "mesh"
    }

    async fn invoke(&mut self, action: NoActions, _context: Context, _out: &Outbox) {
        match action {}
    }

    fn watch(&mut self, out: Outbox) -> impl Future<Output = ()> + Send + 'static {
        let world = self.world.take();
        async move {
            if let Some(world) = world {
                out.emit(Emit::Event(DomainEvent::Snapshot(Box::new(world))))
                    .await;
            }
            for (member, presence) in SCRIPT.into_iter().cycle() {
                tokio::time::sleep(out.scaled(PACE)).await;
                out.emit(Emit::Change(Change::Presence {
                    member: MemberId::new(member),
                    presence,
                }))
                .await;
            }
        }
    }
}
