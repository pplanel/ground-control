//! The lobby: the projects and rooms, and every message merged into one
//! feed.

use gc_ui::feed::Feed;
use gc_ui::hosts::HostList;
use gc_ui::navigator::Navigator;
use gc_ui::section::Section;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};

use crate::columns::Columns;
use crate::model::Model;
use crate::nav::Panel;
use crate::present;

/// The navigator, the feed, and the wordmark with the hosts; the wordmark
/// is 29 columns, plus margin.
const COLUMNS: Columns = Columns {
    side: 26,
    extra: 31,
    extra_from: 100,
};

/// Draws the lobby into `area`.
pub(crate) fn render(model: &Model, frame: &mut Frame, area: Rect) {
    let placed = COLUMNS.place(area, model.focus() == Panel::Navigator);
    if let Some(rooms) = placed.side {
        render_rooms(model, frame, rooms);
    }
    if let Some(feed) = placed.main {
        render_feed(model, frame, feed);
    }
    if let Some(sidebar) = placed.extra {
        render_sidebar(model, frame, sidebar);
    }
}

/// Projects as cards, then the views across them, then direct rooms, as
/// one list that scrolls to keep the selection in view.
fn render_rooms(model: &Model, frame: &mut Frame, area: Rect) {
    let sections = present::navigator(&model.world, &model.me, &model.signals);
    let selected = model.selected_room.as_ref().and_then(|room| {
        present::room_order(&model.world, &model.me)
            .iter()
            .position(|r| r == room)
    });
    let navigator = Navigator::new(&sections, &model.theme)
        .selected(selected)
        .focused(model.focus() == Panel::Navigator);
    frame.render_widget(navigator, area);
}

fn render_feed(model: &Model, frame: &mut Frame, area: Rect) {
    let theme = &model.theme;
    let rows = present::lobby_feed(&model.world, &model.me, model.now);
    let selected = model.selected_message.as_ref().and_then(|id| {
        present::message_order(&model.world, None)
            .iter()
            .position(|m| m == id)
    });
    let [title, feed] = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    frame.render_widget(Section::new("Lobby", theme), title);
    frame.render_widget(
        Feed::new(&rows, theme)
            .selected(selected)
            .focused(model.focus() == Panel::Feed),
        feed,
    );
}

/// The wordmark and the machines.
fn render_sidebar(model: &Model, frame: &mut Frame, area: Rect) {
    let theme = &model.theme;
    let hosts = present::hosts(&model.world);
    let [logo, _, hosts_title, hosts_list] = Layout::vertical([
        Constraint::Length(model.logo.size().height),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(hosts.len() as u16),
    ])
    .areas(area);
    frame.render_widget(&model.logo, logo);
    frame.render_widget(Section::new("Hosts", theme), hosts_title);
    frame.render_widget(HostList::new(&hosts, theme), hosts_list);
}
