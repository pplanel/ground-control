//! The pages rooms show: each tab of a project's room, and the body of
//! a view or a direct room, as blocks in regions for [`crate::page`] to
//! lay out and draw.

use gc_domain::id::ProjectId;
use gc_domain::room::Room;

use crate::model::{Model, ProjectTab};
use crate::nav::Panel;
use crate::page::{Block, Body, LEFT, Page, RIGHT, Sidebar};

/// The page of the tab that is up in `project`'s room.
pub(crate) fn project(model: &Model, project: &ProjectId) -> Page {
    let room = Room::Project(project.clone());
    match model.project_tab().cloned().unwrap_or_default() {
        ProjectTab::Overview => overview(model, &room),
        ProjectTab::Agents => agents(model, &room),
        ProjectTab::Connector(_) => connector(model),
        ProjectTab::Settings => settings(model),
    }
}

/// The project at a glance, the full width: its state, who is working,
/// and what waits for you, which takes what is left.
fn overview(model: &Model, room: &Room) -> Page {
    let state = super::room_state(&model.world, room, &model.me, &model.signals);
    let working = super::working(&model.world, room, &model.me);
    let needs = super::needs(&model.world, &model.me, model.now, room);
    let mut main = vec![Block::new(Body::State(state)).titled("State")];
    if !working.is_empty() {
        main.push(
            Block::new(Body::Members {
                rows: working,
                selected: None,
                focused: false,
            })
            .titled("Working"),
        );
    }
    main.push(Block::new(Body::Needs(needs)).titled("Needs you"));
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

/// A connector's tab: its tables to choose from (when it has more than
/// one), the one shown, and the connector's actions beside them.
fn connector(model: &Model) -> Page {
    let Some((tables, current)) = super::tables(model) else {
        return Page::default();
    };
    let Some(table) = tables.get(current) else {
        return Page::default();
    };
    let mut main = Vec::new();
    if tables.len() > 1 {
        main.push(Block::new(Body::Tabs {
            labels: tables.iter().map(|t| t.label.clone()).collect(),
            current,
        }));
    }
    main.push(Block::new(Body::Table {
        columns: table.columns.clone(),
        rows: super::tab_rows(model).to_vec(),
        selected: model.selected_row,
        focused: model.focus() == Panel::Feed,
    }));
    let actions = model
        .plug_of(&table.id)
        .map(|plug| super::actions_of(&model.registry, &plug.name))
        .unwrap_or_default();
    let right = (!actions.is_empty()).then(|| Sidebar {
        side: RIGHT,
        blocks: vec![Block::new(Body::Pairs(actions)).titled("Actions")],
    });
    Page {
        main,
        left: None,
        right,
    }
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
