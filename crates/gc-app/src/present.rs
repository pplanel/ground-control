//! Presenters: the world, turned into the view models `gc_ui` draws.
//!
//! Everything a screen needs to decide (counts, ordering, names, relative
//! times) is worked out here, so widgets only draw. The order of rooms and
//! messages comes from one place ([`room_order`], [`message_order`]), used
//! both to draw and to move the selection, so the two can't disagree.

use std::path::Path;

use gc_domain::World;
use gc_domain::id::{ActionId, GroupId, MemberId, MessageId, ProjectId};
use gc_domain::member::{AgentRole, MemberKind, Presence};
use gc_domain::message::{About, Content, Message, Source};
use gc_domain::page::{Block as PageBlock, PageSpec, Row};
use gc_domain::plug::Plug;
use gc_domain::room::Room;
use gc_domain::signal::{SignalSpec, Subject, SubjectKind, Tone, Value};
use gc_ui::feed::{Author, AuthorKind, FeedLine, FeedRow};
use gc_ui::header::ProjectHeader;
use gc_ui::help::HelpRow;
use gc_ui::hints::Hint;
use gc_ui::hosts::HostRow;
use gc_ui::markdown::Format;
use gc_ui::members::MemberRow;
use gc_ui::navigator::{NavEntry, NavSection};
use gc_ui::pairs::Pair;
use gc_ui::projects::ProjectCard;
use gc_ui::rooms::{RoomKind, RoomRow};
use gc_ui::state::{StateRow, StateValue, presence_word};
use jiff::Timestamp;

use crate::model::{Mode, Model, ProjectTab, Screen};
use crate::registry::{Entry, Registry, Run};

pub(crate) mod cards;
pub(crate) mod inspector;
pub(crate) mod pages;
pub(crate) mod runtime;

/// Every room in navigator order: projects, then views and group rooms,
/// then direct conversations.
pub(crate) fn room_order(world: &World, me: &MemberId) -> Vec<Room> {
    world
        .projects()
        .map(|p| Room::Project(p.id.clone()))
        .chain([Room::Alerts])
        .chain(world.groups().map(|g| Room::Group(g.id.clone())))
        .chain(world.directs(me).cloned().map(Room::Direct))
        .collect()
}

/// The messages in `room`, or the lobby's (those of no room), in feed
/// order (oldest first).
pub(crate) fn message_order(world: &World, room: Option<&Room>) -> Vec<MessageId> {
    sorted_messages(world, room)
        .into_iter()
        .map(|m| m.id.clone())
        .collect()
}

/// The navigator's sections, built from [`room_order`]; project cards
/// lead with the first of `signals` declared for cards.
pub(crate) fn navigator(world: &World, me: &MemberId, signals: &[SignalSpec]) -> Vec<NavSection> {
    let mut sections = [
        ("Projects", Vec::new()),
        ("Rooms", Vec::new()),
        ("Direct", Vec::new()),
    ]
    .map(|(title, entries)| NavSection { title, entries });
    for room in room_order(world, me) {
        let section = match room {
            Room::Project(_) => 0,
            Room::Alerts | Room::Group(_) => 1,
            Room::Direct(_) => 2,
        };
        sections[section]
            .entries
            .push(entry(world, me, signals, &room));
    }
    sections.into()
}

