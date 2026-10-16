//! Drawing the model; nothing here changes it.

use ratatui::Frame;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::Block;

use gc_ui::command_bar::{self, CommandBar};
use gc_ui::help::KeyHelp;
use gc_ui::hints::HintBar;

use crate::model::{Mode, Model, Screen, Status};
use crate::nav::sequence_label;
use crate::present;
use crate::{lobby, room};

/// Draws the whole screen for `model`.
pub fn view(model: &Model, frame: &mut Frame) {
    let theme = &model.theme;
    frame.render_widget(
        Block::new().style(Style::new().bg(theme.background)),
        frame.area(),
    );

    let [main, bar, bottom] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(command_bar::HEIGHT),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    match &model.screen {
        Screen::Room(room) => room::render(model, room, frame, main),
        Screen::Lobby if model.world.projects().next().is_some() => {
            lobby::render(model, frame, main)
        }
        Screen::Lobby => empty(model, frame, main),
    }
    render_bar(model, frame, bar);
    bottom_line(model, frame, bottom);
    if model.help {
        let rows = present::help(&model.registry);
        frame.render_widget(KeyHelp::new(&rows, theme), frame.area());
    }
}

/// Before any project is known: the wordmark and a note, centered.
fn empty(model: &Model, frame: &mut Frame, area: Rect) {
    let size = model.logo.size();
    let [column] = Layout::horizontal([Constraint::Length(size.width)])
        .flex(Flex::Center)
        .areas(area);
    let [logo, _gap, note] = Layout::vertical([
        Constraint::Length(size.height),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .flex(Flex::Center)
    .areas(column);
    frame.render_widget(&model.logo, logo);
    frame.render_widget(
        Line::styled("no rooms yet", model.theme.text_subtle).centered(),
        note,
    );
}

/// The bottom line: a sequence being typed, the last message, or the hints.
fn bottom_line(model: &Model, frame: &mut Frame, area: Rect) {
    let theme = &model.theme;
    let line = match &model.status {
        // vim's showcmd: the keys of a sequence typed so far.
        _ if !model.pending.is_empty() => {
            Line::styled(sequence_label(&model.pending), theme.text_strong).right_aligned()
        }
        Some(Status::Error(err)) => Line::styled(err.clone(), theme.error),
        Some(Status::Info(info)) => Line::styled(info.clone(), theme.text_subtle),
        None => {
            let hints = present::hints(&model.registry, &model.mode);
            frame.render_widget(HintBar::new(&hints, theme), area);
            return;
        }
    };
    frame.render_widget(line, area);
}

/// The command bar, titled with where text goes.
fn render_bar(model: &Model, frame: &mut Frame, area: Rect) {
    let context = match &model.screen {
        Screen::Lobby => "lobby".to_string(),
        Screen::Room(room) => present::room_title(&model.world, room, &model.me),
    };
    let bar =
        CommandBar::new(&model.bar, &context, &model.theme).focused(model.mode == Mode::Insert);
    frame.render_widget(bar, area);
}
