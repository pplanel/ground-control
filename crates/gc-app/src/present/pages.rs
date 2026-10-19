//! The pages rooms show: each tab of a project's room, and the body of
//! a view or a direct room, as blocks in regions for [`crate::page`] to
//! lay out and draw. A connector's pages come as data
//! ([`gc_domain::page`]): what it declared, and what it last reported
//! about the project, turned here into blocks the app draws.

use gc_domain::id::ProjectId;
use gc_domain::page;
use gc_domain::room::Room;
use gc_domain::signal::Subject;
use gc_ui::items::ItemRow;
use gc_ui::state::{StateRow, StateValue};

use super::cards::{self, PageContext};
use crate::model::{Model, ProjectTab};
use crate::nav::Panel;
use crate::page::{Block, Body, LEFT, Page, RIGHT, Side, Sidebar};

/// The page of the tab that is up in `project`'s room.
pub(crate) fn project(model: &Model, project: &ProjectId) -> Page {
    let room = Room::Project(project.clone());
    match model.project_tab().cloned().unwrap_or_default() {
        ProjectTab::Overview => overview(model, project),
        ProjectTab::Agents => agents(model, &room),
        ProjectTab::Connector(_) => connector(model, project),
        ProjectTab::Settings => settings(model),
    }
}

/// The project at a glance, the full width: what it is, in a few lines
/// of its README beside its name, then its cards in a grid, those
/// Ground Control and the plugged connectors suggest.
fn overview(model: &Model, project: &ProjectId) -> Page {
    let context = PageContext::of(model, project);
    let mut main = Vec::new();
    if let Some(text) = model
        .world
        .project(project)
        .and_then(|p| p.description.clone())
    {
        main.push(Block::new(Body::Intro {
            name: project.to_string(),
            text,
        }));
    }
    let shown = cards::resolved(&model.plugged)
        .iter()
        .filter_map(|spec| cards::card(&context, spec))
        .collect();
    main.push(Block::new(Body::Cards(shown)));
    Page {
        main,
        ..Page::default()
    }
}

/// The project's agents beside its chat, and nothing on the right.
fn agents(model: &Model, room: &Room) -> Page {
    Page {
        main: vec![feed(model, room, "Chat")],
        left: Some(Sidebar {
            side: LEFT,
            blocks: vec![members(model, room)],
        }),
        right: None,
    }
}

/// A connector's tab: its pages to choose from (when it has more than
/// one), and the one shown, as the connector declared it and with what
/// it last reported about the project. The first table in the main
/// region is the one rows are selected in.
fn connector(model: &Model, project: &ProjectId) -> Page {
    let Some((pages, current)) = super::pages(model) else {
        return Page::default();
    };
    let Some(spec) = pages.get(current) else {
        return Page::default();
    };
    let reported = model
        .world
        .page(&Subject::Project(project.clone()), &spec.id)
        .cloned()
        .unwrap_or_default();
    let mut main = Vec::new();
    if pages.len() > 1 {
        main.push(Block::new(Body::Tabs {
            labels: pages.iter().map(|p| p.label.clone()).collect(),
            current,
        }));
    }
    let mut selecting = true;
    let shown: Vec<Block> = reported
        .main
        .iter()
        .filter_map(|block| {
            let block = block_of(model, block, selecting)?;
            selecting &= !matches!(block.body, Body::Table { .. });
            Some(block)
        })
        .collect();
    if shown.is_empty() {
        main.push(Block::new(Body::Note {
            text: "nothing here".into(),
            style: model.theme.offline.into(),
        }));
    }
    main.extend(shown);
    Page {
        main,
        left: sidebar(model, spec.left.as_ref(), &reported.left, LEFT),
        right: sidebar(model, spec.right.as_ref(), &reported.right, RIGHT),
    }
}

/// A connector's sidebar, if its page declares one: what it always
/// shows, then what was `reported` for it; `None` when that comes to
/// nothing.
fn sidebar(
    model: &Model,
    declared: Option<&page::Sidebar>,
    reported: &[page::Block],
    side: Side,
) -> Option<Sidebar> {
    let blocks: Vec<Block> = declared?
        .blocks
        .iter()
        .chain(reported)
        .filter_map(|block| block_of(model, block, false))
        .collect();
    (!blocks.is_empty()).then_some(Sidebar { side, blocks })
}