/// One room as the navigator shows it.
fn entry(world: &World, me: &MemberId, signals: &[SignalSpec], room: &Room) -> NavEntry {
    let unread = world.unread(room, me).count();
    let needs_you = world.pending(Some(room)).count();
    match room {
        Room::Project(id) => {
            let project = world.project(id);
            // A coordinator is always there; the card lists who is working.
            let agents = world
                .members_of(id)
                .filter(|m| m.here())
                .filter_map(|m| {
                    m.agent()
                        .filter(|a| a.role != AgentRole::Coordinator)
                        .map(|a| (m.name.clone(), a.presence.clone()))
                })
                .collect();
            NavEntry::Project(ProjectCard {
                name: id.to_string(),
                status: card_tone(world, signals, id),
                branch: project.and_then(|p| p.branch.clone()),
                agents,
                unread,
                needs_you,
            })
        }
        Room::Alerts => NavEntry::Room(RoomRow {
            name: "Alerts".into(),
            kind: RoomKind::Alerts,
            unread,
            needs_you,
        }),
        Room::Direct(direct) => NavEntry::Room(RoomRow {
            name: direct
                .other(me)
                .map_or_else(|| "?".into(), |m| author(world, m).name),
            kind: RoomKind::Direct,
            unread,
            needs_you,
        }),
        Room::Group(group) => NavEntry::Room(RoomRow {
            name: group_name(world, group),
            kind: RoomKind::Group,
            unread,
            needs_you,
        }),
    }
}

/// The messages that belong to no room, such as a machine's, in
/// [`message_order`]. What happens in a room stays there.
pub(crate) fn lobby_feed(world: &World, me: &MemberId, now: Timestamp) -> Vec<FeedRow> {
    feed(world, me, now, None, true)
}

/// The messages `room` shows, in [`message_order`]. Only a view that mixes
/// projects, such as Alerts, shows which room each came from.
pub(crate) fn room_feed(world: &World, me: &MemberId, now: Timestamp, room: &Room) -> Vec<FeedRow> {
    feed(world, me, now, Some(room), matches!(room, Room::Alerts))
}

fn feed(
    world: &World,
    me: &MemberId,
    now: Timestamp,
    room: Option<&Room>,
    labelled: bool,
) -> Vec<FeedRow> {
    let mut rows: Vec<FeedRow> = sorted_messages(world, room)
        .into_iter()
        .map(|message| FeedRow {
            time: ago(now, message.at),
            room: labelled.then(|| label(world, &message.about, me)),
            line: feed_line(world, &message.content),
        })
        .collect();
    // What agents are writing comes last, after every message, so the
    // rows before keep their places.
    if let Some(about) = room.and_then(Room::about) {
        rows.extend(world.drafts(&about).map(|(member, text)| FeedRow {
            time: "now".into(),
            room: None,
            line: FeedLine::Typing {
                author: author(world, member),
                text: text.to_string(),
            },
        }));
    }
    rows
}

/// A group room's name, or its id while it isn't known.
fn group_name(world: &World, group: &GroupId) -> String {
    world
        .group(group)
        .map_or_else(|| group.to_string(), |g| g.name.clone())
}

/// A room's name: the project, `Alerts`, `#` and a group's name, or `@`
/// and the other member.
pub(crate) fn room_title(world: &World, room: &Room, me: &MemberId) -> String {
    match room {
        Room::Project(project) => project.to_string(),
        Room::Alerts => "Alerts".into(),
        Room::Direct(direct) => label(world, &About::Direct(direct.clone()), me),
        Room::Group(group) => label(world, &About::Group(group.clone()), me),
    }
}

