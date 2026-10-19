//! The lobby: the projects and rooms, and a feed of what belongs to no
//! room.

use gc_ui::feed::Feed;
use gc_ui::hosts::{HostList, HostRow};
use gc_ui::navigator::Navigator;
use gc_ui::pairs::Pairs;
use gc_ui::section::Section;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Margin, Rect};

use crate::model::Model;
use crate::nav::Panel;
use crate::page::{self, Region, SINGLE_BELOW, Side};
use crate::present;

/// The navigator, on the left.
const NAVIGATOR: Side = Side {
    width: 26,
    from: SINGLE_BELOW,
};

/// The wordmark with the hosts, on the right: the wordmark is 29
/// columns, plus margin.
const WORDMARK: Side = Side {
    width: 31,
    from: 100,
};

/// Draws the lobby into `area`: the navigator, the feed, and the
/// wordmark with the hosts, placed as pages are.
pub(crate) fn render(model: &Model, frame: &mut Frame, area: Rect) {
    let focus = if model.focus() == Panel::Navigator {
        Region::Left
    } else {
        Region::Main
    };
    let inner = area.inner(Margin::new(1, 1));
    let placed = page::place(inner, Some(NAVIGATOR), Some(WORDMARK), focus);
    if let Some(rooms) = placed.left {
        render_rooms(model, frame, rooms);
    }
    if let Some(feed) = placed.main {
        render_feed(model, frame, feed);
    }
    if let Some(sidebar) = placed.right {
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

/// The wordmark, the machines with their agents, the plugged connectors
/// and what they let you do; sections that don't fit are left out from
/// the bottom.
fn render_sidebar(model: &Model, frame: &mut Frame, area: Rect) {
    let theme = &model.theme;
    let hosts = present::hosts(&model.world);
    let connectors = present::connectors(&model.plugged);
    let actions = present::actions(&model.registry);
    let height = |n: usize| u16::try_from(n).unwrap_or(u16::MAX);
    let [logo, rest] = Layout::vertical([
        Constraint::Length(model.logo.size().height),
        Constraint::Fill(1),
    ])
    .areas(area);
    frame.render_widget(&model.logo, logo);
    let mut below = rest;
    let hosts_height = hosts.iter().map(HostRow::height).sum();
    if let Some(list) = section(frame, &mut below, "Hosts", hosts_height, theme) {
        frame.render_widget(HostList::new(&hosts, theme), list);
    }
    if !connectors.is_empty()
        && let Some(list) = section(
            frame,
            &mut below,
            "Connectors",
            height(connectors.len()),
            theme,
        )
    {
        frame.render_widget(Pairs::new(&connectors, theme), list);
    }
    if !actions.is_empty()
        && let Some(list) = section(frame, &mut below, "Actions", height(actions.len()), theme)
    {
        frame.render_widget(Pairs::new(&actions, theme), list);
    }
}

/// Takes a titled section of `rows` lines off the top of `area`, after a
/// blank line, and returns where its body goes; `None` if it doesn't fit.
fn section(
    frame: &mut Frame,
    area: &mut Rect,
    title: &str,
    rows: u16,
    theme: &gc_ui::Theme,
) -> Option<Rect> {
    if area.height < rows + 2 {
        return None;
    }
    let [_, heading, body, rest] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(rows),
        Constraint::Fill(1),
    ])
    .areas(*area);
    frame.render_widget(Section::new(title, theme), heading);
    *area = rest;
    Some(body)
}
