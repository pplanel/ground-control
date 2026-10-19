//! The only place the model changes.

use crokey::KeyCombination;
use gc_domain::action::{Context, Scope};
use std::collections::BTreeSet;

use gc_domain::form::FormSpec;
use gc_domain::id::{ActionId, MessageId, PageId, PermissionId};
use gc_domain::message::{About, Content, Decision, Message, PermissionRequest, PermissionState};
use gc_domain::room::Room;
use gc_domain::settings::{self, Applies, Edit, Key, Source};
use gc_domain::{Command, DomainEvent};
use jiff::Timestamp;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui_textarea::TextArea;

use crate::complete::{Step, accept, cancel, complete};
use crate::form::{self, OpenForm, Outcome};
use crate::inspector;
use crate::model::{Mode, Model, ProjectTab, Screen, Status};
use crate::nav::{Direction, Intent, Panel, Resolution, step};
use crate::present;
use crate::reader::{self, Reading};
use crate::registry::Run;
use crate::switcher::{self, Switcher};

/// Something that happened, for [`update`] to react to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Msg {
    /// A key was pressed.
    Key(KeyEvent),
    /// The terminal is this size now (sent once at start, then on resize).
    Resize {
        /// Columns.
        width: u16,
        /// Rows.
        height: u16,
    },
    /// Something happened in the world, reported by a backend.
    Domain(DomainEvent),
    /// The time is now this, for showing how long ago things happened.
    /// The runtime sends it every so often and before new events.
    Now(Timestamp),
    /// The last frame took this long to draw, for `/metrics`.
    Drawn(std::time::Duration),
    /// The terminal has focus again, such as when its tmux pane shows
    /// again: pictures it may have missed while out of sight are made
    /// again, to be sent again as the screen is drawn anew.
    FocusGained,
    /// Something went wrong with the settings' files, as said here: one
    /// couldn't be read, or an edit couldn't be saved (it still holds
    /// until Ground Control quits).
    SettingsProblem(String),
}

/// Work for the runtime, returned by [`update`] instead of done inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Leave the app.
    Quit,
    /// Focus went past the edge of the app in this direction; hand it to
    /// whatever is there, such as the neighbouring tmux pane.
    FocusPane(Direction),
    /// Hand this to the backend. What comes of it arrives later as
    /// [`Msg::Domain`] events.
    Send(Command),
    /// Keep this settings edit in its file; the model has it already.
    /// What goes wrong comes back as [`Msg::SettingsProblem`].
    Save(Edit),
}

/// Applies `msg` to `model` and returns what the runtime should do next.
///
/// ```
/// use gc_app::{Effect, Model, Msg, update};
/// use gc_domain::id::MemberId;
/// use gc_ui::Theme;
/// use ratatui::crossterm::event::{KeyCode, KeyEvent};
///
/// let now = "2026-10-16T12:00:00Z".parse().unwrap();
/// let mut model = Model::new(Theme::default(), "0.1.0", MemberId::new("pedro"), now);
/// let key = |c| Msg::Key(KeyEvent::from(KeyCode::Char(c)));
/// update(&mut model, key('/'));
/// update(&mut model, key('q'));
/// assert_eq!(update(&mut model, Msg::Key(KeyEvent::from(KeyCode::Enter))), vec![Effect::Quit]);
/// ```
pub fn update(model: &mut Model, msg: Msg) -> Vec<Effect> {
    let effects = step_model(model, msg);
    model.metrics.commands += effects
        .iter()
        .filter(|e| matches!(e, Effect::Send(_)))
        .count() as u64;
    effects
}