/// Who is in `room`, in list order: agents (coordinators first, then the
/// machines' own agents, then workers), then people. Alerts lists the
/// agents waiting on a decision; a direct room, its two members.
pub(crate) fn member_order(world: &World, room: &Room, me: &MemberId) -> Vec<MemberId> {
    let mut ids: Vec<MemberId> = match room {
        Room::Project(project) => world
            .members_of(project)
            .filter(|m| m.here())
            .map(|m| m.id.clone())
            .collect(),
        Room::Alerts => world
            .pending(Some(room))
            .map(|(_, r)| r.from.clone())
            .collect(),
        Room::Direct(direct) => direct
            .other(me)
            .cloned()
            .into_iter()
            .chain([me.clone()])
            .collect(),
        Room::Group(group) => world
            .group(group)
            .map(|g| {
                g.members
                    .iter()
                    .filter(|m| *m != me)
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
            .into_iter()
            .chain([me.clone()])
            .collect(),
    };
    ids.dedup();
    let rank = |id: &MemberId| match world.member(id).map(|m| &m.kind) {
        Some(MemberKind::Agent(agent)) => match agent.role {
            AgentRole::Coordinator => 0,
            AgentRole::HostAgent => 1,
            AgentRole::Worker => 2,
        },
        Some(MemberKind::Human { .. }) | None => 3,
    };
    ids.sort_by_key(|id| (rank(id), id.clone()));
    ids
}

/// The members of `room` as the list shows them, in [`member_order`].
pub(crate) fn room_members(world: &World, room: &Room, me: &MemberId) -> Vec<MemberRow> {
    member_order(world, room, me)
        .iter()
        .map(|id| {
            let member = world.member(id);
            let (presence, provider, detail) = match member.map(|m| &m.kind) {
                Some(MemberKind::Agent(agent)) => {
                    let role = match agent.role {
                        AgentRole::Coordinator => "coordinator",
                        AgentRole::HostAgent => "host agent",
                        AgentRole::Worker => "worker",
                    };
                    // What it is doing, while it does something or waits
                    // on you; what it is, otherwise.
                    let detail = if agent.presence.busy() || agent.presence == Presence::Waiting {
                        presence_word(&agent.presence)
                    } else {
                        format!("{role} · {}", agent.host)
                    };
                    (Some(agent.presence.clone()), agent.provider, detail)
                }
                Some(MemberKind::Human { handle }) => (None, None, format!("@{handle}")),
                None => (None, None, String::new()),
            };
            MemberRow {
                author: author(world, id),
                presence,
                provider,
                detail,
            }
        })
        .collect()
}

/// The tone of the first of `signals` declared for cards, about
/// `project`; quiet when none is plugged or none has said yet.
fn card_tone(world: &World, signals: &[SignalSpec], project: &ProjectId) -> Tone {
    let subject = Subject::Project(project.clone());
    signals
        .iter()
        .find(|spec| spec.on_card && spec.about == SubjectKind::Project)
        .and_then(|spec| match world.signal(&subject, &spec.id) {
            Some(Value::Status { tone, .. }) => Some(*tone),
            _ => None,
        })
        .unwrap_or_default()
}

/// What `room` is about, at a glance; for a project, with every one of
/// `signals` declared about projects.
pub(crate) fn room_state(
    world: &World,
    room: &Room,
    me: &MemberId,
    signals: &[SignalSpec],
) -> Vec<StateRow> {
    let unread = StateRow {
        label: "unread".into(),
        value: StateValue::Count {
            n: world.unread(room, me).count(),
            attention: false,
        },
    };
    let needs_you = StateRow {
        label: "needs you".into(),
        value: StateValue::Count {
            n: world.pending(Some(room)).count(),
            attention: true,
        },
    };
    match room {
        Room::Project(id) => {
            let working = world
                .members_of(id)
                .filter_map(|m| m.agent())
                .filter(|a| a.presence.busy())
                .count();
            let subject = Subject::Project(id.clone());
            // Only what there is: a signal nobody reported, such as CI on
            // a project without it, and counts at zero stay out.
            let signal_rows = signals
                .iter()
                .filter(|spec| spec.about == SubjectKind::Project)
                .filter_map(|spec| {
                    Some(StateRow {
                        label: spec.label.clone(),
                        value: StateValue::Signal(world.signal(&subject, &spec.id)?.clone()),
                    })
                });
            // The branch is in the project's header.
            let mut rows: Vec<StateRow> = signal_rows.collect();
            rows.extend(
                [
                    StateRow {
                        label: "working".into(),
                        value: StateValue::Count {
                            n: working,
                            attention: false,
                        },
                    },
                    needs_you,
                    unread,
                ]
                .into_iter()
                .filter(|row| !matches!(row.value, StateValue::Count { n: 0, .. })),
            );
            rows
        }
        Room::Alerts => vec![
            needs_you,
            StateRow {
                label: "alerts".into(),
                value: StateValue::Count {
                    n: world.messages(room).count(),
                    attention: false,
                },
            },
            unread,
        ],
        Room::Direct(direct) => {
            let other = direct.other(me).and_then(|id| world.member(id));
            let with = match other.map(|m| &m.kind) {
                Some(MemberKind::Agent(agent)) => StateValue::Presence(agent.presence.clone()),
                Some(MemberKind::Human { handle }) => StateValue::Text(format!("@{handle}")),
                None => StateValue::Text("unknown".into()),
            };
            vec![
                StateRow {
                    label: "with".into(),
                    value: with,
                },
                unread,
            ]
        }
        Room::Group(group) => vec![
            StateRow {
                label: "members".into(),
                value: StateValue::Count {
                    n: world.group(group).map_or(0, |g| g.members.len()),
                    attention: false,
                },
            },
            unread,
        ],
    }
}

/// The bar's hints: in Normal, the bindings the table marks for it; in
/// Insert, how to send, complete and leave.
pub(crate) fn hints(registry: &Registry, mode: &Mode) -> Vec<Hint> {
    if *mode == Mode::Insert {
        // Insert's keys live in `update` for now; they join the keymap
        // with the action registry (HGR-223).
        return [("enter", "send"), ("tab", "complete"), ("esc", "normal")]
            .into_iter()
            .map(|(keys, label)| Hint {
                keys: keys.into(),
                label,
            })
            .collect();
    }
    registry
        .keymap()
        .bindings()
        .iter()
        .filter_map(|b| {
            b.hint.map(|label| Hint {
                keys: b.keys_label(),
                label,
            })
        })
        .collect()
}

/// Every binding, then every `/command`, for the keys overlay.
pub(crate) fn help(registry: &Registry) -> Vec<HelpRow> {
    let bindings = registry.keymap().bindings().iter().map(|b| HelpRow {
        keys: b.keys_label(),
        text: b.help.clone(),
    });
    let commands = registry.entries().iter().filter_map(|e| {
        Some(HelpRow {
            keys: format!("/{}", e.commands.first()?),
            text: e.summary.clone(),
        })
    });
    bindings.chain(commands).collect()
}

/// The machines, by name.
pub(crate) fn hosts(world: &World) -> Vec<HostRow> {
    world
        .hosts()
        .map(|h| HostRow {
            name: h.id.to_string(),
            online: h.online,
            // Coordinators, one per project, would crowd their machine.
            agents: world
                .members()
                .filter(|m| m.here())
                .filter_map(|m| {
                    m.agent()
                        .filter(|a| a.host == h.id && a.role != AgentRole::Coordinator)
                        .map(|a| (m.name.clone(), a.presence.clone()))
                })
                .collect(),
        })
        .collect()
}

/// The connectors' actions, each by its keys (or its `/command` when it
/// has none) and what it does.
pub(crate) fn actions(registry: &Registry) -> Vec<Pair> {
    registry
        .entries()
        .iter()
        .filter_map(|e| action(registry, e))
        .collect()
}

/// The connector action `entry` by its keys (or its `/command` when it
/// has none) and what it does; `None` for the app's own actions and
/// those reached by neither.
fn action(registry: &Registry, entry: &Entry) -> Option<Pair> {
    if !matches!(entry.run, Run::Connector(..)) {
        return None;
    }
    let key = registry
        .keymap()
        .keys_for(&entry.id)
        .or_else(|| entry.commands.first().map(|c| format!("/{c}")))?;
    Some(Pair {
        key,
        value: entry.summary.clone(),
    })
}

/// The actions named `ids`, in that order, as [`actions`] shows them;
/// those not plugged are left out.
pub(crate) fn actions_named(registry: &Registry, ids: &[ActionId]) -> Vec<Pair> {
    ids.iter()
        .filter_map(|id| action(registry, registry.entry(id)?))
        .collect()
}

/// The plugged connectors, each with what it brings.
pub(crate) fn connectors(plugged: &[Plug]) -> Vec<Pair> {
    plugged
        .iter()
        .map(|plug| {
            let mut brings: Vec<String> = plug.signals.iter().map(|s| s.label.clone()).collect();
            brings.extend(
                plug.actions
                    .iter()
                    .filter_map(|a| a.command.as_ref().map(|c| format!("/{c}"))),
            );
            if plug.capabilities.chat {
                brings.push("messages".into());
            }
            if plug.capabilities.agents {
                brings.push("permissions".into());
            }
            Pair {
                key: plug.name.clone(),
                value: brings.join(" · "),
            }
        })
        .collect()
}

/// Messages in `room`, by time, then id. For `None`, the lobby's: those
/// about a machine, which no room selects.
fn sorted_messages<'a>(world: &'a World, room: Option<&Room>) -> Vec<&'a Message> {
    let mut messages: Vec<&Message> = world
        .all_messages()
        .filter(|m| match room {
            Some(room) => room.matches(m),
            None => matches!(m.about, About::Host(_)),
        })
        .collect();
    messages.sort_by_key(|m| (m.at, m.id.clone()));
    messages
}

