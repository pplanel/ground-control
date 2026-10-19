//! A room. A project's is its control room: a header saying what and
//! where it is, and tabs under it (its overview, its agents, a tab per
//! connector, its settings). Views across projects and direct rooms are
//! their members, the messages their query selects, and their state.

use gc_domain::id::ProjectId;
use gc_domain::room::Room;
use gc_ui::feed::Feed;
use gc_ui::header::Header;
use gc_ui::members::MemberList;
use gc_ui::needs::NeedsList;
use gc_ui::pairs::Pairs;
use gc_ui::section::Section;
use gc_ui::state::StatePanel;
use gc_ui::table::DataTable;
use gc_ui::tabs::TabBar;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::text::Line;

use crate::columns::Columns;
use crate::lobby;
use crate::model::{Model, ProjectTab};
use crate::nav::Panel;
use crate::present;

/// The members, the feed, and the room's state.
const COLUMNS: Columns = Columns {
    side: 24,
    extra: 28,
    extra_from: 100,
};

/// A project's Agents tab: its members beside its feed, and nothing on
/// the right.
const AGENTS: Columns = Columns {
    side: 24,
    extra: 0,
    extra_from: u16::MAX,
};

/// Below this width a connector's tab leaves its actions out.
const ACTIONS_FROM: u16 = 100;

/// How wide a connector's actions are.
const ACTIONS_WIDTH: u16 = 28;

/// Draws `room` into `area`.
pub(crate) fn render(model: &Model, room: &Room, frame: &mut Frame, area: Rect) {
    match room {
        Room::Project(project) => render_project(model, project, frame, area),
        Room::Alerts | Room::Direct(_) => render_view(model, room, frame, area),
    }
}

/// A project's header, its tabs, and the tab that is up.
fn render_project(model: &Model, project: &ProjectId, frame: &mut Frame, area: Rect) {
    let theme = &model.theme;
    let inner = area.inner(Margin::new(1, 1));
    let [header, _, bar, _, body] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .areas(inner);
    let shown = present::header(&model.world, project, model.home.as_deref());
    frame.render_widget(Header::new(&shown, theme), header);
    let (labels, current) = present::project_tabs(model);
    frame.render_widget(TabBar::new(&labels, current, theme), bar);

    let room = Room::Project(project.clone());
    match model.project_tab().cloned().unwrap_or_default() {
        ProjectTab::Overview => render_overview(model, &room, frame, body),
        ProjectTab::Agents => render_agents(model, &room, frame, body),
        ProjectTab::Connector(_) => render_connector(model, frame, body),
        ProjectTab::Settings => frame.render_widget(
            Line::styled(
                "Nothing to set here yet: the project's settings come soon.",
                theme.text_subtle,
            ),
            body,
        ),
    }
}

/// The project at a glance, the full width: its state, who is working,
/// and what waits for you.
fn render_overview(model: &Model, room: &Room, frame: &mut Frame, area: Rect) {
    let theme = &model.theme;
    let height = |n: usize| u16::try_from(n).unwrap_or(u16::MAX);
    let state = present::room_state(&model.world, room, &model.me, &model.signals);
    let working = present::working(&model.world, room, &model.me);
    let needs = present::needs(&model.world, &model.me, model.now, room);
    let [title, panel, mut rest] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(height(state.len())),
        Constraint::Fill(1),
    ])
    .areas(area);
    frame.render_widget(Section::new("State", theme), title);
    frame.render_widget(StatePanel::new(&state, theme), panel);
    if !working.is_empty()
        && let Some(list) = lobby::section(
            frame,
            &mut rest,
            "Working",
            height(working.len() * 2),
            theme,
        )
    {
        frame.render_widget(MemberList::new(&working, theme), list);
    }
    // What waits for you takes what is left.
    let left = rest.height.saturating_sub(2);
    if left > 0
        && let Some(list) = lobby::section(frame, &mut rest, "Needs you", left, theme)
    {
        frame.render_widget(NeedsList::new(&needs, theme), list);
    }
}

/// The project's agents beside its chat.
fn render_agents(model: &Model, room: &Room, frame: &mut Frame, area: Rect) {
    let placed = AGENTS.place_flush(area, model.focus() == Panel::Members);
    if let Some(area) = placed.side {
        render_members(model, room, frame, area);
    }
    if let Some(area) = placed.main {
        render_feed(model, room, "Chat", frame, area);
    }
}