/// [`update`] before counting the commands it sends.
fn step_model(model: &mut Model, msg: Msg) -> Vec<Effect> {
    match msg {
        Msg::Key(key) if is_interrupt(key) => vec![Effect::Quit],
        Msg::Key(key) if model.form.is_some() => match form::key(&mut model.form, key) {
            Some(Outcome::Send(command)) => vec![Effect::Send(command)],
            Some(Outcome::Show(permission)) => {
                show_request(model, &permission);
                vec![]
            }
            Some(Outcome::Edit(edit)) => edit_settings(model, edit),
            None => vec![],
        },
        // Details whose selection has gone close.
        Msg::Key(_) if model.inspector.open.is_some() && inspector::over(model).is_none() => {
            model.inspector.open = None;
            step_model(model, msg)
        }
        Msg::Key(key) if model.inspector.open.is_some() => inspector::key(model, key)
            .map(Effect::Send)
            .into_iter()
            .collect(),
        Msg::Key(key) if model.reader.is_some() => {
            reader::key(model, key);
            vec![]
        }
        Msg::Key(key) if model.switcher.is_some() => {
            if let Some(room) = switcher::key(model, key) {
                open_room(model, room);
            }
            vec![]
        }
        Msg::Key(key) => match model.mode {
            Mode::Normal => normal(model, key),
            Mode::Insert => insert(model, key),
        },
        Msg::Resize { width, height } => {
            model.terminal = Rect::new(0, 0, width, height);
            vec![]
        }
        Msg::Drawn(took) => {
            model.metrics.frame(took);
            vec![]
        }
        Msg::SettingsProblem(why) => {
            model.status = Some(Status::Error(format!("settings: {why}")));
            vec![]
        }
        Msg::Domain(event) => {
            model.metrics.event(&event);
            if let DomainEvent::Asked(question) = &event {
                model.status = Some(Status::Info(format!(
                    "{} asks: {} · A to answer",
                    question.connector, question.title
                )));
            }
            let request = match &event {
                DomainEvent::Posted(Message {
                    content: Content::Permission(request),
                    ..
                }) if request.state == PermissionState::Pending => Some(request.clone()),
                _ => None,
            };
            let arrived = match &event {
                DomainEvent::Posted(message) => Some(message.clone()),
                _ => None,
            };
            let decided = match &event {
                DomainEvent::PermissionResolved { permission, .. }
                | DomainEvent::PermissionWithdrawn { permission } => Some(permission.clone()),
                _ => None,
            };
            if decided.is_some() && decided == model.asking {
                model.asking = None;
                model.status = None;
            }
            let projects = matches!(
                event,
                DomainEvent::ProjectUpserted { .. } | DomainEvent::Snapshot(_)
            );
            model.world.apply(event);
            if projects {
                model.pictures.sync(&model.world);
            }
            // What arrives in the open room is seen as it arrives.
            if let (Some(message), Screen::Room(room)) = (arrived, &model.screen)
                && room.matches(&message)
            {
                model.world.apply(DomainEvent::Read {
                    room: room.clone(),
                    member: model.me.clone(),
                    up_to: message.id,
                });
            }
            if let Some(request) = request {
                // An agent is stopped until someone answers: ask now,
                // unless that would take the keyboard from you.
                let busy = model.mode == Mode::Insert || model.overlay_open();
                if busy {
                    model.status = Some(Status::Info(format!(
                        "{} · A to answer",
                        permission_title(model, &request)
                    )));
                    model.asking = Some(request.id.clone());
                } else {
                    model.form = Some(permission_popup(model, &request));
                }
            }
            vec![]
        }
        Msg::Now(now) => {
            model.now = now;
            vec![]
        }
        Msg::FocusGained => {
            model.pictures.remake();
            vec![]
        }
    }
}

/// Ctrl-C always quits, whatever the mode.
fn is_interrupt(key: KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c')
}

/// Adds `key` to the pending sequence and acts once it resolves. When a
/// sequence goes nowhere (`g` then `j`), the last key is tried on its own,
/// as vim does.
fn normal(model: &mut Model, key: KeyEvent) -> Vec<Effect> {
    model.pending.push(KeyCombination::from(key));
    match model.registry.keymap().resolve(&model.pending) {
        Resolution::Action(action) => {
            model.pending.clear();
            run(model, &action, String::new(), Origin::Key)
        }
        Resolution::Pending => vec![],
        Resolution::Unbound => {
            let retry = model.pending.len() > 1;
            model.pending.clear();
            if retry { normal(model, key) } else { vec![] }
        }
    }
}

/// Runs `action`, from a key or a `/command` with `args`: the app's own
/// actions here, a connector's by sending it a command.
fn run(model: &mut Model, action: &ActionId, args: String, origin: Origin) -> Vec<Effect> {
    let Some(entry) = model.registry.entry(action) else {
        return vec![];
    };
    match entry.run.clone() {
        Run::Core(intent) => act(model, intent, origin),
        Run::Connector(scope, form) => invoke(model, action.clone(), scope, form, args),
        Run::Tab(page) => go_to_tab(model, page),
    }
}

