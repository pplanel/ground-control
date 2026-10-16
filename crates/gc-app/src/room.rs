//! A room: its members, the messages its query selects, and its state.

use gc_domain::room::Room;
use gc_ui::feed::Feed;
use gc_ui::members::MemberList;
use gc_ui::pairs::Pairs;
use gc_ui::section::Section;
use gc_ui::state::StatePanel;
use gc_ui::table::DataTable;
use gc_ui::tabs::TabBar;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};

use crate::columns::Columns;
use crate::lobby;
use crate::model::Model;
use crate::nav::Panel;
use crate::present;

/// The members, the feed, and the room's state.
const COLUMNS: Columns = Columns {
    side: 24,
    extra: 28,
    extra_from: 100,
};

/// Draws `room` into `area`.
pub(crate) fn render(model: &Model, room: &Room, frame: &mut Frame, area: Rect) {
    let theme = &model.theme;
    let placed = COLUMNS.place(area, model.focus() == Panel::Members);

    if let Some(area) = placed.side {
        let rows = present::room_members(&model.world, room, &model.me);
        let selected = model.selected_member.as_ref().and_then(|id| {
            present::member_order(&model.world, room, &model.me)
                .iter()
                .position(|m| m == id)
        });
        let [title, list] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
        frame.render_widget(Section::new("Members", theme), title);
        let members = MemberList::new(&rows, theme)
            .selected(selected)
            .focused(model.focus() == Panel::Members);
        frame.render_widget(members, list);
    }

    if let Some(area) = placed.main {
        render_feed(model, room, frame, area);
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

/// The room's feed under its title.
fn render_feed(model: &Model, room: &Room, frame: &mut Frame, area: Rect) {
    let theme = &model.theme;
    let title = present::room_title(&model.world, room, &model.me);
    let tabs = model.tabs_of(room);
    let [heading, bar, body] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(if tabs.is_empty() { 0 } else { 2 }),
        Constraint::Fill(1),
    ])
    .areas(area);
    frame.render_widget(Section::new(&title, theme), heading);
    let focused = model.focus() == Panel::Feed;

    if !tabs.is_empty() {
        let labels: Vec<String> = std::iter::once("Chat".to_string())
            .chain(tabs.iter().map(|t| t.label.clone()))
            .collect();
        let current = model
            .tab
            .as_ref()
            .and_then(|tab| tabs.iter().position(|t| t.id == *tab))
            .map_or(0, |i| i + 1);
        frame.render_widget(TabBar::new(&labels, current, theme), bar);
    }

    let open_tab = model
        .tab
        .as_ref()
        .and_then(|tab| tabs.iter().find(|t| t.id == *tab));
    if let Some(tab) = open_tab {
        let rows = present::tab_rows(model);
        frame.render_widget(
            DataTable::new(&tab.columns, rows, theme)
                .selected(model.selected_row)
                .focused(focused),
            body,
        );
        return;
    }

    let rows = present::room_feed(&model.world, &model.me, model.now, room);
    let selected = model.selected_message.as_ref().and_then(|id| {
        present::message_order(&model.world, Some(room))
            .iter()
            .position(|m| m == id)
    });
    frame.render_widget(
        Feed::new(&rows, theme).selected(selected).focused(focused),
        body,
    );
}