fn feed_line(world: &World, content: &Content) -> FeedLine {
    match content {
        Content::Chat(chat) => FeedLine::Chat {
            author: author(world, &chat.from),
            text: chat.text.clone(),
        },
        Content::Event(event) => FeedLine::Event {
            source: event.source,
            text: event.text.clone(),
        },
        Content::Permission(request) => FeedLine::Permission {
            author: author(world, &request.from),
            tool: request.tool.clone(),
            summary: request.summary.clone(),
            state: request.state,
        },
        // A line of what the agent is doing; the inspector has the rest.
        Content::Tool(call) => {
            let mut lines = call.input.lines();
            let first = lines
                .next()
                .unwrap_or_default()
                .trim_end_matches([' ', '\\']);
            let more = if lines.next().is_some() { " …" } else { "" };
            FeedLine::Event {
                source: Source::Process,
                text: format!("{} · {first}{more}", call.tool),
            }
        }
    }
}

/// Message `id` whole, for the reader: a title saying who (or what) and
/// when, all its text, and how that reads: a chat message as markdown.
pub(crate) fn reading(
    world: &World,
    now: Timestamp,
    id: &MessageId,
) -> Option<(String, String, Format)> {
    let message = world.all_messages().find(|m| m.id == *id)?;
    let when = ago(now, message.at);
    let format = match message.content {
        Content::Chat(_) => Format::Markdown,
        Content::Event(_) | Content::Permission(_) | Content::Tool(_) => Format::Plain,
    };
    let (who, text) = match &message.content {
        Content::Chat(chat) => (author(world, &chat.from).name, chat.text.clone()),
        Content::Event(event) => {
            let source = match event.source {
                Source::Git => "git",
                Source::GitHub => "github",
                Source::Linear => "linear",
                Source::Ci => "ci",
                Source::Host => "host",
                Source::Process => "process",
            };
            (source.to_string(), event.text.clone())
        }
        Content::Permission(request) => (
            format!(
                "{} asks to use {}",
                author(world, &request.from).name,
                request.tool
            ),
            request.summary.clone(),
        ),
        Content::Tool(call) => {
            let output = call.output.as_ref().map(|o| o.text.as_str());
            (
                format!("{} ran {}", author(world, &call.from).name, call.tool),
                [Some(call.input.as_str()), output]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join("\n\n"),
            )
        }
    };
    Some((format!("{who} · {when}"), text, format))
}