/// Sends a connector's action with the context it runs in, or says what
/// it is missing.
fn invoke(
    model: &mut Model,
    action: ActionId,
    scope: Scope,
    form: Option<FormSpec>,
    args: String,
) -> Vec<Effect> {
    let project = model.project_in_play();
    if scope == Scope::Project && project.is_none() {
        model.status = Some(Status::Info(format!(
            "{action} needs a project: open its room or select it"
        )));
        return vec![];
    }
    // A member's action is for the agent selected in the members bar, and
    // only from there: never one reached from elsewhere.
    let member = (model.focus() == Panel::Members)
        .then(|| model.selected_member.clone())
        .flatten();
    if scope == Scope::Member && member.is_none() {
        model.status = Some(Status::Info(format!(
            "{action} acts on an agent: select it in the members bar"
        )));
        return vec![];
    }
    if let Some(form) = form {
        // Its fields start where the settings say, such as /claude new's
        // model.
        let form = model.settings.prefill(project.as_ref(), &action, form);
        // It asks first; Enter in the form sends it.
        let summary = model
            .registry
            .entry(&action)
            .map(|e| e.summary.clone())
            .unwrap_or_default();
        model.mode = Mode::Normal;
        model.close_overlays();
        model.form = Some(OpenForm::new(action, summary, form, project, args, member));
        return vec![];
    }
    vec![Effect::Send(Command::Invoke {
        action,
        context: Context {
            project,
            args,
            member,
            ..Context::default()
        },
    })]
}

/// "Liet asks to use Bash": who asks, and for what tool.
fn permission_title(model: &Model, request: &PermissionRequest) -> String {
    let who = model
        .world
        .member(&request.from)
        .map_or_else(|| request.from.to_string(), |m| m.name.clone());
    format!("{who} asks to use {}", request.tool)
}

/// The popup for `request`: Yes, No, or Details (who, where, and the
/// whole of what it asks).
fn permission_popup(model: &Model, request: &PermissionRequest) -> OpenForm {
    let who = model
        .world
        .member(&request.from)
        .map_or_else(|| request.from.to_string(), |m| m.name.clone());
    let room = model
        .world
        .all_messages()
        .find(|m| matches!(&m.content, Content::Permission(r) if r.id == request.id))
        .map(|m| present::label(&model.world, &m.about, &model.me))
        .unwrap_or_default();
    let what = format!("{} · in {room}", request.summary);
    OpenForm::permission(request, &who, &what)
}

/// Opens the room `permission`'s request was posted in (Alerts, for one
/// about a machine) with the request selected in the feed, to read it in
/// context and answer with a or d.
fn show_request(model: &mut Model, permission: &PermissionId) {
    let found = model.world.all_messages().find_map(|m| match &m.content {
        Content::Permission(r) if r.id == *permission => Some((m.id.clone(), m.about.clone())),
        _ => None,
    });
    let Some((message, about)) = found else {
        return;
    };
    let room = match about {
        About::Project(project) => Room::Project(project),
        About::Direct(direct) => Room::Direct(direct),
        About::Host(_) => Room::Alerts,
    };
    if model.screen != Screen::Room(room.clone()) {
        open_room(model, room);
    }
    model.project_tab = ProjectTab::Agents;
    model.focus = Panel::Feed;
    model.selected_message = Some(message);
}

/// Where an action was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// A key: it acts on what is selected.
    Key,
    /// A `/command`, typed on purpose: with nothing selected, it may act
    /// on the obvious target.
    Command,
}

/// The permission requests waiting in the feed on screen (the open room's,
/// or the lobby's own), oldest first, as message ids.
fn pending_here(model: &Model) -> Vec<MessageId> {
    let room = match &model.screen {
        Screen::Room(room) => Some(room.clone()),
        Screen::Lobby => None,
    };
    let pending: BTreeSet<MessageId> = model
        .world
        .pending(room.as_ref())
        .map(|(message, _)| message.id.clone())
        .collect();
    present::message_order(&model.world, room.as_ref())
        .into_iter()
        .filter(|id| pending.contains(id))
        .collect()
}