/// A connector's `block` as the page draws it; `None` when it has
/// nothing to show, such as actions none of which are plugged. A table
/// shows the selection when `selecting`.
fn block_of(model: &Model, block: &page::Block, selecting: bool) -> Option<Block> {
    let titled = |shown: Block, title: &Option<String>| match title {
        Some(title) => shown.titled(title.clone()),
        None => shown,
    };
    let shown = match block {
        page::Block::Table { columns, rows } => Block::new(Body::Table {
            columns: columns.clone(),
            rows: rows.clone(),
            selected: model.selected_row.filter(|_| selecting),
            focused: selecting && model.focus() == Panel::Feed,
        }),
        page::Block::Text { title, markdown } => {
            titled(Block::new(Body::Text(markdown.clone())), title)
        }
        page::Block::List { title, items } if !items.is_empty() => {
            let rows = items
                .iter()
                .map(|item| ItemRow {
                    level: item.level,
                    text: item.text.clone(),
                })
                .collect();
            titled(Block::new(Body::List(rows)), title)
        }
        page::Block::Pairs { title, pairs } if !pairs.is_empty() => {
            let rows = pairs
                .iter()
                .map(|pair| StateRow {
                    label: pair.label.clone(),
                    value: StateValue::Signal(pair.value.clone()),
                })
                .collect();
            titled(Block::new(Body::State(rows)), title)
        }
        page::Block::Actions { title, actions } => {
            let pairs = super::actions_named(&model.registry, actions);
            if pairs.is_empty() {
                return None;
            }
            titled(Block::new(Body::Pairs(pairs)), title)
        }
        page::Block::List { .. } | page::Block::Pairs { .. } => return None,
    };
    Some(shown)
}

/// The project's settings, to come.
fn settings(model: &Model) -> Page {
    Page {
        main: vec![Block::new(Body::Note {
            text: "Nothing to set here yet: the project's settings come soon.".into(),
            style: model.theme.text_subtle.into(),
        })],
        ..Page::default()
    }
}

/// A view across projects, or a direct room: its members, its feed, and
/// its state with the connectors' actions.
pub(crate) fn view(model: &Model, room: &Room) -> Page {
    let title = super::room_title(&model.world, room, &model.me);
    let state = super::room_state(&model.world, room, &model.me, &model.signals);
    let actions = super::actions(&model.registry);
    let mut right = vec![Block::new(Body::State(state)).titled("State")];
    if !actions.is_empty() {
        right.push(Block::new(Body::Pairs(actions)).titled("Actions"));
    }
    Page {
        main: vec![feed(model, room, &title)],
        left: Some(Sidebar {
            side: LEFT,
            blocks: vec![members(model, room)],
        }),
        right: Some(Sidebar {
            side: RIGHT,
            blocks: right,
        }),
    }
}

/// The room's members under their title, the selected one lit, filling
/// their sidebar.
fn members(model: &Model, room: &Room) -> Block {
    let rows = super::room_members(&model.world, room, &model.me);
    let selected = model.selected_member.as_ref().and_then(|id| {
        super::member_order(&model.world, room, &model.me)
            .iter()
            .position(|m| m == id)
    });
    Block::new(Body::Members {
        rows,
        selected,
        focused: model.focus() == Panel::Members,
    })
    .titled("Members")
    .fill()
}

/// The room's feed under `title`.
fn feed(model: &Model, room: &Room, title: &str) -> Block {
    let rows = super::room_feed(&model.world, &model.me, model.now, room);
    let selected = model.selected_message.as_ref().and_then(|id| {
        super::message_order(&model.world, Some(room))
            .iter()
            .position(|m| m == id)
    });
    Block::new(Body::Feed {
        rows,
        selected,
        focused: model.focus() == Panel::Feed,
    })
    .titled(title)
}
