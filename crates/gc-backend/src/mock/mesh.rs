//! The mock's claude-mesh: the agents across the Macs, and their comings
//! and goings.

use std::time::Duration;

use gc_domain::action::Context;
use gc_domain::event::DomainEvent;
use gc_domain::id::MemberId;
use gc_domain::member::Presence;
use gc_domain::world::World;

use crate::connector::{Change, Connector, Emit, NoActions, NoSignals, Outbox};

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

/// A pretend claude-mesh. When plugged, it reports the whole fixture
/// world as its first picture (for now it stands in for every source,
/// not just the agents), then agents start and stop work every [`PACE`]
/// (scaled to the outbox's speed),
/// on their own, without any command.
///
/// ```
/// use gc_backend::connector::{Emit, Outbox, spawn};
/// use gc_backend::mock::{MockMesh, fixtures};
/// use gc_domain::event::DomainEvent;
///
/// let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
/// runtime.block_on(async {
///     let now = "2026-10-16T12:00:00Z".parse().unwrap();
///     let (out, mut seen) = Outbox::channel(16);
///     let _mesh = spawn(MockMesh::new(fixtures::world(now)), out);
///     let first = seen.recv().await.unwrap();
///     assert!(matches!(first, Emit::Event(DomainEvent::Snapshot(_))));
/// });
/// ```
#[derive(Debug, Clone)]
pub struct MockMesh {
    /// What it reports first, taken by the watch.
    world: Option<World>,
}

impl MockMesh {
    /// A mesh that starts by reporting `world`.
    pub fn new(world: World) -> Self {
        Self { world: Some(world) }
    }
}

impl Connector for MockMesh {
    type Action = NoActions;
    type Signal = NoSignals;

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