/// Decides a permission request: the one selected in the feed, or, from
/// a `/command` with none selected, the oldest waiting here. Keys never
/// pick for you, so a stray `a` can't approve what you haven't seen.
fn decide(model: &mut Model, decision: Decision, origin: Origin) -> Vec<Effect> {
    if !model.capabilities.agents {
        model.status = Some(Status::Info(
            "no agent connector plugged: nothing passes the decision on".into(),
        ));
        return vec![];
    }
    let pending = pending_here(model);
    let selected = model
        .selected_message
        .clone()
        .filter(|id| model.shows_feed() && model.focus() == Panel::Feed && pending.contains(id));
    let target = match origin {
        Origin::Key => selected,
        Origin::Command => selected.or_else(|| pending.first().cloned()),
    };
    let permission = target.and_then(|id| {
        model
            .world
            .all_messages()
            .find(|m| m.id == id)
            .and_then(|m| match &m.content {
                Content::Permission(request) => Some(request.id.clone()),
                _ => None,
            })
    });
    match permission {
        Some(permission) => vec![Effect::Send(Command::Resolve {
            permission,
            decision,
        })],
        None => {
            let why = if pending.is_empty() {
                "no requests waiting here"
            } else {
                "select a request first: ]p goes to the next one"
            };
            model.status = Some(Status::Info(why.into()));
            vec![]
        }
    }
}

/// Moves the feed's selection to the next (or previous) request waiting,
/// and the focus to the feed (in a project, on its Agents tab); from no
/// selection, the oldest (or newest).
fn jump_to_pending(model: &mut Model, forward: bool) {
    let pending = pending_here(model);
    if pending.is_empty() {
        model.status = Some(Status::Info("no requests waiting here".into()));
        return;
    }
    let room = match &model.screen {
        Screen::Room(room) => Some(room.clone()),
        Screen::Lobby => None,
    };
    let order = present::message_order(&model.world, room.as_ref());
    let position = |id: &MessageId| order.iter().position(|m| m == id);
    let here = model.selected_message.as_ref().and_then(position);
    let target = match (here, forward) {
        (None, true) => pending.first(),
        (None, false) => pending.last(),
        (Some(here), true) => pending
            .iter()
            .find(|id| position(id).is_some_and(|p| p > here))
            .or(pending.last()),
        (Some(here), false) => pending
            .iter()
            .rev()
            .find(|id| position(id).is_some_and(|p| p < here))
            .or(pending.first()),
    };
    model.selected_message = target.cloned();
    model.focus = Panel::Feed;
    // In a project, requests are read in its agents' feed.
    if model.project_tab().is_some() {
        model.project_tab = ProjectTab::Agents;
    }
}

