//! A room. A project's is its control room: a header saying what and
//! where it is, and tabs under it (its overview, its agents, a tab per
//! connector, its settings). Views across projects and direct rooms are
//! their members, the messages their query selects, and their state.
//!
//! The header and the tab bar are the room's shell and stay put; under
//! them, each tab only gives its [`Page`](crate::page::Page), which is
//! laid out and drawn the same way for all of them.

use gc_domain::id::ProjectId;
use gc_domain::room::Room;
use gc_ui::header::Header;
use gc_ui::tabs::TabBar;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Margin, Rect};

use crate::model::Model;
use crate::nav::Panel;
use crate::page::{self, Region};
use crate::present;

/// Draws `room` into `area`.
pub(crate) fn render(model: &Model, room: &Room, frame: &mut Frame, area: Rect) {
    match room {
        Room::Project(project) => render_project(model, project, frame, area),
        Room::Alerts | Room::Direct(_) | Room::Group(_) => {
            let shown = present::pages::view(model, room);
            let inner = area.inner(Margin::new(1, 1));
            page::render(&shown, focus(model), &model.theme, frame, inner);
        }
    }
}

/// A project's header, its tabs (with the open one's pages under it when
/// it has several), and the page of the tab that is up.
fn render_project(model: &Model, project: &ProjectId, frame: &mut Frame, area: Rect) {
    let theme = &model.theme;
    let inner = area.inner(Margin::new(1, 1));
    let (labels, current) = present::project_tabs(model);
    let (pages, page) = model.tab_pages();
    let tabs = TabBar::new(&labels, current, theme).pages(&pages, page);
    // The rule under the tabs sets the page off; a row of pages wants a
    // blank line after it too.
    let gap = u16::from(tabs.height() > 2);
    let [header, _, bar, _, body] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(tabs.height()),
        Constraint::Length(gap),
        Constraint::Fill(1),
    ])
    .areas(inner);
    let mut shown = present::header(model, project);
    shown.trail = present::trail(model);
    frame.render_widget(Header::new(&shown, theme), header);
    frame.render_widget(tabs, bar);
    let shown = present::pages::project(model, project);
    page::render(&shown, focus(model), theme, frame, body);
}

/// The region of a room's page that has focus: its members are on the
/// left, a connector's buttons on the right.
fn focus(model: &Model) -> Region {
    match model.focus() {
        Panel::Navigator | Panel::Members => Region::Left,
        Panel::Feed => Region::Main,
        Panel::Buttons => Region::Right,
    }
}