/// A member as the feed shows them; an unknown id shows as itself.
pub(crate) fn author(world: &World, id: &MemberId) -> Author {
    match world.member(id) {
        Some(member) => Author {
            name: member.name.clone(),
            kind: match member.kind {
                MemberKind::Human { .. } => AuthorKind::Human,
                MemberKind::Agent(_) => AuthorKind::Agent,
            },
        },
        None => Author {
            name: id.to_string(),
            kind: AuthorKind::Human,
        },
    }
}

/// What a message is about, named for a feed that mixes them: the project,
/// `@` and the other member of a direct conversation, or the machine.
pub(crate) fn label(world: &World, about: &About, me: &MemberId) -> String {
    match about {
        About::Project(project) => project.to_string(),
        About::Direct(direct) => format!(
            "@{}",
            direct
                .other(me)
                .map_or_else(|| "?".into(), |m| author(world, m).name)
        ),
        About::Group(group) => format!("#{}", group_name(world, group)),
        About::Host(host) => host.to_string(),
    }
}

/// How long before `now` `at` was, in its largest whole unit: `now`, `4m`,
/// `2h`, `3d`. A time after `now` (clock skew) reads as `now`.
pub(crate) fn ago(now: Timestamp, at: Timestamp) -> String {
    let secs = now.duration_since(at).as_secs().max(0);
    match secs {
        0..60 => "now".to_string(),
        60..3_600 => format!("{}m", secs / 60),
        3_600..86_400 => format!("{}h", secs / 3_600),
        _ => format!("{}d", secs / 86_400),
    }
}

