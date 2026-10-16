//! A room: its members, the messages its query selects, and its state.

use gc_domain::room::Room;
use gc_ui::feed::Feed;
use gc_ui::members::MemberList;
use gc_ui::section::Section;
use gc_ui::state::StatePanel;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};

use crate::model::Model;
use crate::nav::Panel;
use crate::present;

/// Width of the members column.
const MEMBERS_WIDTH: u16 = 24;
/// Width of the state column.
const STATE_WIDTH: u16 = 28;
/// Below this width the state column goes.
const STATE_MIN_SCREEN: u16 = 100;
/// Below this width the members column goes too.
const MEMBERS_MIN_SCREEN: u16 = 80;

/// Where each part of a room goes. Columns that don't fit are `None`, and
/// the feed takes their space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RoomRegions {
    pub(crate) members: Option<Rect>,
    pub(crate) feed: Rect,
    pub(crate) state: Option<Rect>,
}

impl RoomRegions {
    /// Lays a room out in `area`, with the same margins as the lobby.
    pub(crate) fn new(area: Rect) -> Self {
        let members = area.width >= MEMBERS_MIN_SCREEN;
        let state = area.width >= STATE_MIN_SCREEN;
        let columns = [
            members.then_some(Constraint::Length(MEMBERS_WIDTH)),
            Some(Constraint::Fill(1)),
            state.then_some(Constraint::Length(STATE_WIDTH)),
        ];
        let rects = Layout::horizontal(columns.into_iter().flatten())
            .margin(1)
            .spacing(2)
            .split(area);
        let mut rects = rects.iter().copied();
        Self {
            members: members.then(|| rects.next()).flatten(),
            feed: rects.next().unwrap_or_default(),
            state: state.then(|| rects.next()).flatten(),
        }
    }
}

/// Draws `room` into `area`.
pub(crate) fn render(model: &Model, room: &Room, frame: &mut Frame, area: Rect) {
    let theme = &model.theme;
    let regions = RoomRegions::new(area);

    if let Some(area) = regions.members {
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

    let rows = present::room_feed(&model.world, &model.me, model.now, room);
    let selected = model.selected_message.as_ref().and_then(|id| {
        present::message_order(&model.world, Some(room))
            .iter()
            .position(|m| m == id)
    });
    let title = present::room_title(&model.world, room, &model.me);
    let [heading, feed] =
        Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(regions.feed);
    frame.render_widget(Section::new(&title, theme), heading);
    frame.render_widget(
        Feed::new(&rows, theme)
            .selected(selected)
            .focused(model.focus() == Panel::Feed),
        feed,
    );

    if let Some(area) = regions.state {
        let rows = present::room_state(&model.world, room, &model.me);
        let [title, panel] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
        frame.render_widget(Section::new("State", theme), title);
        frame.render_widget(StatePanel::new(&rows, theme), panel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_screens_drop_the_side_columns() {
        let at = |width| RoomRegions::new(Rect::new(0, 0, width, 30));
        let wide = at(140);
        assert!(wide.members.is_some() && wide.state.is_some());
        let medium = at(90);
        assert!(medium.members.is_some() && medium.state.is_none());
        let narrow = at(70);
        assert!(narrow.members.is_none() && narrow.state.is_none());
    }
}
