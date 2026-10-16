//! The lobby: the projects and rooms, and every message merged into one
//! feed.

use gc_ui::feed::Feed;
use gc_ui::hosts::HostList;
use gc_ui::projects::ProjectList;
use gc_ui::rooms::RoomList;
use gc_ui::section::Section;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};

use crate::model::Model;
use crate::present;

/// Width of the projects and rooms column.
const ROOMS_WIDTH: u16 = 26;
/// Width of the right bar; the wordmark is 29 columns, plus margin.
const SIDEBAR_WIDTH: u16 = 31;
/// Below this width the right bar goes.
const SIDEBAR_MIN_SCREEN: u16 = 100;
/// Below this width the projects and rooms column goes too.
const ROOMS_MIN_SCREEN: u16 = 80;

/// Where each part of the lobby goes. Columns that don't fit are `None`,
/// and the feed takes their space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LobbyRegions {
    pub(crate) rooms: Option<Rect>,
    pub(crate) feed: Rect,
    pub(crate) sidebar: Option<Rect>,
}

impl LobbyRegions {
    /// Lays the lobby out in `area`, with Crush's margins: one cell around
    /// and two columns between columns.
    pub(crate) fn new(area: Rect) -> Self {
        let rooms = area.width >= ROOMS_MIN_SCREEN;
        let sidebar = area.width >= SIDEBAR_MIN_SCREEN;
        let columns = [
            rooms.then_some(Constraint::Length(ROOMS_WIDTH)),
            Some(Constraint::Fill(1)),
            sidebar.then_some(Constraint::Length(SIDEBAR_WIDTH)),
        ];
        let rects = Layout::horizontal(columns.into_iter().flatten())
            .margin(1)
            .spacing(2)
            .split(area);
        let mut rects = rects.iter().copied();
        Self {
            rooms: rooms.then(|| rects.next()).flatten(),
            feed: rects.next().unwrap_or_default(),
            sidebar: sidebar.then(|| rects.next()).flatten(),
        }
    }
}

/// Draws the lobby into `area`.
pub(crate) fn render(model: &Model, frame: &mut Frame, area: Rect) {
    let regions = LobbyRegions::new(area);
    if let Some(rooms) = regions.rooms {
        render_rooms(model, frame, rooms);
    }
    render_feed(model, frame, regions.feed);
    if let Some(sidebar) = regions.sidebar {
        render_sidebar(model, frame, sidebar);
    }
}

/// Projects as cards, then the views across them, then direct rooms.
fn render_rooms(model: &Model, frame: &mut Frame, area: Rect) {
    let theme = &model.theme;
    let projects = present::projects(&model.world, &model.me);
    let views = present::views(&model.world, &model.me);
    let directs = present::directs(&model.world, &model.me);
    let cards = ProjectList::new(&projects, theme);
    let [
        projects_title,
        projects_list,
        _,
        views_title,
        views_list,
        _,
        directs_title,
        directs_list,
    ] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(cards.height()),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(views.len() as u16),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .areas(area);
    frame.render_widget(Section::new("Projects", theme), projects_title);
    frame.render_widget(cards, projects_list);
    frame.render_widget(Section::new("Rooms", theme), views_title);
    frame.render_widget(RoomList::new(&views, theme), views_list);
    if !directs.is_empty() {
        frame.render_widget(Section::new("Direct", theme), directs_title);
        frame.render_widget(RoomList::new(&directs, theme), directs_list);
    }
}

fn render_feed(model: &Model, frame: &mut Frame, area: Rect) {
    let theme = &model.theme;
    let rows = present::lobby_feed(&model.world, &model.me, model.now);
    let [title, feed] = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    frame.render_widget(Section::new("Lobby", theme), title);
    frame.render_widget(Feed::new(&rows, theme), feed);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_screens_drop_the_side_columns() {
        let at = |width| LobbyRegions::new(Rect::new(0, 0, width, 30));
        let wide = at(160);
        assert!(wide.rooms.is_some() && wide.sidebar.is_some());
        assert_eq!(wide.rooms.unwrap().width, ROOMS_WIDTH);

        let medium = at(90);
        assert!(medium.rooms.is_some() && medium.sidebar.is_none());

        let narrow = at(70);
        assert!(narrow.rooms.is_none() && narrow.sidebar.is_none());
        assert_eq!(
            narrow.feed.width, 68,
            "the feed takes everything inside the margins"
        );
    }
}