/// A connector's tab: its tables to choose from, the one shown, and the
/// connector's actions.
fn render_connector(model: &Model, frame: &mut Frame, area: Rect) {
    let theme = &model.theme;
    let Some((tables, current)) = present::tables(model) else {
        return;
    };
    let Some(table) = tables.get(current) else {
        return;
    };
    let actions = model
        .plug_of(&table.id)
        .map(|plug| present::actions_of(&model.registry, &plug.name))
        .unwrap_or_default();
    let beside = !actions.is_empty() && area.width >= ACTIONS_FROM;
    let [main, extra] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(if beside { ACTIONS_WIDTH } else { 0 }),
    ])
    .spacing(if beside { 2 } else { 0 })
    .areas(area);

    {
        // A connector with one table needs no bar to choose it.
        let bar_height = if tables.len() > 1 { 2 } else { 0 };
        let [bar, body] =
            Layout::vertical([Constraint::Length(bar_height), Constraint::Fill(1)]).areas(main);
        if tables.len() > 1 {
            let labels: Vec<String> = tables.iter().map(|t| t.label.clone()).collect();
            frame.render_widget(TabBar::new(&labels, current, theme), bar);
        }
        let rows = present::tab_rows(model);
        frame.render_widget(
            DataTable::new(&table.columns, rows, theme)
                .selected(model.selected_row)
                .focused(model.focus() == Panel::Feed),
            body,
        );
    }
    if beside {
        let height = u16::try_from(actions.len()).unwrap_or(u16::MAX);
        let [title, list, _] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(height),
            Constraint::Fill(1),
        ])
        .areas(extra);
        frame.render_widget(Section::new("Actions", theme), title);
        frame.render_widget(Pairs::new(&actions, theme), list);
    }
}

/// A view across projects, or a direct room: its members, its feed, and
/// its state.
fn render_view(model: &Model, room: &Room, frame: &mut Frame, area: Rect) {
    let theme = &model.theme;
    let placed = COLUMNS.place(area, model.focus() == Panel::Members);

    if let Some(area) = placed.side {
        render_members(model, room, frame, area);
    }

    if let Some(area) = placed.main {
        let title = present::room_title(&model.world, room, &model.me);
        render_feed(model, room, &title, frame, area);
    }

    if let Some(area) = placed.extra {
        let rows = present::room_state(&model.world, room, &model.me, &model.signals);
        let actions = present::actions(&model.registry);
        let state_height = u16::try_from(rows.len()).unwrap_or(u16::MAX);
        let [title, panel, mut rest] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(state_height),
            Constraint::Fill(1),
        ])
        .areas(area);
        frame.render_widget(Section::new("State", theme), title);
        frame.render_widget(StatePanel::new(&rows, theme), panel);
        let actions_height = u16::try_from(actions.len()).unwrap_or(u16::MAX);
        if !actions.is_empty()
            && let Some(list) = lobby::section(frame, &mut rest, "Actions", actions_height, theme)
        {
            frame.render_widget(Pairs::new(&actions, theme), list);
        }
    }
}

/// The room's members under their title, the selected one lit.
fn render_members(model: &Model, room: &Room, frame: &mut Frame, area: Rect) {
    let theme = &model.theme;
    let rows = present::room_members(&model.world, room, &model.me);
    let selected = model.selected_member.as_ref().and_then(|id| {
        present::member_order(&model.world, room, &model.me)
            .iter()
            .position(|m| m == id)
    });
    let [title, list] = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    frame.render_widget(Section::new("Members", theme), title);
    let members = MemberList::new(&rows, theme)
        .selected(selected)
        .focused(model.focus() == Panel::Members);
    frame.render_widget(members, list);
}

/// The room's feed under `title`.
fn render_feed(model: &Model, room: &Room, title: &str, frame: &mut Frame, area: Rect) {
    let theme = &model.theme;
    let [heading, body] =
        Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    frame.render_widget(Section::new(title, theme), heading);
    let rows = present::room_feed(&model.world, &model.me, model.now, room);
    let selected = model.selected_message.as_ref().and_then(|id| {
        present::message_order(&model.world, Some(room))
            .iter()
            .position(|m| m == id)
    });
    frame.render_widget(
        Feed::new(&rows, theme)
            .selected(selected)
            .focused(model.focus() == Panel::Feed),
        body,
    );
}