/// The rows of the open page's first table, about the open project, or
/// none: the rows the selection walks.
pub(crate) fn table_rows(model: &Model) -> &[Row] {
    table(model).map(|(_, rows)| rows).unwrap_or_default()
}

/// The headings and rows of the open page's first table, about the open
/// project, if it has one.
pub(crate) fn table(model: &Model) -> Option<(&[String], &[Row])> {
    let content = match (&model.screen, model.page()) {
        (Screen::Room(Room::Project(project)), Some(page)) => {
            model.world.page(&Subject::Project(project.clone()), page)
        }
        _ => None,
    };
    content
        .into_iter()
        .flat_map(|c| &c.main)
        .find_map(|block| match block {
            PageBlock::Table { columns, rows } => Some((columns.as_slice(), rows.as_slice())),
            _ => None,
        })
}

/// `project`'s header: its logo, name, working copy, repository and
/// branch, and how many of its requests wait for you. Paths under your
/// home show from `~`.
pub(crate) fn header(model: &Model, project: &ProjectId) -> ProjectHeader {
    let (world, home) = (&model.world, model.home.as_deref());
    let known = world.project(project);
    let git = known.and_then(|p| p.git).unwrap_or_default();
    let upstream = git.upstream.unwrap_or_default();
    ProjectHeader {
        name: project.to_string(),
        icon: model.pictures.icon(project).cloned(),
        trail: Vec::new(),
        path: known
            .and_then(|p| p.path.as_deref())
            .map(|p| shown_path(p, home)),
        repository: known.and_then(|p| p.repository.clone()),
        branch: known.and_then(|p| p.branch.clone()),
        ahead: upstream.ahead,
        behind: upstream.behind,
        dirty: git.dirty,
        worktrees: git.worktrees,
        needs_you: world.pending(Some(&Room::Project(project.clone()))).count(),
    }
}