/// Carries out one of the app's own actions.
fn act(model: &mut Model, intent: Intent, origin: Origin) -> Vec<Effect> {
    match intent {
        Intent::Quit => return vec![Effect::Quit],
        Intent::Approve => return decide(model, Decision::Approve, origin),
        Intent::Deny => return decide(model, Decision::Deny, origin),
        Intent::Metrics => {
            let open = !model.metrics_open;
            model.close_overlays();
            model.metrics_open = open;
        }
        Intent::Answer => {
            let question = model.world.questions().next().cloned();
            let request = model.world.pending(None).map(|(_, r)| r.clone()).next();
            let form = match (question, request) {
                (Some(question), _) => Some(OpenForm::question(&question)),
                (None, Some(request)) => Some(permission_popup(model, &request)),
                (None, None) => None,
            };
            match form {
                Some(form) => {
                    model.status = None;
                    model.mode = Mode::Normal;
                    model.close_overlays();
                    model.form = Some(form);
                }
                None => model.status = Some(Status::Info("nothing waiting for you".into())),
            }
        }
        Intent::Back if model.metrics_open => model.metrics_open = false,
        Intent::Switch => {
            model.status = None;
            model.mode = Mode::Normal;
            model.close_overlays();
            model.switcher = Some(Switcher::default());
        }
        Intent::NextTab => step_tab(model, true),
        Intent::PreviousTab => step_tab(model, false),
        Intent::NextTable => step_table(model, true),
        Intent::PreviousTable => step_table(model, false),
        Intent::NextButton => return step_button(model, true),
        Intent::PreviousButton => return step_button(model, false),
        Intent::NextPending => jump_to_pending(model, true),
        Intent::PreviousPending => jump_to_pending(model, false),
        Intent::Write => start_writing(model, ""),
        Intent::Command => start_writing(model, "/"),
        Intent::Focus(direction) => {
            let panels = model.panels();
            match panels.neighbour(panels.visible(model.focus), direction) {
                Some(panel) => model.focus = panel,
                None => return vec![Effect::FocusPane(direction)],
            }
        }
        Intent::Down | Intent::Up | Intent::Top | Intent::Bottom => move_selection(model, intent),
        Intent::Help => {
            let open = !model.help;
            model.close_overlays();
            model.help = open;
        }
        Intent::Back if model.help => model.help = false,
        Intent::Back if inspector::beside(model).is_some() => {
            inspector::dismiss(model);
        }
        Intent::Inspect => inspector::open(model),
        Intent::Back => {
            if let Screen::Room(room) = std::mem::take(&mut model.screen) {
                // Back where you came from, with the room still selected.
                model.selected_room = Some(room);
                model.focus = Panel::Navigator;
                model.selected_message = None;
            }
        }
        Intent::Open => match (model.focus(), model.selected_room.clone()) {
            (Panel::Navigator, Some(room)) if model.screen == Screen::Lobby => {
                open_room(model, room);
            }
            (Panel::Members, _) => inspector::open(model),
            (Panel::Feed, _) if model.page().is_some() => inspector::open(model),
            (Panel::Feed, _) if model.project_tab() == Some(&ProjectTab::Settings) => {
                edit_setting(model);
            }
            (Panel::Feed, _) if model.shows_feed() => read_selected(model),
            (Panel::Buttons, _) => return press_button(model),
            _ => {}
        },
    }
    vec![]
}

/// Moves focus to the next (or previous) button, wrapping around, while
/// the buttons have focus; elsewhere Tab does nothing.
fn step_button(model: &mut Model, forward: bool) -> Vec<Effect> {
    if model.focus() != Panel::Buttons {
        return vec![];
    }
    let buttons = present::pages::buttons(model);
    let Some(here) = present::pages::focused_button(model) else {
        return vec![];
    };
    let at = buttons.iter().position(|b| *b == here).unwrap_or(0);
    let next = if forward {
        (at + 1) % buttons.len()
    } else {
        (at + buttons.len() - 1) % buttons.len()
    };
    model.selected_button = Some(buttons[next].clone());
    vec![]
}

/// Runs the action of the button with focus, as its key would.
fn press_button(model: &mut Model) -> Vec<Effect> {
    match present::pages::focused_button(model) {
        Some(action) => run(model, &action, String::new(), Origin::Key),
        None => vec![],
    }
}

/// Opens the form editing the setting selected in the open project's
/// Settings tab; with none selected, says how to pick one.
fn edit_setting(model: &mut Model) {
    let (Some(project), Some(key)) = (
        model.project_in_play(),
        model
            .selected_row
            .and_then(|row| Key::ALL.get(row).copied()),
    ) else {
        model.status = Some(Status::Info("select a setting first: j and k move".into()));
        return;
    };
    let form = OpenForm::setting(&project, key, &model.settings);
    model.close_overlays();
    model.form = Some(form);
}

/// Makes `edit` to the settings and asks the runtime to keep it, saying
/// on the bottom line what came of it: when it is seen, and whether a
/// flag still wins over it.
fn edit_settings(model: &mut Model, edit: Edit) -> Vec<Effect> {
    let key = edit.key();
    let project = match edit.scope() {
        settings::Scope::Project(project) => Some(project.clone()),
        settings::Scope::Global => model.project_in_play(),
    };
    if let Err(why) = model.settings.apply(edit.clone()) {
        model.status = Some(Status::Error(why));
        return vec![];
    }
    let done = match &edit {
        Edit::Set {
            scope: settings::Scope::Global,
            ..
        } => "set for every project",
        Edit::Set { .. } => "set for this project",
        Edit::Reset {
            scope: settings::Scope::Global,
            ..
        } => "reset for every project",
        Edit::Reset { .. } => "reset here",
    };
    let resolved = model.settings.get(project.as_ref(), key);
    let note = if resolved.source == Source::Flag {
        " · a flag given at start wins until Ground Control restarts"
    } else {
        match key.applies() {
            Applies::Now => "",
            Applies::OnRestart => " · seen when Ground Control starts again",
            Applies::NotYet => " · kept; nothing uses it yet",
        }
    };
    model.status = Some(Status::Info(format!("{} {done}{note}", key.name())));
    vec![Effect::Save(edit)]
}

