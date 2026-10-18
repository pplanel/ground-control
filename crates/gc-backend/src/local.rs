//! What Ground Control knows by itself, outside the demo: this machine,
//! you, and the projects you listed; and what you write, posted as you
//! wrote it, with nobody pretending to answer.
//!
//! ```
//! use gc_backend::connector::{Chat, Emit, Outbox};
//! use gc_backend::local::Local;
//! use gc_domain::event::DomainEvent;
//! use gc_domain::id::{HostId, MemberId, ProjectId};
//! use gc_domain::message::About;
//!
//! let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
//! runtime.block_on(async {
//!     let now = "2026-10-16T12:00:00Z".parse().unwrap();
//!     let project = ProjectId::new("ground-control");
//!     let mut local = Local::new(
//!         (MemberId::new("pedro"), "Pedro".into(), "pplanel".into()),
//!         HostId::new("arrakis"),
//!         vec![(project.clone(), Some("main".into()))],
//!         now,
//!     );
//!     let world = local.world().unwrap();
//!     assert_eq!(world.projects().count(), 1);
//!
//!     let (out, mut seen) = Outbox::channel(16);
//!     local.post(About::Project(project), "opa".into(), &out).await;
//!     assert!(matches!(seen.recv().await, Some(Emit::Post { .. })));
//!     assert!(seen.try_recv().is_err(), "and no reply");
//! });
//! ```

use std::future::Future;
use std::sync::Arc;

use gc_domain::action::Context;
use gc_domain::event::DomainEvent;
use gc_domain::host::Host;
use gc_domain::id::{HostId, MemberId, ProjectId};
use gc_domain::member::{Member, MemberKind};
use gc_domain::message::{self, About, Content, mentions};
use gc_domain::project::Project;
use gc_domain::world::World;
use jiff::Timestamp;

use crate::connector::{Chat, Connector, Emit, NoActions, NoSignals, NoTabs, Outbox};

/// Tells where something real carries the chat, and the echo stays out.
type Quiet = Arc<dyn Fn(&About) -> bool + Send + Sync>;

/// The chat connector outside the demo: reports this machine, you and
/// your projects when plugged, and posts what you write.
#[derive(Clone)]
pub struct Local {
    me: MemberId,
    /// What it reports first, taken by the watch.
    world: Option<World>,
    /// Where something real carries the chat, and the echo stays out.
    quiet: Option<Quiet>,
}

impl std::fmt::Debug for Local {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Local")
            .field("me", &self.me)
            .finish_non_exhaustive()
    }
}

impl Local {
    /// You (`(id, name, handle)`), on `host`, in `projects` (each with
    /// its branch, if known), as of `now`.
    pub fn new(
        me: (MemberId, String, String),
        host: HostId,
        projects: Vec<(ProjectId, Option<String>)>,
        now: Timestamp,
    ) -> Self {
        let (id, name, handle) = me;
        let mut events = vec![
            DomainEvent::HostUpserted {
                host: Host {
                    id: host,
                    online: true,
                },
                at: now,
            },
            DomainEvent::MemberUpserted {
                member: Member {
                    id: id.clone(),
                    name,
                    kind: MemberKind::Human { handle },
                },
                at: now,
            },
        ];
        for (project, branch) in projects {
            events.push(DomainEvent::ProjectUpserted {
                project: Project {
                    id: project.clone(),
                    branch,
                },
                at: now,
            });
            events.push(DomainEvent::Joined {
                project,
                member: id.clone(),
            });
        }
        Self {
            me: id,
            world: Some(events.into_iter().collect()),
            quiet: None,
        }
    }

    /// The same, staying out of the rooms where `quiet` says something
    /// real carries the chat, such as a Claude session, which posts what
    /// you write itself.
    pub fn quiet_where(mut self, quiet: impl Fn(&About) -> bool + Send + Sync + 'static) -> Self {
        self.quiet = Some(Arc::new(quiet));
        self
    }

    /// What it reports when plugged, until then.
    pub fn world(&self) -> Option<&World> {
        self.world.as_ref()
    }
}

impl Connector for Local {
    /// None: writing in the bar is the chat's only way in.
    type Action = NoActions;
    type Signal = NoSignals;
    type Tab = NoTabs;

    fn name(&self) -> &str {
        "chat"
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
        }
    }
}

impl Chat for Local {
    async fn post(&mut self, about: About, text: String, out: &Outbox) {
        if self.quiet.as_ref().is_some_and(|quiet| quiet(&about)) {
            return;
        }
        out.emit(Emit::Post {
            about,
            content: Content::Chat(message::Chat {
                from: self.me.clone(),
                mentions: mentions(&text),
                text,
            }),
        })
        .await;
    }
}
