//! The pages rooms show: each tab of a project's room, and the body of
//! a view or a direct room, as blocks in regions for [`crate::page`] to
//! lay out and draw. A connector's pages come as data
//! ([`gc_domain::page`]): what it declared, and what it last reported
//! about the project, turned here into blocks the app draws. Its actions
//! become buttons, built from the registry: their keys as bound, their
//! icons from the theme's set, and on the right of its tab, the focused
//! one when they have focus.

use gc_domain::id::{ActionId, ProjectId};
use gc_domain::page;
use gc_domain::room::Room;
use gc_domain::settings::{Applies, Key, Reach, Source};
use gc_domain::signal::{Subject, Tone, Value};
use gc_ui::buttons::Button;
use gc_ui::gradient;
use gc_ui::items::ItemRow;
use gc_ui::state::{StateRow, StateValue};

use super::cards::{self, PageContext};
use crate::inspector;
use crate::model::{Model, ProjectTab};
use crate::nav::Panel;
use crate::page::{Block, Body, INSPECTOR, LEFT, Page, RIGHT, Side, Sidebar};

/// The page of the tab that is up in `project`'s room, with the
/// selection's details on the right when they show there.
pub(crate) fn project(model: &Model, project: &ProjectId) -> Page {
    let room = Room::Project(project.clone());
    let page = match model.project_tab().cloned().unwrap_or_default() {
        ProjectTab::Overview => overview(model, project),
        ProjectTab::Agents => agents(model, &room),
        ProjectTab::Connector(_) => connector(model, project),
        ProjectTab::Settings => settings(model, project),
    };
    inspected(model, page)
}

/// `page` with the selection's details at the bottom of its right
/// sidebar, under what it shows there (a connector's actions), when they
/// show beside the page; the sidebar widens to the inspector's width.
fn inspected(model: &Model, mut page: Page) -> Page {
    let Some(details) = inspector::beside(model) else {
        return page;
    };
    let mut blocks = details.blocks;
    if let Some(first) = blocks.first_mut() {
        first.title = Some(details.title);
    }
    let right = page.right.get_or_insert(Sidebar {
        side: INSPECTOR,
        blocks: Vec::new(),
    });
    right.side = INSPECTOR;
    right.blocks.extend(blocks);
    page
}

/// The project at a glance, the full width: what it is, as its settings
/// say or in a few lines of its README, beside its logo (or its name, in
/// its own colors); then its cards in a grid, those Ground Control and
/// the plugged connectors suggest, or those its settings pick, in their
/// order.
fn overview(model: &Model, project: &ProjectId) -> Page {
    let context = PageContext::of(model, project);
    let name = project.to_string();
    let text = model
        .settings
        .text(Some(project), Key::Description)
        .or_else(|| {
            model
                .world
                .project(project)
                .and_then(|p| p.description.clone())
        })
        .unwrap_or_default();
    let mut main = vec![Block::new(Body::Intro {
        colors: gradient::pair(&name),
        logo: model.pictures.banner(project).cloned(),
        name,
        text,
    })];
    let picked = model.settings.get(Some(project), Key::OverviewCards).value;
    let picked = picked.map(|_| model.settings.list(Some(project), Key::OverviewCards));
    let shown = cards::chosen(cards::resolved(&model.plugged), picked.as_deref())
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
    let reported = reported(model, project, spec);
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
            let block = block_of(model, block, selecting, None)?;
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
    let focused = focused_button(model);
    Page {
        main,
        left: sidebar(model, spec.left.as_ref(), &reported.left, LEFT, None),
        right: sidebar(
            model,
            spec.right.as_ref(),
            &reported.right,
            RIGHT,
            focused.as_ref(),
        ),
    }
}

/// What the connector last reported about `project` on its page `spec`;
/// nothing yet, an empty page.
fn reported(model: &Model, project: &ProjectId, spec: &page::PageSpec) -> page::PageContent {
    model
        .world
        .page(&Subject::Project(project.clone()), &spec.id)
        .cloned()
        .unwrap_or_default()
}

/// The buttons on the right of the connector's tab that is up, by
/// action, in order: those its page always shows, then those reported,
/// leaving out actions not plugged. They take focus when there are any.
pub(crate) fn buttons(model: &Model) -> Vec<ActionId> {
    let Some(project) = model.project_in_play() else {
        return Vec::new();
    };
    let Some((pages, current)) = super::pages(model) else {
        return Vec::new();
    };
    let Some(spec) = pages.get(current) else {
        return Vec::new();
    };
    let Some(declared) = &spec.right else {
        return Vec::new();
    };
    let reported = reported(model, &project, spec);
    declared
        .blocks
        .iter()
        .chain(&reported.right)
        .filter_map(|block| match block {
            page::Block::Actions { actions, .. } => Some(actions),
            _ => None,
        })
        .flatten()
        .filter(|id| !super::actions_named(&model.registry, std::slice::from_ref(id)).is_empty())
        .cloned()
        .collect()
}

/// The button with focus, while the buttons have it: the one selected,
/// or else the primary one, or else the first.
pub(crate) fn focused_button(model: &Model) -> Option<ActionId> {
    if model.focus() != Panel::Buttons {
        return None;
    }
    let shown = buttons(model);
    let primary = || {
        shown
            .iter()
            .find(|id| model.registry.entry(id).is_some_and(|e| e.primary))
    };
    model
        .selected_button
        .as_ref()
        .filter(|id| shown.contains(id))
        .or_else(primary)
        .or(shown.first())
        .cloned()
}