/// Opens the message selected in the feed whole, over the screen, since
/// the feed cuts what is taller than itself.
fn read_selected(model: &mut Model) {
    let Some((title, text, format)) = model
        .selected_message
        .as_ref()
        .and_then(|id| present::reading(&model.world, model.now, id))
    else {
        return;
    };
    model.close_overlays();
    model.reader = Some(Reading::new(title, text, format));
}

/// Moves the keyboard to the bar, starting an empty draft with `start`.
/// A draft left from before is kept as it was.
fn start_writing(model: &mut Model, start: &str) {
    model.status = None;
    model.mode = Mode::Insert;
    if model.bar.is_empty() {
        model.bar.insert_str(start);
    }
}

/// Moves the selection of the focused panel; details put away come
/// back with it.
fn move_selection(model: &mut Model, intent: Intent) {
    model.inspector.dismissed = None;
    let room = match &model.screen {
        Screen::Room(room) => Some(room.clone()),
        Screen::Lobby => None,
    };
    match model.focus() {
        Panel::Navigator => {
            let rooms = present::room_order(&model.world, &model.me);
            model.selected_room = step(&rooms, model.selected_room.as_ref(), intent);
        }
        Panel::Members => {
            if let Some(room) = &room {
                let members = present::member_order(&model.world, room, &model.me);
                model.selected_member = step(&members, model.selected_member.as_ref(), intent);
            }
        }
        Panel::Buttons => {
            let buttons = present::pages::buttons(model);
            let here = present::pages::focused_button(model);
            model.selected_button = step(&buttons, here.as_ref(), intent);
        }
        Panel::Feed if model.page().is_some() => {
            let rows: Vec<usize> = (0..present::table_rows(model).len()).collect();
            model.selected_row = step(&rows, model.selected_row.as_ref(), intent);
        }
        Panel::Feed if model.project_tab() == Some(&ProjectTab::Settings) => {
            let rows: Vec<usize> = (0..Key::ALL.len()).collect();
            model.selected_row = step(&rows, model.selected_row.as_ref(), intent);
        }
        // The overview has nothing to select yet.
        Panel::Feed if !model.shows_feed() => {}
        Panel::Feed => {
            let messages = present::message_order(&model.world, room.as_ref());
            model.selected_message = step(&messages, model.selected_message.as_ref(), intent);
        }
    }
}

/// Opens `room`, focused on its feed, and marks what it shows as read.
fn open_room(model: &mut Model, room: Room) {
    if let Some(last) = present::message_order(&model.world, Some(&room))
        .last()
        .cloned()
    {
        // Until commands reach a backend, reading is folded in locally.
        model.world.apply(DomainEvent::Read {
            room: room.clone(),
            member: model.me.clone(),
            up_to: last,
        });
    }
    model.screen = Screen::Room(room);
    model.focus = Panel::Feed;
    model.selected_message = None;
    model.selected_member = None;
    model.project_tab = ProjectTab::Overview;
    model.selected_row = None;
    model.selected_button = None;
}

/// Shows the open project's next (or previous) tab, wrapping around.
fn step_tab(model: &mut Model, forward: bool) {
    let Some(here) = model.project_tab().cloned() else {
        return;
    };
    let tabs = model.project_tabs();
    // A connector's tab is the same tab whichever page it shows.
    let same = |tab: &ProjectTab| match (tab, &here) {
        (ProjectTab::Connector(a), ProjectTab::Connector(b)) => {
            model.plug_of(a).map(|p| &p.name) == model.plug_of(b).map(|p| &p.name)
        }
        _ => *tab == here,
    };
    let at = tabs.iter().position(same).unwrap_or(0);
    let next = if forward {
        (at + 1) % tabs.len()
    } else {
        (at + tabs.len() - 1) % tabs.len()
    };
    show_tab(model, tabs[next].clone());
}

