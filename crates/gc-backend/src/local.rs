//! What Ground Control knows by itself, outside the demo: this machine,
//! you, and the projects you listed, with their working copies as git
//! sees them (their worktrees too), what their READMEs say they are and
//! their logos, read again every so often; and what you write, posted as
//! you wrote it, with nobody pretending to answer.
//!
//! ```
//! use gc_backend::connector::{Chat, Emit, Outbox};
//! use gc_backend::local::Local;
//! use gc_domain::event::DomainEvent;
//! use gc_domain::id::{HostId, MemberId, ProjectId};
//! use gc_domain::message::About;
//! use gc_domain::project::Project;
//!
//! let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
//! runtime.block_on(async {
//!     let now = "2026-10-16T12:00:00Z".parse().unwrap();
//!     let project = ProjectId::new("ground-control");
//!     let mut local = Local::new(
//!         (MemberId::new("pedro"), "Pedro".into(), "pplanel".into()),
//!         HostId::new("arrakis"),
//!         vec![Project::new(project.clone())],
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

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use gc_domain::action::Context;
use gc_domain::event::DomainEvent;
use gc_domain::host::Host;
use gc_domain::id::{HostId, MemberId, ProjectId};
use gc_domain::member::{Member, MemberKind};
use gc_domain::message::{self, About, Content, mentions};
use gc_domain::project::Project;
use gc_domain::runtime::Worktree;
use gc_domain::world::World;
use jiff::Timestamp;

use crate::connector::{Chat, Connector, Emit, NoActions, NoPages, NoSignals, Outbox};
use crate::logo::Logos;
use crate::{git, readme};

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
    /// The projects, to read their working copies again.
    projects: Vec<Project>,
    /// How often to read the working copies again; never when `None`.
    git_every: Option<Duration>,
}

impl std::fmt::Debug for Local {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Local")
            .field("me", &self.me)
            .finish_non_exhaustive()
    }
}

impl Local {
    /// You (`(id, name, handle)`), on `host`, in `projects` (with what
    /// is known of them so far), as of `now`.
    pub fn new(
        me: (MemberId, String, String),
        host: HostId,
        projects: Vec<Project>,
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
        for project in &projects {
            events.push(DomainEvent::ProjectUpserted {
                project: project.clone(),
                at: now,
            });
            events.push(DomainEvent::Joined {
                project: project.id.clone(),
                member: id.clone(),
            });
        }
        Self {
            me: id,
            world: Some(events.into_iter().collect()),
            quiet: None,
            projects,
            git_every: None,
        }
    }

    /// The same, reading each project's working copy (at its path), its
    /// worktrees, README and logo when plugged and again `every` so often,
    /// reporting the project, or its worktrees, when what they say
    /// changes.
    pub fn watching_git(mut self, every: Duration) -> Self {
        self.git_every = Some(every);
        self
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
    type Page = NoPages;

    fn name(&self) -> &str {
        "chat"
    }

    async fn invoke(&mut self, action: NoActions, _context: Context, _out: &Outbox) {
        match action {}
    }

    fn watch(&mut self, out: Outbox) -> impl Future<Output = ()> + Send + 'static {
        let world = self.world.take();
        let projects = self.projects.clone();
        let every = self.git_every;
        async move {
            if let Some(world) = world {
                out.emit(Emit::Event(DomainEvent::Snapshot(Box::new(world))))
                    .await;
            }
            if let Some(every) = every {
                watch_git(projects, every, out).await;
            }
        }
    }
}

/// Reads each of `projects`' working copies, worktrees, READMEs and logos
/// now and `every` so often after, reporting a project, or its worktrees,
/// whenever what they say changes.
async fn watch_git(mut projects: Vec<Project>, every: Duration, out: Outbox) {
    let mut logos = Logos::default();
    let mut ticks = tokio::time::interval(every);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut worktrees: HashMap<ProjectId, Vec<Worktree>> = HashMap::new();
    loop {
        ticks.tick().await;
        for project in &mut projects {
            let Some(path) = project.path.clone() else {
                continue;
            };
            if let Some(read) = git::read_worktrees(&path).await
                && worktrees.get(&project.id) != Some(&read)
            {
                worktrees.insert(project.id.clone(), read.clone());
                out.emit(Emit::Event(DomainEvent::WorktreesChanged {
                    project: project.id.clone(),
                    worktrees: read,
                    at: Timestamp::now(),
                }))
                .await;
            }
            let Some(reading) = git::read(&path).await else {
                continue;
            };
            let read = Project {
                branch: reading.branch,
                git: Some(reading.copy),
                repository: reading.repository.or_else(|| project.repository.clone()),
                commits: reading.commits,
                description: readme::read(&path).await,
                logo: logos.read(&path, project.logo_file.as_deref()).await,
                ..project.clone()
            };
            if read != *project {
                *project = read;
                out.emit(Emit::Event(DomainEvent::ProjectUpserted {
                    project: project.clone(),
                    at: Timestamp::now(),
                }))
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