/// A connector's sidebar, if its page declares one: what it always
/// shows, then what was `reported` for it, with the button `focused`
/// marked; `None` when that comes to nothing.
fn sidebar(
    model: &Model,
    declared: Option<&page::Sidebar>,
    reported: &[page::Block],
    side: Side,
    focused: Option<&ActionId>,
) -> Option<Sidebar> {
    let blocks: Vec<Block> = declared?
        .blocks
        .iter()
        .chain(reported)
        .filter_map(|block| block_of(model, block, false, focused))
        .collect();
    (!blocks.is_empty()).then_some(Sidebar { side, blocks })
}

/// The actions named `ids` as buttons, the one `focused` marked; those
/// not plugged are left out. The first primary one is the only one
/// drawn as primary.
pub(crate) fn buttons_of(
    model: &Model,
    ids: &[ActionId],
    focused: Option<&ActionId>,
) -> Vec<Button> {
    let registry = &model.registry;
    let mut primary_taken = false;
    ids.iter()
        .filter_map(|id| {
            let entry = registry.entry(id)?;
            let key = super::actions_named(registry, std::slice::from_ref(id))
                .pop()?
                .key;
            let primary = entry.primary && !primary_taken;
            primary_taken |= primary;
            Some(Button {
                label: capitalized(&entry.summary),
                key: Some(key),
                icon: entry.icon.map(|icon| model.theme.icons.action(icon)),
                primary,
                focused: focused == Some(id),
            })
        })
        .collect()
}

/// `text` with a capital first letter, as a button's label: `re-run CI`
/// reads `Re-run CI`.
fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// A connector's `block` as the page draws it; `None` when it has
/// nothing to show, such as actions none of which are plugged. A table
/// shows the selection when `selecting`; actions are buttons, the one
/// `focused` marked.
fn block_of(
    model: &Model,
    block: &page::Block,
    selecting: bool,
    focused: Option<&ActionId>,
) -> Option<Block> {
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
            let buttons = buttons_of(model, actions, focused);
            if buttons.is_empty() {
                return None;
            }
            titled(Block::new(Body::Buttons(buttons)), title)
        }
        page::Block::List { .. } | page::Block::Pairs { .. } => return None,
    };
    Some(shown)
}

/// The project's settings: each one's value, where it comes from (the
/// default, every project's, this project's, or a flag), and when a
/// change is seen; the selected one explained on the right.
fn settings(model: &Model, project: &ProjectId) -> Page {
    let rows = Key::ALL
        .iter()
        .map(|key| {
            let resolved = model.settings.get(Some(project), *key);
            let value = resolved
                .value
                .map_or_else(|| key.unset().to_string(), |v| v.to_string());
            let from = match resolved.source {
                Source::Default => Value::Status {
                    tone: Tone::Quiet,
                    text: "default".into(),
                },
                Source::Flag => Value::Status {
                    tone: Tone::Busy,
                    text: "flag".into(),
                },
                source => Value::Text(source.to_string()),
            };
            vec![
                Value::Text(key.label().into()),
                Value::Text(value),
                from,
                Value::Text(applies(*key).into()),
            ]
        })
        .collect();
    // One line, above the table, which fills what is left.
    let note = "enter edits · this project's > every project's > default; a flag wins this run";
    let main = vec![
        Block::new(Body::Note {
            text: note.into(),
            style: model.theme.text_subtle.into(),
        }),
        Block::new(Body::Table {
            columns: ["setting", "value", "from", "seen"]
                .map(String::from)
                .to_vec(),
            rows,
            selected: model.selected_row,
            focused: model.focus() == Panel::Feed,
        }),
    ];
    let selected = model
        .selected_row
        .and_then(|row| Key::ALL.get(row).copied());
    let right = selected.map(|key| {
        let reach = match key.reach() {
            Reach::Project => "this project",
            Reach::Global => "every project",
            Reach::Both => "every project, or this one",
        };
        let row = |label: &str, value: &str| StateRow {
            label: label.into(),
            value: StateValue::Text(value.into()),
        };
        Sidebar {
            side: RIGHT,
            blocks: vec![
                Block::new(Body::Fields(vec![
                    row("what", key.help()),
                    row("in files", key.name()),
                    row("set for", reach),
                    row("seen", applies(key)),
                ]))
                .titled(key.label()),
            ],
        }
    });
    Page {
        main,
        left: None,
        right,
    }
}

/// When a change to `key` is seen, in a word or two.
fn applies(key: Key) -> &'static str {
    match key.applies() {
        Applies::Now => "now",
        Applies::OnRestart => "on restart",
        Applies::NotYet => "not used yet",
    }
}

/// A view across projects, or a direct room: its members, its feed, and
/// its state with the connectors' actions, the selection's details under
/// them when they show there.
pub(crate) fn view(model: &Model, room: &Room) -> Page {
    let title = super::room_title(&model.world, room, &model.me);
    let state = super::room_state(&model.world, room, &model.me, &model.signals);
    let actions = super::actions(&model.registry);
    let mut right = vec![Block::new(Body::State(state)).titled("State")];
    if !actions.is_empty() {
        right.push(Block::new(Body::Pairs(actions)).titled("Actions"));
    }
    let page = Page {
        main: vec![feed(model, room, &title)],
        left: Some(Sidebar {
            side: LEFT,
            blocks: vec![members(model, room)],
        }),
        right: Some(Sidebar {
            side: RIGHT,
            blocks: right,
        }),
    };
    inspected(model, page)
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