/// Shows the next (or previous) page of the connector whose tab is up,
/// wrapping around.
fn step_table(model: &mut Model, forward: bool) {
    let Some(here) = model.page().cloned() else {
        model.status = Some(Status::Info(
            "only a connector's tab has pages to go through".into(),
        ));
        return;
    };
    let Some(plug) = model.plug_of(&here) else {
        return;
    };
    let pages: Vec<_> = Model::pages_of(plug)
        .into_iter()
        .map(|p| p.id.clone())
        .collect();
    let at = pages.iter().position(|p| *p == here).unwrap_or(0);
    let next = if forward {
        (at + 1) % pages.len()
    } else {
        (at + pages.len() - 1) % pages.len()
    };
    show_tab(model, ProjectTab::Connector(pages[next].clone()));
}

/// Puts `tab` up in the open project, with the focus in its middle.
fn show_tab(model: &mut Model, tab: ProjectTab) {
    model.project_tab = tab;
    model.selected_row = None;
    model.selected_button = None;
    model.focus = Panel::Feed;
}

/// Goes to the tab showing `page` in the room of the project in play:
/// the open one, or from the lobby, the selected project's, opening it.
fn go_to_tab(model: &mut Model, page: PageId) -> Vec<Effect> {
    let Some(project) = model.project_in_play() else {
        model.status = Some(Status::Info(
            "tabs belong to projects: select one first".into(),
        ));
        return vec![];
    };
    let room = Room::Project(project);
    if model.screen != Screen::Room(room.clone()) {
        open_room(model, room);
    }
    show_tab(model, ProjectTab::Connector(page));
    vec![]
}

/// A key in Insert mode: Enter sends and stays here for the next line, as
/// a chat does; Esc goes back to Normal keeping the draft; Tab and
/// Shift-Tab complete, and while candidates show, Enter takes one and Esc
/// undoes; anything else edits the bar, clearing what the bottom line
/// said about the last one.
fn insert(model: &mut Model, key: KeyEvent) -> Vec<Effect> {
    match key.code {
        KeyCode::Tab => {
            complete(model, Step::Next);
            return vec![];
        }
        KeyCode::BackTab => {
            complete(model, Step::Previous);
            return vec![];
        }
        // With candidates showing, Enter takes one and Esc undoes: neither
        // sends nor leaves the bar.
        KeyCode::Enter if accept(model) => return vec![],
        KeyCode::Esc if cancel(model) => return vec![],
        _ => model.completion = None,
    }
    match key.code {
        KeyCode::Enter => submit(model),
        KeyCode::Esc => {
            model.mode = Mode::Normal;
            vec![]
        }
        _ => {
            model.status = None;
            model.bar.input(key);
            vec![]
        }
    }
}

/// Sends what the bar holds: a `/command` anywhere, otherwise a message to
/// the open room. The bar empties and keeps the keyboard.
fn submit(model: &mut Model) -> Vec<Effect> {
    let text = model.bar.lines().join("\n").trim().to_string();
    model.bar = TextArea::default();
    if text.is_empty() {
        return vec![];
    }
    if let Some(line) = text.strip_prefix('/') {
        return match model.registry.command(line) {
            Ok((entry, args)) => {
                let action = entry.id.clone();
                run(model, &action, args, Origin::Command)
            }
            Err(err) => {
                model.status = Some(Status::Error(err.to_string()));
                vec![]
            }
        };
    }
    match post(model, &text) {
        Some(command) => vec![Effect::Send(command)],
        None => {
            // Nothing took it, so it stays to be sent from somewhere else.
            model.bar.insert_str(&text);
            vec![]
        }
    }
}

/// The command that posts `text` in the open room, or `None`, with a
/// status saying why, where nothing can be written or no chat is plugged
/// to carry it. The message shows up once the backend reports it.
fn post(model: &mut Model, text: &str) -> Option<Command> {
    if !model.capabilities.chat {
        model.status = Some(Status::Info(
            "no chat connected: nothing carries what you write".into(),
        ));
        return None;
    }
    let about = match &model.screen {
        Screen::Room(room) => room.about(),
        Screen::Lobby => {
            model.status = Some(Status::Info("open a room to write in it".into()));
            return None;
        }
    };
    let Some(about) = about else {
        model.status = Some(Status::Info(
            "this room gathers messages; open a project to write".into(),
        ));
        return None;
    };
    Some(Command::Post {
        about,
        text: text.to_string(),
    })
}
