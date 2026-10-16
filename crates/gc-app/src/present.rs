//! Presenters: the world, turned into the view models `gc_ui` draws.
//!
//! Everything a screen needs to decide (counts, ordering, names, relative
//! times) is worked out here, so widgets only draw.

use gc_domain::World;
use gc_domain::id::MemberId;
use gc_domain::member::{AgentRole, MemberKind};
use gc_domain::message::{About, Content, Message};
use gc_domain::room::Room;
use gc_ui::feed::{Author, AuthorKind, FeedLine, FeedRow};
use gc_ui::hosts::HostRow;
use gc_ui::projects::ProjectCard;
use gc_ui::rooms::{RoomKind, RoomRow};
use jiff::Timestamp;

/// Every project as a card, as `me` sees it.
pub(crate) fn projects(world: &World, me: &MemberId) -> Vec<ProjectCard> {
    world
        .projects()
        .map(|project| {
            let room = Room::Project(project.id.clone());
            // A coordinator is always there; the card lists who is working.
            let agents = world
                .members_of(&project.id)
                .filter_map(|m| {
                    m.agent()
                        .filter(|a| a.role != AgentRole::Coordinator)
                        .map(|a| (m.name.clone(), a.presence))
                })
                .collect();
            ProjectCard {
                name: project.id.to_string(),
                ci: project.ci,
                branch: project.branch.clone(),
                agents,
                unread: world.unread(&room, me).count(),
                needs_you: world.pending(Some(&room)).count(),
            }
        })
        .collect()
}

/// The views across projects.
pub(crate) fn views(world: &World, me: &MemberId) -> Vec<RoomRow> {
    let alerts = Room::Alerts;
    vec![RoomRow {
        name: "Alerts".into(),
        kind: RoomKind::Alerts,
        unread: world.unread(&alerts, me).count(),
        needs_you: world.pending(Some(&alerts)).count(),
    }]
}

/// The direct conversations `me` takes part in.
pub(crate) fn directs(world: &World, me: &MemberId) -> Vec<RoomRow> {
    world
        .directs(me)
        .map(|direct| RoomRow {
            name: direct
                .other(me)
                .map_or_else(|| "?".into(), |m| author(world, m).name),
            kind: RoomKind::Direct,
            unread: world.unread(&Room::Direct(direct.clone()), me).count(),
            needs_you: 0,
        })
        .collect()
}

/// Every message merged into one feed, oldest first.
pub(crate) fn lobby_feed(world: &World, me: &MemberId, now: Timestamp) -> Vec<FeedRow> {
    let mut messages: Vec<&Message> = world.all_messages().collect();
    messages.sort_by_key(|m| (m.at, m.id.clone()));
    messages
        .into_iter()
        .map(|message| FeedRow {
            time: ago(now, message.at),
            room: Some(label(world, &message.about, me)),
            line: feed_line(world, &message.content),
        })
        .collect()
}

/// The machines, by name.
pub(crate) fn hosts(world: &World) -> Vec<HostRow> {
    world
        .hosts()
        .map(|h| HostRow {
            name: h.id.to_string(),
            online: h.online,
        })
        .collect()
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
    }
}

/// A member as the feed shows them; an unknown id shows as itself.
fn author(world: &World, id: &MemberId) -> Author {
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
fn label(world: &World, about: &About, me: &MemberId) -> String {
    match about {
        About::Project(project) => project.to_string(),
        About::Direct(direct) => format!(
            "@{}",
            direct
                .other(me)
                .map_or_else(|| "?".into(), |m| author(world, m).name)
        ),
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

#[cfg(test)]
mod tests {
    use super::*;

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