/// `path` as shown: from `~` when it is under `home`.
pub(crate) fn shown_path(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// The labels of a project's tabs, and which is up.
pub(crate) fn project_tabs(model: &Model) -> (Vec<String>, usize) {
    let tabs = model.project_tabs();
    let here = model.project_tab().cloned().unwrap_or_default();
    let labels = tabs.iter().map(|tab| tab_label(model, tab)).collect();
    let current = tabs
        .iter()
        .position(|tab| model.same_tab(tab, &here))
        .unwrap_or(0);
    (labels, current)
}

/// What `tab` is called on the bar: a connector's by its title.
fn tab_label(model: &Model, tab: &ProjectTab) -> String {
    match tab {
        ProjectTab::Overview => "Overview".to_string(),
        ProjectTab::Agents(_) => "Agents".to_string(),
        ProjectTab::Connector(page) => model
            .plug_of(page)
            .map(|plug| {
                if plug.title.is_empty() {
                    plug.name.clone()
                } else {
                    plug.title.clone()
                }
            })
            .unwrap_or_else(|| page.to_string()),
        ProjectTab::Settings => "Settings".to_string(),
    }
}

/// Where in the open project you are, for its header: the tab that is
/// up, and the page shown when it has several (`Linear`, `Issues`).
pub(crate) fn trail(model: &Model) -> Vec<String> {
    let Some(tab) = model.project_tab() else {
        return Vec::new();
    };
    let mut trail = vec![tab_label(model, tab)];
    let (pages, current) = model.tab_pages();
    if pages.len() > 1
        && let Some(page) = pages.get(current)
    {
        trail.push(page.clone());
    }
    trail
}

/// The pages of the connector whose tab is up, and which is shown;
/// `None` when no connector's tab is up.
pub(crate) fn pages(model: &Model) -> Option<(Vec<&PageSpec>, usize)> {
    let open = model.page()?;
    let pages = Model::pages_of(model.plug_of(open)?);
    let current = pages.iter().position(|p| p.id == *open).unwrap_or(0);
    Some((pages, current))
}

/// The members of `room` doing something or waiting on you, in
/// [`member_order`].
pub(crate) fn working(world: &World, room: &Room, me: &MemberId) -> Vec<MemberRow> {
    room_members(world, room, me)
        .into_iter()
        .filter(|row| {
            row.presence
                .as_ref()
                .is_some_and(|p| p.busy() || *p == Presence::Waiting)
        })
        .collect()
}

/// What `/metrics` shows: uptime, frames, events by kind, commands,
/// what the world holds and what is plugged.
pub(crate) fn metrics(model: &Model) -> Vec<HelpRow> {
    let m = &model.metrics;
    let ms = |d: std::time::Duration| format!("{:.1} ms", d.as_secs_f64() * 1000.0);
    let up = model.now.duration_since(model.started).as_secs().max(0);
    let mut rows = vec![
        (
            "uptime".to_string(),
            format!("{}m {:02}s", up / 60, up % 60),
        ),
        (
            "frames".into(),
            format!(
                "{} · mean {} · slowest {} · last {}",
                m.frames,
                ms(m.mean_frame()),
                ms(m.slowest),
                ms(m.latest)
            ),
        ),
        ("commands".into(), m.commands.to_string()),
    ];
    let total: u64 = m.events.values().sum();
    let by_kind: Vec<String> = m.events.iter().map(|(k, n)| format!("{k} {n}")).collect();
    rows.push((
        "events".into(),
        format!("{total} · {}", by_kind.join(" · ")),
    ));
    rows.push((
        "world".into(),
        format!(
            "{} messages · {} members · {} projects",
            model.world.all_messages().count(),
            model.world.members().count(),
            model.world.projects().count()
        ),
    ));
    let plugged: Vec<&str> = model.plugged.iter().map(|p| p.name.as_str()).collect();
    rows.push(("connectors".into(), plugged.join(" · ")));
    rows.into_iter()
        .map(|(keys, text)| HelpRow { keys, text })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_under_home_show_from_a_tilde() {
        let home = Some(Path::new("/Users/pplanel"));
        let shown = |p: &str| shown_path(Path::new(p), home);
        assert_eq!(
            shown("/Users/pplanel/src/ground-control"),
            "~/src/ground-control"
        );
        assert_eq!(shown("/Users/pplanel"), "~");
        assert_eq!(
            shown("/Users/pplanelx/src"),
            "/Users/pplanelx/src",
            "a prefix only, not under it"
        );
        assert_eq!(shown_path(Path::new("/srv/x"), None), "/srv/x");
    }

    #[test]
    fn ago_uses_the_largest_whole_unit() {
        let now: Timestamp = "2026-10-16T12:00:00Z".parse().unwrap();
        let before = |s: &str| ago(now, s.parse().unwrap());
        assert_eq!(before("2026-10-16T12:00:00Z"), "now");
        assert_eq!(before("2026-10-16T11:59:01Z"), "now");
        assert_eq!(before("2026-10-16T11:56:00Z"), "4m");
        assert_eq!(before("2026-10-16T09:30:00Z"), "2h");
        assert_eq!(before("2026-10-13T12:00:00Z"), "3d");
        assert_eq!(
            before("2026-10-16T12:05:00Z"),
            "now",
            "clock skew never shows negative times"
        );
    }
}
