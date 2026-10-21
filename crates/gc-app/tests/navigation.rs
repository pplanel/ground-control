//! Moving around the lobby with the keyboard: sequences, focus, selection.

use gc_app::nav::{Direction, Panel};
use gc_app::{AgentsPage, Effect, Model, Msg, ProjectTab, Screen, update, view};
use gc_backend::connector::{
    Emit, Outbox, Plugged, Stamper, describe, describe_agents, describe_chat, spawn, spawn_agents,
    spawn_chat,
};
use gc_backend::domain::action::Context;
use gc_backend::domain::id::{
    ActionId, MemberId, MessageId, PageId, PermissionId, ProjectId, SignalId,
};
use gc_backend::domain::message::About;
use gc_backend::domain::message::Decision;
use gc_backend::domain::page::{
    Block, Item, Level as PageLevel, PageContent, PageSpec, Pair as PagePair, Sidebar,
};
use gc_backend::domain::plug::Plug;
use gc_backend::domain::room::Room;
use gc_backend::domain::signal::{Subject, SubjectKind, Tone, Value};
use gc_backend::domain::{Command, DomainEvent};
use gc_backend::mock::{CiState, MockGithub, MockLinear, MockMesh, Responder, fixtures};
use gc_ui::Theme;
use jiff::Timestamp;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn now() -> Timestamp {
    "2026-10-16T12:00:00Z".parse().unwrap()
}

/// The fixture lobby on a `width`×`height` screen.
fn lobby(width: u16, height: u16) -> Model {
    let mut model =
        Model::new(Theme::default(), "0.1.0", fixtures::me(), now()).with_home("/Users/pplanel");
    update(&mut model, Msg::Resize { width, height });
    update(
        &mut model,
        Msg::Domain(DomainEvent::Snapshot(Box::new(fixtures::world(now())))),
    );
    plug(&mut model, describe_chat(&responder()));
    plug(&mut model, describe(&MockGithub::default()));
    plug(&mut model, describe_agents(&mesh()));
    plug(&mut model, describe(&MockLinear::default()));
    model
}

/// Plugs `connector` in, as the runtime does.
fn plug(model: &mut Model, plug: Plug) {
    model.plug(plug);
}

fn mesh() -> MockMesh {
    MockMesh::new(fixtures::world(now()))
}

fn responder() -> Responder {
    Responder::new(fixtures::me(), &fixtures::events(now()))
}

fn press(model: &mut Model, keys: &str) -> Vec<Effect> {
    keys.chars()
        .flat_map(|c| update(model, Msg::Key(KeyEvent::from(KeyCode::Char(c)))))
        .collect()
}

fn ctrl(model: &mut Model, c: char) -> Vec<Effect> {
    update(
        model,
        Msg::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)),
    )
}

/// Goes from a project's overview to its Agents tab, which opens on
/// Runtime, and on to its Chat, where its feed is.
fn to_agents(model: &mut Model) {
    press(model, "gt");
    assert_eq!(model.project_tab(), Some(&RUNTIME));
    press(model, "]");
    assert_eq!(model.project_tab(), Some(&CHAT));
}

const RUNTIME: ProjectTab = ProjectTab::Agents(AgentsPage::Runtime);
const CHAT: ProjectTab = ProjectTab::Agents(AgentsPage::Chat);

fn project(id: &str) -> Room {
    Room::Project(ProjectId::new(id))
}

fn render(model: &Model, width: u16, height: u16) -> TestBackend {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test backend");
    terminal.draw(|frame| view(model, frame)).expect("draw");
    terminal.backend().clone()
}

#[test]
fn j_and_k_walk_the_navigator_in_order() {
    let mut m = lobby(160, 48);
    assert_eq!(m.focus(), Panel::Navigator);
    press(&mut m, "j");
    assert_eq!(
        m.selected_room(),
        Some(&project("airshell")),
        "projects are sorted by name"
    );
    press(&mut m, "jj");
    assert_eq!(m.selected_room(), Some(&project("crush_ui")));
    press(&mut m, "k");
    assert_eq!(m.selected_room(), Some(&project("claude-mesh")));
}

#[test]
fn gg_and_g_jump_to_the_ends() {
    let mut m = lobby(160, 48);
    press(&mut m, "G");
    assert!(
        matches!(m.selected_room(), Some(Room::Direct(_))),
        "direct rooms come last"
    );
    press(&mut m, "g");
    assert_eq!(
        m.selected_room().map(|r| matches!(r, Room::Direct(_))),
        Some(true),
        "one g waits"
    );
    press(&mut m, "g");
    assert_eq!(m.selected_room(), Some(&project("airshell")));
}

#[test]
fn a_broken_sequence_retries_its_last_key() {
    let mut m = lobby(160, 48);
    press(&mut m, "gj");
    assert_eq!(
        m.selected_room(),
        Some(&project("airshell")),
        "g then j is just j"
    );
}

#[test]
fn pending_keys_show_on_the_bottom_line() {
    let mut m = lobby(120, 36);
    press(&mut m, "g");
    let screen = render(&m, 120, 36);
    let bottom = screen
        .buffer()
        .content()
        .iter()
        .skip(120 * 35)
        .map(|c| c.symbol())
        .collect::<String>();
    assert!(bottom.trim_end().ends_with('g'), "bottom line: {bottom:?}");
}

#[test]
fn ctrl_l_and_ctrl_h_move_between_panels_and_leave_at_the_edges() {
    let mut m = lobby(160, 48);
    assert_eq!(ctrl(&mut m, 'l'), vec![]);
    assert_eq!(m.focus(), Panel::Feed);
    assert_eq!(
        ctrl(&mut m, 'l'),
        vec![Effect::FocusPane(Direction::Right)],
        "the right bar isn't focusable"
    );
    assert_eq!(ctrl(&mut m, 'h'), vec![]);
    assert_eq!(m.focus(), Panel::Navigator);
    assert_eq!(ctrl(&mut m, 'h'), vec![Effect::FocusPane(Direction::Left)]);
    assert_eq!(ctrl(&mut m, 'k'), vec![Effect::FocusPane(Direction::Up)]);
}

#[test]
fn ctrl_w_sequences_move_focus_too() {
    let mut m = lobby(160, 48);
    ctrl(&mut m, 'w');
    press(&mut m, "l");
    assert_eq!(m.focus(), Panel::Feed);
}

#[test]
fn a_77_column_pane_keeps_the_navigator() {
    let mut m = lobby(77, 24);
    assert_eq!(m.focus(), Panel::Navigator);
    ctrl(&mut m, 'l');
    assert_eq!(ctrl(&mut m, 'h'), vec![], "back to the navigator, not out");
    assert_eq!(m.focus(), Panel::Navigator);
}

#[test]
fn the_feed_selection_starts_at_the_newest_and_walks_back() {
    let mut m = lobby(160, 48);
    select(&mut m, &project("ground-control"));
    enter(&mut m);
    to_agents(&mut m);
    press(&mut m, "k");
    let newest = m.selected_message().cloned().expect("selected");
    press(&mut m, "k");
    let older = m.selected_message().cloned().expect("selected");
    assert!(older < newest);
    press(&mut m, "G");
    assert_eq!(m.selected_message(), Some(&newest));
}

#[test]
fn selections_hold_their_item_as_new_messages_arrive() {
    let mut m = lobby(160, 48);
    ctrl(&mut m, 'l');
    press(&mut m, "k");
    let selected = m.selected_message().cloned();
    let world = fixtures::world(now());
    let late = world.all_messages().last().cloned().map(|mut message| {
        message.id = MessageId::new(999u64);
        message
    });
    update(
        &mut m,
        Msg::Domain(DomainEvent::Posted(late.expect("a message"))),
    );
    assert_eq!(m.selected_message().cloned(), selected);
}

#[test]
fn navigator_selection_160x48() {
    let mut m = lobby(160, 48);
    press(&mut m, "jj");
    insta::assert_snapshot!(render(&m, 160, 48));
}

/// The background of the first cell of the row that shows `text`.
fn row_background(screen: &TestBackend, text: &str) -> ratatui::style::Color {
    let buffer = screen.buffer();
    let width = buffer.area.width as usize;
    let row = buffer
        .content()
        .chunks(width)
        .position(|cells| {
            cells
                .iter()
                .map(|c| c.symbol())
                .collect::<String>()
                .contains(text)
        })
        .unwrap_or_else(|| panic!("{text} not on screen"));
    buffer.content()[row * width + 1].bg
}

#[test]
fn the_selection_is_highlighted_only_in_the_focused_panel() {
    let theme = Theme::default();
    let mut m = lobby(160, 48);
    press(&mut m, "jj");
    assert_eq!(m.selected_room(), Some(&project("claude-mesh")));
    assert_eq!(
        row_background(&render(&m, 160, 48), "claude-mesh  "),
        theme.selection
    );

    ctrl(&mut m, 'l');
    assert_ne!(
        row_background(&render(&m, 160, 48), "claude-mesh  "),
        theme.selection,
        "unfocused: no highlight"
    );
}

#[test]
fn question_mark_toggles_the_keys_overlay_and_esc_closes_it() {
    let mut m = lobby(120, 36);
    press(&mut m, "?");
    assert!(m.help_open());
    insta::assert_snapshot!(render(&m, 120, 36));
    press(&mut m, "?");
    assert!(!m.help_open());
    press(&mut m, "?");
    update(&mut m, Msg::Key(KeyEvent::from(KeyCode::Esc)));
    assert!(!m.help_open());
}

#[test]
fn ctrl_w_shows_as_pending_until_its_second_key() {
    let mut m = lobby(120, 36);
    ctrl(&mut m, 'w');
    let screen = render(&m, 120, 36);
    let bottom = screen
        .buffer()
        .content()
        .iter()
        .skip(120 * 35)
        .map(|c| c.symbol())
        .collect::<String>();
    assert!(
        bottom.trim_end().ends_with("ctrl-w"),
        "bottom line: {bottom:?}"
    );
}

fn enter(model: &mut Model) -> Vec<Effect> {
    update(model, Msg::Key(KeyEvent::from(KeyCode::Enter)))
}

fn esc(model: &mut Model) -> Vec<Effect> {
    update(model, Msg::Key(KeyEvent::from(KeyCode::Esc)))
}

/// Selects `room` in the navigator by walking to it.
fn select(model: &mut Model, room: &Room) {
    press(model, "gg");
    for _ in 0..20 {
        if model.selected_room() == Some(room) {
            return;
        }
        press(model, "j");
    }
    panic!("{room:?} not in the navigator");
}

#[test]
fn enter_opens_the_selected_room_and_esc_comes_back() {
    let mut m = lobby(120, 36);
    select(&mut m, &project("claude-mesh"));
    enter(&mut m);
    assert_eq!(m.screen(), &Screen::Room(project("claude-mesh")));
    assert_eq!(m.focus(), Panel::Feed);
    esc(&mut m);
    assert_eq!(m.screen(), &Screen::Lobby);
    assert_eq!(m.focus(), Panel::Navigator);
    assert_eq!(
        m.selected_room(),
        Some(&project("claude-mesh")),
        "back on the room you left"
    );
}

#[test]
fn opening_a_room_reads_it_but_not_the_views_that_share_its_messages() {
    let mut m = lobby(120, 36);
    let me = fixtures::me();
    let unread = |m: &Model, room: &Room| m.world().unread(room, &me).count();
    assert!(unread(&m, &project("claude-mesh")) > 0);
    let alerts_before = unread(&m, &Room::Alerts);

    select(&mut m, &project("claude-mesh"));
    enter(&mut m);
    assert_eq!(unread(&m, &project("claude-mesh")), 0);
    assert_eq!(
        unread(&m, &Room::Alerts),
        alerts_before,
        "Alerts keeps its own read marker"
    );
}

#[test]
fn members_take_focus_and_walk_with_j_and_k() {
    let mut m = lobby(120, 36);
    select(&mut m, &project("ground-control"));
    enter(&mut m);
    ctrl(&mut m, 'h');
    assert_eq!(m.focus(), Panel::Feed, "the overview has no members");
    to_agents(&mut m);
    ctrl(&mut m, 'h');
    assert_eq!(m.focus(), Panel::Members);
    press(&mut m, "j");
    let first = m.selected_member().cloned().expect("a member");
    assert_eq!(
        first.to_string(),
        "coord-ground-control",
        "coordinators first"
    );
    press(&mut m, "G");
    assert_eq!(
        m.selected_member().map(ToString::to_string),
        Some("pedro".into()),
        "people last"
    );
}

#[test]
fn project_room_120x36() {
    let mut m = lobby(120, 36);
    select(&mut m, &project("claude-mesh"));
    enter(&mut m);
    insta::assert_snapshot!(render(&m, 120, 36));
}

#[test]
fn alerts_room_120x36() {
    let mut m = lobby(120, 36);
    select(&mut m, &Room::Alerts);
    enter(&mut m);
    insta::assert_snapshot!(render(&m, 120, 36));
}

#[test]
fn direct_room_120x36() {
    let mut m = lobby(120, 36);
    press(&mut m, "G");
    enter(&mut m);
    assert!(matches!(m.screen(), Screen::Room(Room::Direct(_))));
    insta::assert_snapshot!(render(&m, 120, 36));
}

/// Opens the bar, types `text` and sends it, staying in the bar.
fn send(model: &mut Model, text: &str) -> Vec<Effect> {
    press(model, "i");
    press(model, text);
    enter(model)
}

/// Sends `text` and leaves the bar.
fn write(model: &mut Model, text: &str) -> Vec<Effect> {
    let effects = send(model, text);
    esc(model);
    effects
}

#[test]
fn writing_in_a_project_room_sends_a_post_and_changes_nothing_yet() {
    let mut m = lobby(120, 36);
    select(&mut m, &project("ground-control"));
    enter(&mut m);
    let before = m.world().clone();
    let effects = send(&mut m, "@liet run the tests");
    assert_eq!(
        effects,
        vec![Effect::Send(Command::Post {
            about: About::Project(ProjectId::new("ground-control")),
            text: "@liet run the tests".into(),
        })]
    );
    assert_eq!(
        m.mode(),
        &gc_app::Mode::Insert,
        "sending stays in Insert, ready for the next line"
    );
    assert_eq!(m.draft(), "", "and empties the bar");
    esc(&mut m);
    assert_eq!(m.mode(), &gc_app::Mode::Normal, "Esc leaves it");
    assert_eq!(
        m.world(),
        &before,
        "the post shows once the backend says so"
    );
}

#[tokio::test(start_paused = true)]
async fn a_post_comes_back_with_a_reply_and_the_open_room_stays_read() {
    let mut m = lobby(120, 36);
    let room = project("ground-control");
    select(&mut m, &room);
    enter(&mut m);
    let effects = write(&mut m, "@liet run the tests");
    deliver(&mut m, running_chat(), effects).await;
    let authors: Vec<_> = m
        .world()
        .messages(&room)
        .rev()
        .take(2)
        .filter_map(|message| message.content.author().cloned())
        .collect();
    assert_eq!(authors, [MemberId::new("liet"), fixtures::me()]);
    assert_eq!(
        m.world().unread(&room, &fixtures::me()).count(),
        0,
        "what arrives in the open room is read"
    );
}

#[test]
fn the_clock_moves_relative_times_on() {
    let mut m = lobby(120, 36);
    let screen = |m: &Model| format!("{:?}", render(m, 120, 36).buffer());
    assert!(
        screen(&m).contains("18m"),
        "imperium stopped answering 18 minutes ago"
    );
    update(
        &mut m,
        Msg::Now(now() + jiff::SignedDuration::from_mins(60)),
    );
    assert!(screen(&m).contains("1h"), "an hour later");
}

#[test]
fn text_has_nowhere_to_go_in_the_lobby_or_in_alerts() {
    let mut m = lobby(120, 36);
    let total = m.world().all_messages().count();
    write(&mut m, "hello");
    assert_eq!(
        m.status(),
        Some(&gc_app::Status::Info("open a room to write in it".into()))
    );
    select(&mut m, &Room::Alerts);
    enter(&mut m);
    write(&mut m, "hello");
    assert!(matches!(m.status(), Some(gc_app::Status::Info(_))));
    assert_eq!(m.world().all_messages().count(), total, "nothing posted");
}

#[test]
fn slash_commands_work_from_any_screen() {
    let mut m = lobby(120, 36);
    select(&mut m, &project("airshell"));
    enter(&mut m);
    press(&mut m, "/");
    assert_eq!(m.draft(), "/");
    press(&mut m, "quit");
    assert_eq!(enter(&mut m), vec![Effect::Quit]);
}

#[test]
fn room_with_the_bar_open_120x36() {
    let mut m = lobby(120, 36);
    select(&mut m, &project("ground-control"));
    enter(&mut m);
    press(&mut m, "i@liet run the tests");
    insta::assert_snapshot!(render(&m, 120, 36));
}

#[test]
fn below_60_columns_one_panel_shows_and_ctrl_h_l_swap_them() {
    let mut m = lobby(50, 24);
    assert_eq!(m.focus(), Panel::Navigator);
    let shows = |m: &Model, text: &str| format!("{:?}", render(m, 50, 24).buffer()).contains(text);
    assert!(shows(&m, "Projects") && !shows(&m, "Lobby ─"));
    assert_eq!(ctrl(&mut m, 'l'), vec![], "stays in the app");
    assert_eq!(m.focus(), Panel::Feed);
    assert!(shows(&m, "Lobby ─") && !shows(&m, "Projects"));
    assert_eq!(ctrl(&mut m, 'h'), vec![]);
    assert_eq!(m.focus(), Panel::Navigator);
    assert_eq!(
        ctrl(&mut m, 'h'),
        vec![Effect::FocusPane(Direction::Left)],
        "past the navigator, focus leaves"
    );
}

#[test]
fn lobby_single_column_50x24() {
    let mut m = lobby(50, 24);
    insta::assert_snapshot!("navigator_50x24", render(&m, 50, 24));
    ctrl(&mut m, 'l');
    insta::assert_snapshot!("feed_50x24", render(&m, 50, 24));
}

/// A connector plugged in and running, and what it sends.
type Running = (Plugged, tokio::sync::mpsc::Receiver<Emit>);

/// Sends `effects` to the running connector and applies what comes back
/// in the next minute, stamped as the runtime does. A fixed window, since
/// some connectors (the mesh) never go quiet; time is paused in these
/// tests, so the minute passes at once.
async fn deliver(model: &mut Model, (connector, mut seen): Running, effects: Vec<Effect>) {
    let mut stamper = Stamper::default();
    let world = Box::new(model.world().clone());
    stamper.stamp(Emit::Event(DomainEvent::Snapshot(world)), now());
    for effect in effects {
        let Effect::Send(command) = effect else {
            panic!("expected a command, got {effect:?}");
        };
        connector.send(command);
    }
    let end = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
    while let Ok(Some(emit)) = tokio::time::timeout_at(end, seen.recv()).await {
        update(model, Msg::Domain(stamper.stamp(emit, now())));
    }
}

fn running_chat() -> Running {
    let (out, seen) = Outbox::channel(64);
    (spawn_chat(responder(), out), seen)
}

fn running_github() -> Running {
    let (out, seen) = Outbox::channel(64);
    (spawn(MockGithub::default(), out), seen)
}

/// The fixture lobby, which has the mock GitHub plugged in, named for
/// the tests that use it.
fn with_github(width: u16, height: u16) -> Model {
    lobby(width, height)
}

fn rerun_on(project: &str) -> Vec<Effect> {
    vec![Effect::Send(Command::Invoke {
        action: ActionId::new("github.ci.rerun"),
        context: Context {
            project: Some(ProjectId::new(project)),
            args: String::new(),
            answers: Default::default(),
            member: None,
        },
    })]
}

#[test]
fn a_connector_key_runs_on_the_selected_project() {
    let mut m = with_github(120, 36);
    assert_eq!(m.status(), None, "its keys and command fit");
    select(&mut m, &project("claude-mesh"));
    assert_eq!(press(&mut m, "gar"), rerun_on("claude-mesh"));
}

#[test]
fn a_connector_command_runs_on_the_open_room_with_its_arguments() {
    let mut m = with_github(120, 36);
    select(&mut m, &project("airshell"));
    enter(&mut m);
    let effects = write(&mut m, "/gh rerun --failed");
    let Some(Effect::Send(Command::Invoke { context, .. })) = effects.first() else {
        panic!("expected an invoke, got {effects:?}");
    };
    assert_eq!(context.project, Some(ProjectId::new("airshell")));
    assert_eq!(context.args, "--failed");
}

#[test]
fn a_project_action_without_a_project_says_so() {
    let mut m = with_github(120, 36);
    select(&mut m, &Room::Alerts);
    assert_eq!(press(&mut m, "gar"), vec![]);
    assert!(
        matches!(m.status(), Some(gc_app::Status::Info(s)) if s.contains("needs a project")),
        "{:?}",
        m.status()
    );
}

#[tokio::test(start_paused = true)]
async fn a_rerun_comes_back_as_ci_state_and_feed_events() {
    let mut m = with_github(120, 36);
    select(&mut m, &project("claude-mesh"));
    enter(&mut m);
    let effects = write(&mut m, "/gh rerun");
    deliver(&mut m, running_github(), effects).await;
    let mesh = ProjectId::new("claude-mesh");
    assert_eq!(
        m.world()
            .signal(&Subject::Project(mesh), &SignalId::new("github.ci")),
        Some(&CiState::Passing.value())
    );
    let last: Vec<_> = m
        .world()
        .messages(&project("claude-mesh"))
        .rev()
        .take(2)
        .map(|message| message.fallback_body())
        .collect();
    assert_eq!(last, ["#39 cargo test passed", "#39 re-run started"]);
}

#[test]
fn unplugged_connectors_leave_no_command() {
    let mut m = Model::new(Theme::default(), "0.1.0", fixtures::me(), now());
    update(
        &mut m,
        Msg::Resize {
            width: 120,
            height: 36,
        },
    );
    plug(&mut m, describe_chat(&responder()));
    write(&mut m, "/gh rerun");
    assert_eq!(
        m.status(),
        Some(&gc_app::Status::Error("not a command: gh".into()))
    );
}

#[test]
fn help_lists_connector_keys_and_commands_120x36() {
    let mut m = with_github(120, 36);
    press(&mut m, "?");
    insta::assert_snapshot!(render(&m, 120, 36));
}

fn tab(model: &mut Model) {
    update(model, Msg::Key(KeyEvent::from(KeyCode::Tab)));
}

fn shift_tab(model: &mut Model) {
    update(
        model,
        Msg::Key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT)),
    );
}

/// The fixture lobby with ground-control's room open.
fn in_ground_control() -> Model {
    let mut m = with_github(120, 36);
    select(&mut m, &project("ground-control"));
    enter(&mut m);
    m
}

/// The fixture lobby with Alerts open, where requests from every
/// project wait.
fn in_alerts() -> Model {
    let mut m = lobby(120, 36);
    select(&mut m, &Room::Alerts);
    enter(&mut m);
    m
}

#[test]
fn tab_completes_a_mention_to_a_member_id() {
    let mut m = in_ground_control();
    press(&mut m, "i@li");
    tab(&mut m);
    assert_eq!(m.draft(), "@liet ");
    press(&mut m, "run it");
    assert_eq!(m.draft(), "@liet run it", "typing goes on after it");
}

#[test]
fn mentions_match_the_shown_name_too() {
    let mut m = in_ground_control();
    press(&mut m, "ihey @Coo");
    tab(&mut m);
    assert_eq!(m.draft(), "hey @coordinator ");
}

#[test]
fn a_session_is_mentioned_by_its_known_name_and_a_guessed_one_by_its_id() {
    use gc_backend::domain::id::HostId;
    use gc_backend::domain::member::{Agent, AgentRole, Member, MemberKind, Presence};

    let session = |id: &str, name: &str| Member {
        id: MemberId::new(id),
        name: name.into(),
        kind: MemberKind::Agent(Agent {
            host: HostId::new("arrakis"),
            role: AgentRole::HostAgent,
            presence: Presence::Idle,
            provider: None,
        }),
    };
    let with_sessions = || {
        let mut m = in_ground_control();
        let at = now();
        update(
            &mut m,
            Msg::Domain(DomainEvent::MemberUpserted {
                member: session("claude-70dce873", "chani"),
                at,
            }),
        );
        update(
            &mut m,
            Msg::Domain(DomainEvent::MemberInferred {
                member: session("claude-1b2c3d4e", "Stilgar"),
                at,
            }),
        );
        for id in ["claude-70dce873", "claude-1b2c3d4e"] {
            update(
                &mut m,
                Msg::Domain(DomainEvent::Joined {
                    project: ProjectId::new("ground-control"),
                    member: MemberId::new(id),
                }),
            );
        }
        m
    };
    let mut m = with_sessions();
    press(&mut m, "i@cha");
    tab(&mut m);
    assert_eq!(m.draft(), "@chani ", "what the session is routed by");
    let mut m = with_sessions();
    press(&mut m, "i@stil");
    tab(&mut m);
    assert_eq!(
        m.draft(),
        "@claude-1b2c3d4e ",
        "a guessed name routes nowhere: the id"
    );
}

#[test]
fn tab_cycles_through_the_room_members_and_shift_tab_goes_back() {
    let mut m = in_ground_control();
    press(&mut m, "i@");
    tab(&mut m);
    assert_eq!(m.draft(), "@coordinator ", "the room's order");
    tab(&mut m);
    assert_eq!(m.draft(), "@liet ");
    tab(&mut m);
    assert_eq!(m.draft(), "@rooms ");
    tab(&mut m);
    assert_eq!(m.draft(), "@coordinator ", "and around");
    shift_tab(&mut m);
    assert_eq!(m.draft(), "@rooms ");
}

#[test]
fn tab_completes_commands_connectors_included() {
    let mut m = in_ground_control();
    press(&mut m, "i/g");
    tab(&mut m);
    assert_eq!(m.draft(), "/gh rerun ");
    let mut m = lobby(120, 36);
    press(&mut m, "/q");
    tab(&mut m);
    assert_eq!(m.draft(), "/quit ");
}

#[test]
fn the_lobby_completes_anyone_and_nothing_matching_changes_nothing() {
    let mut m = lobby(120, 36);
    press(&mut m, "i@an");
    tab(&mut m);
    assert_eq!(m.draft(), "@ana ");
    press(&mut m, "@zz");
    tab(&mut m);
    assert_eq!(m.draft(), "@ana @zz");
    press(&mut m, " plain");
    tab(&mut m);
    assert_eq!(m.draft(), "@ana @zz plain", "not a mention");
}

#[test]
fn wildmenu_shows_the_candidates_120x36() {
    let mut m = in_ground_control();
    press(&mut m, "i@");
    tab(&mut m);
    tab(&mut m);
    insta::assert_snapshot!(render(&m, 120, 36));
}

#[test]
fn enter_takes_the_candidate_without_sending() {
    let mut m = in_ground_control();
    press(&mut m, "i@");
    tab(&mut m);
    tab(&mut m);
    assert_eq!(enter(&mut m), vec![], "nothing sent");
    assert_eq!(m.draft(), "@liet ");
    assert_eq!(m.mode(), &gc_app::Mode::Insert);
    press(&mut m, "go");
    assert!(
        matches!(enter(&mut m).as_slice(), [Effect::Send(Command::Post { text, .. })] if text == "@liet go"),
        "the next Enter sends"
    );
}

#[test]
fn esc_puts_back_what_was_typed_and_stays_in_the_bar() {
    let mut m = in_ground_control();
    press(&mut m, "ihi @r");
    tab(&mut m);
    assert_eq!(m.draft(), "hi @rooms ", "one candidate: no round");
    press(&mut m, "@");
    tab(&mut m);
    assert_eq!(m.draft(), "hi @rooms @coordinator ");
    esc(&mut m);
    assert_eq!(m.draft(), "hi @rooms @");
    assert_eq!(m.mode(), &gc_app::Mode::Insert);
    esc(&mut m);
    assert_eq!(m.mode(), &gc_app::Mode::Normal, "a second Esc leaves");
}

#[test]
fn with_no_chat_plugged_writing_says_so_and_keeps_the_text() {
    let mut m = Model::new(Theme::default(), "0.1.0", fixtures::me(), now());
    update(
        &mut m,
        Msg::Resize {
            width: 120,
            height: 36,
        },
    );
    update(
        &mut m,
        Msg::Domain(DomainEvent::Snapshot(Box::new(fixtures::world(now())))),
    );
    plug(&mut m, describe(&MockGithub::default()));
    select(&mut m, &project("ground-control"));
    enter(&mut m);
    assert_eq!(
        send(&mut m, "/gh rerun"),
        rerun_on("ground-control"),
        "commands need no chat"
    );
    press(&mut m, "anyone?"); // still in the bar after sending
    assert_eq!(enter(&mut m), vec![], "nothing sent");
    assert_eq!(
        m.status(),
        Some(&gc_app::Status::Info(
            "no chat connected: nothing carries what you write".into()
        ))
    );
    assert_eq!(m.draft(), "anyone?", "the text stays in the bar");
}

fn running_mesh() -> Running {
    let (out, seen) = Outbox::channel(64);
    (spawn_agents(mesh(), out), seen)
}

/// The id of the permission request `agent` made in the fixtures.
fn request_of(m: &Model, agent: &str) -> PermissionId {
    m.world()
        .pending(None)
        .find(|(_, r)| r.from == MemberId::new(agent))
        .map(|(_, r)| r.id.clone())
        .expect("a request waiting")
}

#[test]
fn next_pending_selects_the_request_and_a_approves_it() {
    let mut m = in_ground_control();
    press(&mut m, "n");
    assert_eq!(m.focus(), Panel::Feed);
    let permission = request_of(&m, "rooms");
    assert_eq!(
        press(&mut m, "a"),
        vec![Effect::Send(Command::Resolve {
            permission,
            decision: Decision::Approve,
        })]
    );
}

#[test]
fn keys_never_decide_what_isnt_selected() {
    let mut m = in_ground_control();
    assert_eq!(press(&mut m, "a"), vec![], "nothing selected");
    assert_eq!(
        m.status(),
        Some(&gc_app::Status::Info(
            "select a request first: n goes to the next one".into()
        ))
    );
    ctrl(&mut m, 'l');
    press(&mut m, "gg");
    assert_eq!(press(&mut m, "d"), vec![], "a chat line selected");
}

#[test]
fn a_command_with_nothing_selected_decides_the_oldest_request_here() {
    let mut m = in_alerts();
    let oldest = request_of(&m, "tail-fix");
    assert_eq!(
        write(&mut m, "/deny"),
        vec![Effect::Send(Command::Resolve {
            permission: oldest,
            decision: Decision::Deny,
        })]
    );
}

#[test]
fn pending_jumps_go_both_ways_and_stop_at_the_ends() {
    let mut m = in_alerts();
    let tail_fix = request_of(&m, "tail-fix");
    let rooms = request_of(&m, "rooms");
    let selected_request = |m: &Model| {
        let id = m.selected_message().cloned()?;
        m.world()
            .all_messages()
            .find(|msg| msg.id == id)
            .and_then(|msg| match &msg.content {
                gc_backend::domain::message::Content::Permission(r) => Some(r.id.clone()),
                _ => None,
            })
    };
    press(&mut m, "n");
    assert_eq!(selected_request(&m), Some(tail_fix.clone()), "oldest first");
    press(&mut m, "n");
    assert_eq!(selected_request(&m), Some(rooms.clone()));
    press(&mut m, "n");
    assert_eq!(selected_request(&m), Some(rooms), "stays at the last");
    press(&mut m, "N");
    assert_eq!(selected_request(&m), Some(tail_fix));
}

#[tokio::test(start_paused = true)]
async fn an_approval_comes_back_decided_with_the_agent_answering() {
    let mut m = in_ground_control();
    press(&mut m, "n");
    let effects = press(&mut m, "a");
    deliver(&mut m, running_mesh(), effects).await;
    assert_eq!(
        m.world().pending(Some(&project("ground-control"))).count(),
        0
    );
    let last = m
        .world()
        .messages(&project("ground-control"))
        .last()
        .map(|msg| msg.fallback_body());
    assert_eq!(
        last.as_deref(),
        Some("Thanks, going ahead: Edit crates/gc-app/src/view.rs.")
    );
}

#[test]
fn with_no_agent_connector_deciding_says_so() {
    let mut m = Model::new(Theme::default(), "0.1.0", fixtures::me(), now());
    update(
        &mut m,
        Msg::Resize {
            width: 120,
            height: 36,
        },
    );
    update(
        &mut m,
        Msg::Domain(DomainEvent::Snapshot(Box::new(fixtures::world(now())))),
    );
    assert_eq!(write(&mut m, "/approve"), vec![]);
    assert_eq!(
        m.status(),
        Some(&gc_app::Status::Info(
            "no agent connector plugged: nothing passes the decision on".into()
        ))
    );
}

/// Applies the tables the mock GitHub and Linear report about the
/// fixture projects when plugged, as the runtime would.
async fn with_tables(m: &mut Model) {
    let projects: Vec<_> = fixtures::world(now())
        .projects()
        .map(|p| p.id.clone())
        .collect();
    let (out, mut seen) = Outbox::channel(256);
    let _github = spawn(MockGithub::new(projects.clone()), out.clone());
    let _linear = spawn(MockLinear::new(projects), out);
    let mut stamper = Stamper::default();
    let end = tokio::time::Instant::now() + std::time::Duration::from_secs(1);
    while let Ok(Some(emit)) = tokio::time::timeout_at(end, seen.recv()).await {
        update(m, Msg::Domain(stamper.stamp(emit, now())));
    }
}

fn tab_name(m: &Model) -> Option<String> {
    m.page().map(ToString::to_string)
}

#[test]
fn a_go_to_key_from_the_lobby_opens_the_projects_room_on_that_tab() {
    let mut m = lobby(120, 36);
    select(&mut m, &project("claude-mesh"));
    press(&mut m, "gaw");
    assert_eq!(m.screen(), &Screen::Room(project("claude-mesh")));
    assert_eq!(tab_name(&m).as_deref(), Some("github.workflows"));
}

#[test]
fn gt_and_gt_shifted_walk_the_tabs_around_from_the_overview() {
    let mut m = in_ground_control();
    let tab = |m: &Model| m.project_tab().cloned();
    assert_eq!(
        tab(&m),
        Some(ProjectTab::Overview),
        "a project opens on its overview"
    );
    press(&mut m, "gt");
    assert_eq!(tab(&m), Some(RUNTIME));
    press(&mut m, "gt");
    assert_eq!(
        tab_name(&m).as_deref(),
        Some("github.issues"),
        "GitHub, on its first table"
    );
    press(&mut m, "gt");
    assert_eq!(tab_name(&m).as_deref(), Some("linear.issues"));
    press(&mut m, "gt");
    assert_eq!(tab(&m), Some(ProjectTab::Settings));
    press(&mut m, "gt");
    assert_eq!(tab(&m), Some(ProjectTab::Overview), "around");
    press(&mut m, "gT");
    assert_eq!(tab(&m), Some(ProjectTab::Settings), "and back");
}

#[test]
fn shift_l_and_shift_h_walk_the_tabs_too() {
    let mut m = in_ground_control();
    let tab = |m: &Model| m.project_tab().cloned();
    press(&mut m, "L");
    assert_eq!(tab(&m), Some(RUNTIME));
    press(&mut m, "H");
    assert_eq!(tab(&m), Some(ProjectTab::Overview));
    press(&mut m, "H");
    assert_eq!(tab(&m), Some(ProjectTab::Settings), "around");
}

#[test]
fn a_connector_has_a_tab_only_while_plugged() {
    let mut m = Model::new(Theme::default(), "0.1.0", fixtures::me(), now());
    update(
        &mut m,
        Msg::Domain(DomainEvent::Snapshot(Box::new(fixtures::world(now())))),
    );
    plug(&mut m, describe_chat(&responder()));
    select(&mut m, &project("ground-control"));
    enter(&mut m);
    press(&mut m, "gtgt");
    assert_eq!(
        m.project_tab(),
        Some(&ProjectTab::Settings),
        "overview, agents, then settings"
    );
    assert_eq!(m.page(), None);
}

#[test]
fn brackets_walk_a_tabs_pages_and_gt_leaves_them_as_one_tab() {
    let mut m = in_ground_control();
    press(&mut m, "gtgt");
    press(&mut m, "]");
    assert_eq!(tab_name(&m).as_deref(), Some("github.workflows"));
    press(&mut m, "[[");
    assert_eq!(tab_name(&m).as_deref(), Some("github.secrets"), "around");
    press(&mut m, "gT");
    assert_eq!(m.project_tab(), Some(&RUNTIME), "Agents opens on Runtime");
    press(&mut m, "]");
    assert_eq!(m.project_tab(), Some(&CHAT));
    press(&mut m, "]");
    assert_eq!(m.project_tab(), Some(&RUNTIME), "around");
    press(&mut m, "gT]");
    assert!(
        matches!(m.status(), Some(gc_app::Status::Info(s)) if s.contains("single page")),
        "{:?}",
        m.status()
    );
}

/// The screen's rows as text.
fn rows(m: &Model, width: u16, height: u16) -> Vec<String> {
    let backend = render(m, width, height);
    let buffer = backend.buffer();
    (0..height)
        .map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect())
        .collect()
}

#[test]
fn brackets_wrap_around_a_tabs_pages() {
    let mut m = in_ground_control();
    press(&mut m, "gtgt");
    assert_eq!(tab_name(&m).as_deref(), Some("github.issues"));
    press(&mut m, "]]]");
    assert_eq!(tab_name(&m).as_deref(), Some("github.secrets"));
    press(&mut m, "]");
    assert_eq!(tab_name(&m).as_deref(), Some("github.issues"), "around");
    press(&mut m, "[");
    assert_eq!(tab_name(&m).as_deref(), Some("github.secrets"), "and back");
}

#[test]
fn only_a_tab_of_several_pages_shows_them_under_it() {
    let mut m = in_ground_control();
    let pages_row = |m: &Model| rows(m, 120, 36).into_iter().find(|r| r.contains('▸'));
    assert_eq!(pages_row(&m), None, "the overview is one page");
    press(&mut m, "gtgt");
    let row = pages_row(&m).expect("GitHub's pages show");
    assert!(
        row.contains("▸ Issues") && row.contains("Workflows") && row.contains("Secrets"),
        "{row}"
    );
    press(&mut m, "]");
    let row = pages_row(&m).expect("GitHub's pages show");
    assert!(
        row.contains("▸ Workflows"),
        "the shown page is marked: {row}"
    );
    press(&mut m, "gt");
    assert_eq!(m.tab_pages().0.len(), 1, "Linear's tab is one page");
    assert_eq!(pages_row(&m), None, "no row for one page");
}

#[test]
fn the_header_says_which_tab_and_page_are_up() {
    let mut m = in_ground_control();
    let header = |m: &Model| rows(m, 120, 36)[1].clone();
    assert!(header(&m).contains("ground-control › Overview "));
    press(&mut m, "gtgt]");
    assert!(
        header(&m).contains("ground-control › GitHub › Workflows "),
        "{}",
        header(&m)
    );
    press(&mut m, "gt");
    assert!(header(&m).contains("ground-control › Linear "));
}

#[test]
fn brackets_are_typed_not_taken_while_writing_or_in_a_form() {
    let mut m = in_ground_control();
    press(&mut m, "gtgt");
    press(&mut m, "i]x[");
    assert_eq!(m.draft(), "]x[");
    assert_eq!(tab_name(&m).as_deref(), Some("github.issues"));
    let mut m = in_ground_control();
    press(&mut m, "gtgt");
    send(&mut m, "/gh run");
    assert!(m.form_open());
    press(&mut m, "][");
    assert_eq!(tab_name(&m).as_deref(), Some("github.issues"));
}

#[test]
fn a_tabs_go_to_key_and_a_waiting_request_bring_their_tab_up() {
    let mut m = in_ground_control();
    press(&mut m, "gae");
    assert_eq!(tab_name(&m).as_deref(), Some("github.environments"));
    press(&mut m, "n");
    assert_eq!(
        m.project_tab(),
        Some(&CHAT),
        "requests are read in the agents' chat"
    );
    assert!(m.selected_message().is_some());
}

/// Ground-control's room on GitHub's Workflows, its buttons on the
/// right.
fn on_workflows() -> Model {
    let mut m = in_ground_control();
    press(&mut m, "gaw");
    assert_eq!(tab_name(&m).as_deref(), Some("github.workflows"));
    m
}

/// The button with focus, by the rows of the screen: the one marked.
fn focused_button(m: &Model) -> Option<String> {
    let screen = render(m, 120, 36);
    let buffer = screen.buffer();
    (0..36).find_map(|y| {
        let row: String = (0..120).map(|x| buffer[(x, y)].symbol()).collect();
        let (_, pill) = row.split_once("▸ ▐ ")?;
        let label = pill.split("  ").next()?;
        Some(label.trim().to_string())
    })
}

#[test]
fn ctrl_l_focuses_a_connectors_buttons_and_ctrl_h_comes_back() {
    let mut m = on_workflows();
    assert_eq!(focused_button(&m), None, "nothing marked without focus");
    ctrl(&mut m, 'l');
    assert_eq!(m.focus(), Panel::Buttons);
    assert_eq!(
        focused_button(&m).as_deref(),
        Some("↻ Re-run CI"),
        "focus starts on the primary one"
    );
    assert_eq!(
        ctrl(&mut m, 'l'),
        vec![Effect::FocusPane(Direction::Right)],
        "past them, focus leaves the app"
    );
    ctrl(&mut m, 'h');
    assert_eq!(m.focus(), Panel::Feed);
}

#[test]
fn tab_walks_the_buttons_around_and_shift_tab_goes_back() {
    let mut m = on_workflows();
    tab(&mut m);
    assert_eq!(
        focused_button(&m),
        None,
        "Tab does nothing until they have focus"
    );
    ctrl(&mut m, 'l');
    tab(&mut m);
    assert_eq!(focused_button(&m).as_deref(), Some("▶ Run a workflow"));
    tab(&mut m);
    assert_eq!(focused_button(&m).as_deref(), Some("↗ Open in browser"));
    tab(&mut m);
    assert_eq!(focused_button(&m).as_deref(), Some("↻ Re-run CI"), "around");
    shift_tab(&mut m);
    assert_eq!(
        focused_button(&m).as_deref(),
        Some("↗ Open in browser"),
        "and back"
    );
    press(&mut m, "k");
    assert_eq!(
        focused_button(&m).as_deref(),
        Some("▶ Run a workflow"),
        "j and k move too"
    );
}

#[test]
fn enter_runs_the_focused_button() {
    let mut m = on_workflows();
    ctrl(&mut m, 'l');
    assert_eq!(enter(&mut m), rerun_on("ground-control"));
    tab(&mut m);
    assert_eq!(enter(&mut m), vec![], "running a workflow asks first");
    assert!(m.form_open());
}

#[test]
fn a_buttons_own_key_runs_it_without_focus() {
    let mut m = on_workflows();
    assert_eq!(m.focus(), Panel::Feed);
    assert_eq!(press(&mut m, "gar"), rerun_on("ground-control"));
}

#[test]
fn a_tab_without_buttons_keeps_focus_in_its_middle() {
    let mut m = in_ground_control();
    press(&mut m, "gl");
    assert_eq!(tab_name(&m).as_deref(), Some("linear.issues"));
    assert_eq!(
        ctrl(&mut m, 'l'),
        vec![Effect::FocusPane(Direction::Right)],
        "Linear declares no actions, so it has no buttons"
    );
    assert_eq!(m.focus(), Panel::Feed);
}

#[test]
fn on_a_narrow_screen_focused_buttons_fill_it() {
    let mut m = on_workflows();
    update(
        &mut m,
        Msg::Resize {
            width: 80,
            height: 24,
        },
    );
    let shown = |m: &Model| format!("{:?}", render(m, 80, 24).buffer());
    assert!(!shown(&m).contains("Re-run CI"), "no room beside the table");
    ctrl(&mut m, 'l');
    assert_eq!(m.focus(), Panel::Buttons);
    let screen = shown(&m);
    assert!(screen.contains("Re-run CI") && !screen.contains("nothing here"));
    ctrl(&mut m, 'h');
    assert!(
        shown(&m).contains("nothing here"),
        "the main region is back"
    );
}

#[tokio::test(start_paused = true)]
async fn github_tab_with_its_buttons_120x36() {
    let mut m = on_workflows();
    with_tables(&mut m).await;
    insta::assert_snapshot!("github_buttons_120x36", render(&m, 120, 36));
    ctrl(&mut m, 'l');
    tab(&mut m);
    insta::assert_snapshot!("github_buttons_focused_120x36", render(&m, 120, 36));
}

#[test]
fn rooms_without_a_project_have_no_tabs() {
    let mut m = lobby(120, 36);
    select(&mut m, &Room::Alerts);
    enter(&mut m);
    press(&mut m, "gt");
    assert_eq!(tab_name(&m), None);
}

#[tokio::test(start_paused = true)]
async fn j_and_k_walk_a_tabs_rows() {
    let mut m = in_ground_control();
    with_tables(&mut m).await;
    press(&mut m, "gtgt");
    press(&mut m, "j");
    press(&mut m, "j");
    let screen = format!("{:?}", render(&m, 120, 36).buffer());
    assert!(screen.contains("tabs as connector tables"));
}

#[test]
fn a_projects_logo_shows_in_its_header_and_beside_its_readme() {
    use gc_backend::domain::project::Logo;
    use ratatui::style::Color;

    let mut m = in_ground_control();
    let wordmark = "▄▀▀▀ █▀▀▄ ▄▀▀▄";
    assert!(
        screen(&m).contains(wordmark),
        "no logo: the name's wordmark"
    );
    let id = ProjectId::new("ground-control");
    let red = Logo::new(1, 1, vec![255, 0, 0, 255]).expect("a pixel");
    let project = gc_backend::domain::project::Project {
        logo: Some(red),
        ..m.world().project(&id).cloned().expect("the project")
    };
    update(
        &mut m,
        Msg::Domain(DomainEvent::ProjectUpserted { project, at: now() }),
    );
    let backend = render(&m, 120, 36);
    let buffer = backend.buffer();
    let red = Some(Color::Rgb(255, 0, 0));
    let fg = |x: u16, y: u16| Some(buffer[(x, y)].fg);
    // The header's first two cells, inside the room's margin.
    assert_eq!((fg(1, 1), fg(2, 1)), (red, red), "the header's icon");
    assert_ne!(fg(3, 1), red);
    // The overview, under the header and the tabs: 16 by 8 for a square.
    assert_eq!((fg(1, 5), fg(16, 12)), (red, red), "the overview's logo");
    assert_ne!(fg(17, 5), red);
    let shown = screen(&m);
    assert!(!shown.contains(wordmark), "the logo stands in for the name");
    assert!(
        shown.contains("A terminal command center"),
        "beside the README"
    );
}

#[tokio::test(start_paused = true)]
async fn each_tab_120x36() {
    let mut m = in_ground_control();
    with_tables(&mut m).await;
    insta::assert_snapshot!("tab_overview_120x36", render(&m, 120, 36));
    press(&mut m, "gt");
    insta::assert_snapshot!("tab_agents_120x36", render(&m, 120, 36));
    press(&mut m, "gt");
    for name in ["issues", "workflows", "environments", "secrets"] {
        insta::assert_snapshot!(format!("tab_{name}_120x36"), render(&m, 120, 36));
        press(&mut m, "]");
    }
    press(&mut m, "gt");
    insta::assert_snapshot!("tab_linear_120x36", render(&m, 120, 36));
    press(&mut m, "gt");
    insta::assert_snapshot!("tab_settings_120x36", render(&m, 120, 36));
}

#[tokio::test(start_paused = true)]
async fn a_narrow_overview_stacks_its_cards_70x30() {
    let mut m = in_ground_control();
    with_tables(&mut m).await;
    update(
        &mut m,
        Msg::Resize {
            width: 70,
            height: 30,
        },
    );
    insta::assert_snapshot!(render(&m, 70, 30));
}

/// What ground-control's agents spent in the week to `now`: mostly
/// Opus, some of it for features.
fn spend() -> DomainEvent {
    use gc_backend::domain::cost::{Bucket, Family, Spend, Usage};
    let today: jiff::civil::Date = "2026-10-16".parse().unwrap();
    let mut spend = Spend::new(today);
    let usage = |output: u64| Usage {
        input: output / 100,
        output,
        cache_write_5m: output,
        cache_write_1h: output * 2,
        cache_read: output * 30,
    };
    let opus = [
        100_000, 200_000, 500_000, 300_000, 700_000, 600_000, 200_000,
    ];
    for (ago, output) in (0..7).rev().zip(opus) {
        let day = today - jiff::Span::new().days(ago);
        let bucket = |family, feature: Option<&str>| Bucket {
            day,
            family,
            feature: feature.map(String::from),
        };
        spend.add(bucket(Family::Opus, None), usage(output));
        spend.add(bucket(Family::Sonnet, None), usage(output / 6));
        spend.add(bucket(Family::Haiku, Some("HGR-264")), usage(output / 2));
    }
    for (feature, output) in [
        ("HGR-274", 400_000),
        ("HGR-263", 130_000),
        ("HGR-264", 120_000),
        ("HGR-265", 90_000),
        ("HGR-266", 60_000),
        ("HGR-267", 30_000),
        ("HGR-268", 20_000),
    ] {
        let bucket = Bucket {
            day: today - jiff::Span::new().days(9),
            family: Family::Opus,
            feature: Some(feature.into()),
        };
        spend.add(bucket, usage(output));
    }
    DomainEvent::SpendChanged {
        project: ProjectId::new("ground-control"),
        spend: Box::new(spend),
        at: now(),
    }
}

#[tokio::test(start_paused = true)]
async fn the_overview_says_what_the_project_cost_120x40() {
    let mut m = in_ground_control();
    with_tables(&mut m).await;
    update(
        &mut m,
        Msg::Resize {
            width: 120,
            height: 40,
        },
    );
    update(&mut m, Msg::Domain(spend()));
    insta::assert_snapshot!(render(&m, 120, 40));
}

/// A connector of notes, with one page about projects: a sidebar on
/// each side, the right one always showing where the notes come from.
fn notes() -> Plug {
    Plug {
        name: "notes".into(),
        title: "Notes".into(),
        pages: vec![PageSpec {
            id: PageId::new("notes.about"),
            label: "About".into(),
            about: SubjectKind::Project,
            keys: None,
            left: Some(Sidebar::default()),
            right: Some(Sidebar {
                blocks: vec![Block::Pairs {
                    title: Some("Source".into()),
                    pairs: vec![PagePair {
                        label: "from".into(),
                        value: Value::Text("notes.md".into()),
                    }],
                }],
            }),
        }],
        ..Plug::default()
    }
}

/// What the notes connector reports about ground-control.
fn notes_page() -> DomainEvent {
    let item = |level, text: &str| Item {
        level,
        text: text.into(),
    };
    DomainEvent::Page {
        subject: Subject::Project(ProjectId::new("ground-control")),
        page: PageId::new("notes.about"),
        content: PageContent {
            main: vec![
                Block::Text {
                    title: Some("Summary".into()),
                    markdown: "A **terminal** command center.".into(),
                },
                Block::List {
                    title: Some("Open".into()),
                    items: vec![
                        item(PageLevel::Alert, "release.yml failed"),
                        item(PageLevel::Decision, "deploy to production?"),
                    ],
                },
            ],
            left: vec![Block::List {
                title: Some("Sections".into()),
                items: vec![item(PageLevel::Info, "overview")],
            }],
            right: vec![Block::Pairs {
                title: Some("Status".into()),
                pairs: vec![PagePair {
                    label: "state".into(),
                    value: Value::Status {
                        tone: Tone::Good,
                        text: "fresh".into(),
                    },
                }],
            }],
        },
        at: now(),
    }
}

#[test]
fn a_connectors_page_shows_what_it_declared_and_what_it_reported() {
    let mut m = in_ground_control();
    plug(&mut m, notes());
    update(&mut m, Msg::Domain(notes_page()));
    // Overview, Agents, GitHub, Linear, then the notes.
    press(&mut m, "gtgtgtgt");
    assert_eq!(tab_name(&m).as_deref(), Some("notes.about"));
    let screen = format!("{}", render(&m, 120, 36));
    for shown in [
        "Summary",
        "A terminal command center.",
        "release.yml failed",
        "deploy to production?",
        "Sections",
        "overview",
        "Source",
        "notes.md",
        "Status",
        "fresh",
    ] {
        assert!(screen.contains(shown), "{shown:?} is on screen:\n{screen}");
    }
    let narrow = format!("{}", render(&m, 50, 36));
    assert!(narrow.contains("Summary"), "the main region stays");
    for gone in ["Sections", "Source"] {
        assert!(!narrow.contains(gone), "{gone:?} gives way:\n{narrow}");
    }
}

#[test]
fn a_page_nothing_was_reported_for_says_so() {
    let mut m = in_ground_control();
    plug(&mut m, notes());
    press(&mut m, "gtgtgtgt");
    let screen = format!("{}", render(&m, 120, 36));
    assert!(screen.contains("nothing here"));
    assert!(
        screen.contains("notes.md"),
        "what the sidebar always shows, shows"
    );
    assert!(
        !screen.contains("Sections"),
        "a sidebar with nothing in it goes"
    );
}

#[tokio::test(start_paused = true)]
async fn a_narrow_project_keeps_its_header_short_80x24() {
    let mut m = in_ground_control();
    with_tables(&mut m).await;
    update(
        &mut m,
        Msg::Resize {
            width: 80,
            height: 24,
        },
    );
    press(&mut m, "gtgt");
    insta::assert_snapshot!(render(&m, 80, 24));
}

fn key_code(model: &mut Model, code: KeyCode) {
    update(model, Msg::Key(KeyEvent::from(code)));
}

#[test]
fn space_opens_the_switcher_and_enter_goes_to_the_best_match() {
    let mut m = lobby(120, 36);
    press(&mut m, " ");
    assert!(m.switcher_open());
    press(&mut m, "cm");
    key_code(&mut m, KeyCode::Enter);
    assert!(!m.switcher_open());
    assert_eq!(m.screen(), &Screen::Room(project("claude-mesh")));
}

#[test]
fn the_switcher_offers_new_direct_conversations() {
    let mut m = lobby(120, 36);
    press(&mut m, " duncan");
    key_code(&mut m, KeyCode::Enter);
    let duncan =
        gc_backend::domain::room::DirectId::between(fixtures::me(), MemberId::new("duncan"));
    assert_eq!(m.screen(), &Screen::Room(Room::Direct(duncan)));
}

#[test]
fn esc_closes_the_switcher_where_you_were_and_keys_move_the_selection() {
    let mut m = lobby(120, 36);
    press(&mut m, " ");
    key_code(&mut m, KeyCode::Down);
    key_code(&mut m, KeyCode::Down);
    key_code(&mut m, KeyCode::Up);
    key_code(&mut m, KeyCode::Enter);
    assert_eq!(
        m.screen(),
        &Screen::Room(project("claude-mesh")),
        "the second room in navigator order"
    );
    press(&mut m, " zzz");
    key_code(&mut m, KeyCode::Esc);
    assert!(!m.switcher_open());
    assert_eq!(m.screen(), &Screen::Room(project("claude-mesh")));
}

#[test]
fn switcher_120x36() {
    let mut m = lobby(120, 36);
    press(&mut m, " gro");
    insta::assert_snapshot!(render(&m, 120, 36));
}

#[test]
fn metrics_count_commands_events_and_frames_and_show_on_slash_metrics() {
    let mut m = in_ground_control();
    let before = m.metrics().clone();
    assert_eq!(before.events.get("snapshot"), Some(&1));
    send(&mut m, "hello");
    esc(&mut m);
    assert_eq!(m.metrics().commands, before.commands + 1);
    update(&mut m, Msg::Drawn(std::time::Duration::from_millis(4)));
    assert_eq!(m.metrics().frames, 1);
    write(&mut m, "/metrics");
    let screen = format!("{:?}", render(&m, 120, 36).buffer());
    assert!(screen.contains("metrics") && screen.contains("connectors"));
    esc(&mut m);
    let screen = format!("{:?}", render(&m, 120, 36).buffer());
    assert!(!screen.contains("uptime"), "Esc closes it");
}

#[test]
fn an_action_with_a_form_asks_it_first() {
    let mut m = in_ground_control();
    let effects = send(&mut m, "/gh run");
    assert_eq!(effects, vec![], "nothing sent yet");
    assert!(m.form_open(), "status: {:?}", m.status());
}

#[test]
fn the_form_sends_its_answers_with_the_action() {
    let mut m = in_ground_control();
    send(&mut m, "/gh run");
    key_code(&mut m, KeyCode::Right);
    key_code(&mut m, KeyCode::Tab);
    for _ in 0..4 {
        key_code(&mut m, KeyCode::Backspace);
    }
    press(&mut m, "dev");
    key_code(&mut m, KeyCode::Tab);
    press(&mut m, " ");
    let effects = update(&mut m, Msg::Key(KeyEvent::from(KeyCode::Enter)));
    let Some(Effect::Send(Command::Invoke { action, context })) = effects.first() else {
        panic!("expected an invoke, got {effects:?}");
    };
    assert_eq!(action.to_string(), "github.workflow.run");
    assert_eq!(context.project, Some(ProjectId::new("ground-control")));
    let answers: Vec<(&str, &str)> = context
        .answers
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    assert_eq!(
        answers,
        [
            ("branch", "dev"),
            ("dry_run", "false"),
            ("workflow", "ci.yml")
        ]
    );
    assert!(!m.form_open());
}

#[test]
fn a_required_field_left_empty_keeps_the_form_open_and_esc_cancels() {
    let mut m = in_ground_control();
    send(&mut m, "/gh run");
    key_code(&mut m, KeyCode::Tab);
    for _ in 0..4 {
        key_code(&mut m, KeyCode::Backspace);
    }
    assert_eq!(
        update(&mut m, Msg::Key(KeyEvent::from(KeyCode::Enter))),
        vec![]
    );
    assert!(m.form_open());
    let screen = format!("{:?}", render(&m, 120, 36).buffer());
    assert!(screen.contains("Branch can't be empty"));
    key_code(&mut m, KeyCode::Esc);
    assert!(!m.form_open(), "Esc cancels, nothing sent");
}

#[test]
fn form_120x36() {
    let mut m = in_ground_control();
    send(&mut m, "/gh run");
    insta::assert_snapshot!(render(&m, 120, 36));
}

fn deploy_question() -> gc_backend::domain::form::Question {
    use gc_backend::domain::form::{Field, FormSpec, Question};
    Question {
        id: gc_backend::domain::id::QuestionId::new("github.deploy-39-airshell"),
        connector: "github".into(),
        title: "Deploy airshell #39 to production?".into(),
        project: Some(gc_backend::domain::id::ProjectId::new("airshell")),
        form: FormSpec {
            fields: vec![Field::choice("deploy", "Deploy", &["now", "hold"])],
        },
    }
}

#[test]
fn a_question_says_so_and_a_opens_it_and_enter_answers_the_connector() {
    let mut m = lobby(120, 36);
    update(&mut m, Msg::Domain(DomainEvent::Asked(deploy_question())));
    assert_eq!(
        m.status(),
        Some(&gc_app::Status::Info(
            "github asks: Deploy airshell #39 to production? · A to answer".into()
        ))
    );
    press(&mut m, "A");
    assert!(m.form_open());
    key_code(&mut m, KeyCode::Right);
    let effects = update(&mut m, Msg::Key(KeyEvent::from(KeyCode::Enter)));
    let Some(Effect::Send(Command::Answer {
        question,
        connector,
        answers,
    })) = effects.first()
    else {
        panic!("expected an answer, got {effects:?}");
    };
    assert_eq!(question.to_string(), "github.deploy-39-airshell");
    assert_eq!(connector, "github");
    assert_eq!(answers.get("deploy").map(String::as_str), Some("hold"));
}

#[test]
fn with_nothing_waiting_a_says_so() {
    let mut m = Model::new(Theme::default(), "0.1.0", fixtures::me(), now());
    update(
        &mut m,
        Msg::Resize {
            width: 120,
            height: 36,
        },
    );
    press(&mut m, "A");
    assert!(!m.form_open());
    assert_eq!(
        m.status(),
        Some(&gc_app::Status::Info("nothing waiting for you".into()))
    );
}

/// A new permission request from rooms, as an agent's connector posts it.
fn new_request(id: u64) -> DomainEvent {
    use gc_backend::domain::message::{Content, Message, PermissionRequest, PermissionState};
    DomainEvent::Posted(Message {
        id: MessageId::new(10_000 + id),
        at: now(),
        about: About::Project(ProjectId::new("ground-control")),
        content: Content::Permission(PermissionRequest {
            id: PermissionId::new(id),
            from: MemberId::new("rooms"),
            tool: "Bash".into(),
            summary: "cargo test -p gc-app".into(),
            state: PermissionState::Pending,
        }),
    })
}

#[test]
fn a_new_request_pops_up_and_y_approves_it() {
    let mut m = lobby(120, 36);
    update(&mut m, Msg::Domain(new_request(77)));
    assert!(m.form_open(), "it asks at once");
    let screen = format!("{:?}", render(&m, 120, 36).buffer());
    assert!(screen.contains("rooms asks to use Bash"), "titled");
    let screen = format!("{:?}", render(&m, 120, 36).buffer());
    assert!(
        screen.contains("cargo test -p gc-app"),
        "what it's for, in a line"
    );
    assert_eq!(
        press(&mut m, "y"),
        vec![Effect::Send(Command::Resolve {
            permission: PermissionId::new(77u64),
            decision: Decision::Approve,
        })]
    );
    assert!(!m.form_open());
}

#[test]
fn a_request_never_takes_the_keyboard_while_you_write() {
    let mut m = in_ground_control();
    press(&mut m, "ihalf a sente");
    update(&mut m, Msg::Domain(new_request(78)));
    assert!(!m.form_open(), "no popup while writing");
    assert_eq!(m.draft(), "half a sente");
    assert_eq!(
        m.status(),
        Some(&gc_app::Status::Info(
            "rooms asks to use Bash · A to answer".into()
        ))
    );
    esc(&mut m);
    let oldest = request_of(&m, "tail-fix");
    press(&mut m, "A");
    assert!(m.form_open(), "A opens the oldest waiting");
    assert_eq!(
        press(&mut m, "n"),
        vec![Effect::Send(Command::Resolve {
            permission: oldest,
            decision: Decision::Deny,
        })]
    );
}

#[test]
fn the_note_about_a_request_goes_once_it_is_decided() {
    let mut m = in_ground_control();
    press(&mut m, "i");
    update(&mut m, Msg::Domain(new_request(79)));
    assert!(m.status().is_some(), "announced while you write");
    update(
        &mut m,
        Msg::Domain(DomainEvent::PermissionResolved {
            permission: PermissionId::new(79u64),
            decision: Decision::Deny,
        }),
    );
    assert_eq!(
        m.status(),
        None,
        "decided elsewhere, nothing left to answer"
    );
}

#[test]
fn one_overlay_at_a_time_the_one_on_top_takes_the_keys() {
    let mut m = lobby(120, 36);
    press(&mut m, "?");
    assert!(m.help_open());
    press(&mut m, " ");
    assert!(m.switcher_open());
    assert!(!m.help_open(), "the switcher replaced the keys");
    key_code(&mut m, KeyCode::Esc);
    write(&mut m, "/metrics");
    press(&mut m, "?");
    assert!(m.help_open());
    let screen = format!("{:?}", render(&m, 120, 36).buffer());
    assert!(!screen.contains("uptime"), "metrics closed under the keys");
    update(&mut m, Msg::Domain(new_request(79)));
    assert!(!m.form_open(), "a request waits while something is open");
}

#[test]
fn details_go_to_the_request_in_its_room() {
    let mut m = lobby(120, 36);
    update(&mut m, Msg::Domain(new_request(80)));
    press(&mut m, "d");
    assert!(!m.form_open(), "the popup gives way to the room");
    assert_eq!(m.screen(), &Screen::Room(project("ground-control")));
    assert_eq!(m.focus(), Panel::Feed);
    assert_eq!(m.selected_message(), Some(&MessageId::new(10_080u64)));
    let permission = PermissionId::new(80u64);
    assert_eq!(
        press(&mut m, "a"),
        vec![Effect::Send(Command::Resolve {
            permission,
            decision: Decision::Approve,
        })],
        "and a answers it there"
    );
}

/// A message from liet in ground-control, far taller than any feed, and
/// its text.
fn long_message() -> (DomainEvent, String) {
    use gc_backend::domain::message::{Chat, Content, Message};
    let text = std::iter::once(
        "Here is the whole plan, since it doesn't fit the feed: every step, \
         in order, with what each one checks before the next starts."
            .to_string(),
    )
    .chain((1..=60).map(|n| format!("step {n}: check it")))
    .chain(["the end of the plan".to_string()])
    .collect::<Vec<_>>()
    .join("\n");
    let posted = DomainEvent::Posted(Message {
        id: MessageId::new(20_000u64),
        at: now(),
        about: About::Project(ProjectId::new("ground-control")),
        content: Content::Chat(Chat {
            from: MemberId::new("liet"),
            text: text.clone(),
            mentions: Vec::new(),
        }),
    });
    (posted, text)
}

/// What the screen shows, as one string to search.
fn screen(model: &Model) -> String {
    format!("{:?}", render(model, 120, 36).buffer())
}

#[test]
fn enter_on_a_cut_message_opens_it_whole_and_esc_closes_it() {
    let mut m = in_ground_control();
    to_agents(&mut m);
    let (posted, text) = long_message();
    update(&mut m, Msg::Domain(posted));
    press(&mut m, "G");
    let feed = screen(&m);
    assert!(feed.contains("enter to read"), "the feed cuts it");
    assert!(!feed.contains("the end of the plan"), "and hides the end");

    enter(&mut m);
    assert_eq!(
        m.reading().map(|(_, t)| t),
        Some(text.as_str()),
        "all of it"
    );
    insta::assert_snapshot!(render(&m, 120, 36));
    press(&mut m, "G");
    assert!(
        screen(&m).contains("the end of the plan"),
        "G scrolls to the end"
    );

    esc(&mut m);
    assert_eq!(m.reading(), None);
    assert_eq!(
        m.screen(),
        &Screen::Room(project("ground-control")),
        "esc closes the reader, not the room"
    );
}

#[test]
fn the_reader_scrolls_with_j_k_and_ctrl_d_and_q_closes_it() {
    let mut m = in_ground_control();
    to_agents(&mut m);
    let (posted, _) = long_message();
    update(&mut m, Msg::Domain(posted));
    press(&mut m, "G");
    enter(&mut m);
    let top = screen(&m);
    assert!(top.contains("Here is the whole plan"));
    press(&mut m, "jj");
    assert!(
        !screen(&m).contains("Here is the whole plan"),
        "j scrolls down"
    );
    press(&mut m, "kk");
    assert_eq!(screen(&m), top, "k scrolls back up");
    ctrl(&mut m, 'd');
    assert!(!screen(&m).contains("step 1:"), "ctrl-d goes half a page");
    ctrl(&mut m, 'u');
    assert_eq!(screen(&m), top, "ctrl-u comes back");
    press(&mut m, "q");
    assert_eq!(m.reading(), None, "q closes it too");
    assert_eq!(m.screen(), &Screen::Room(project("ground-control")));
}

/// Liet's report in markdown, as agents write: a heading, emphasis, code,
/// a list, a table, a code block and a quote.
fn markdown_message() -> DomainEvent {
    use gc_backend::domain::message::{Chat, Content, Message};
    let text = [
        "## Room screen",
        "The feed is **done**; `cargo test` passes on *every* machine.",
        "",
        "- presenters build the rows",
        "- the widget only draws them, wrapping each to the column it has",
        "",
        "| host | tests |",
        "|---|--:|",
        "| arrakis | 412 |",
        "| caladan | 409 |",
        "",
        "```sh",
        "cargo test --workspace",
        "```",
        "> Ship it.",
    ]
    .join("\n");
    DomainEvent::Posted(Message {
        id: MessageId::new(20_001u64),
        at: now(),
        about: About::Project(ProjectId::new("ground-control")),
        content: Content::Chat(Chat {
            from: MemberId::new("liet"),
            text,
            mentions: Vec::new(),
        }),
    })
}

#[test]
fn an_agents_markdown_renders_in_the_feed_and_the_reader() {
    let mut m = in_ground_control();
    to_agents(&mut m);
    update(&mut m, Msg::Domain(markdown_message()));
    let feed = screen(&m);
    assert!(
        feed.contains("The feed is done; cargo test passes"),
        "{feed}"
    );
    assert!(!feed.contains("**"), "no marks left: {feed}");
    insta::assert_snapshot!("markdown_in_the_feed_120x36", render(&m, 120, 36));

    press(&mut m, "G");
    enter(&mut m);
    insta::assert_snapshot!("markdown_in_the_reader_120x36", render(&m, 120, 36));
}

#[test]
fn ending_a_session_needs_the_agent_selected_in_the_members_bar() {
    use gc_backend::claude::{Claude, Held};
    use gc_backend::domain::id::HostId;

    let mut m = lobby(120, 36);
    let held = Held::new(
        "/nowhere",
        HostId::new("arrakis"),
        [],
        MemberId::new("pedro"),
    );
    plug(&mut m, describe(&Claude::new("/nowhere", held, None, None)));
    select(&mut m, &project("claude-mesh"));
    enter(&mut m);
    assert_eq!(
        write(&mut m, "/claude end"),
        vec![],
        "from the chat, nothing ends"
    );
    assert!(
        matches!(m.status(), Some(gc_app::Status::Info(s)) if s.contains("select it in the members bar")),
        "{:?}",
        m.status()
    );
}

/// The id of the group room `council`.
fn council() -> gc_backend::domain::id::GroupId {
    gc_backend::domain::id::GroupId::new("!council:pplanel.dev")
}

/// The fixture lobby with the group room `council` in it, of pedro, liet,
/// thufir and duncan, holding one line from liet.
fn lobby_with_council(width: u16, height: u16) -> Model {
    use gc_backend::domain::message::{Chat, Content, Message};
    use gc_backend::domain::room::Group;
    let mut m = lobby(width, height);
    update(
        &mut m,
        Msg::Domain(DomainEvent::GroupUpserted {
            group: Group {
                id: council(),
                name: "council".into(),
                members: ["pedro", "liet", "thufir", "duncan"]
                    .into_iter()
                    .map(MemberId::new)
                    .collect(),
            },
            at: now(),
        }),
    );
    update(
        &mut m,
        Msg::Domain(DomainEvent::Posted(Message {
            id: MessageId::new(30_000u64),
            at: now(),
            about: About::Group(council()),
            content: Content::Chat(Chat {
                from: MemberId::new("liet"),
                text: "the council meets at noon".into(),
                mentions: Vec::new(),
            }),
        })),
    );
    m
}

#[test]
fn lobby_with_a_group_room_120x36() {
    insta::assert_snapshot!(render(&lobby_with_council(120, 36), 120, 36));
}

#[test]
fn group_room_120x36() {
    let mut m = lobby_with_council(120, 36);
    select(&mut m, &Room::Group(council()));
    enter(&mut m);
    assert_eq!(m.screen(), &Screen::Room(Room::Group(council())));
    insta::assert_snapshot!(render(&m, 120, 36));
}

#[test]
fn the_switcher_lists_a_group_room_and_writing_in_it_posts_to_the_group() {
    let mut m = lobby_with_council(120, 36);
    press(&mut m, " council");
    let shown = screen(&m);
    assert!(
        shown.contains("council") && shown.contains("room"),
        "the switcher lists the group with its kind"
    );
    key_code(&mut m, KeyCode::Enter);
    assert_eq!(m.screen(), &Screen::Room(Room::Group(council())));
    assert_eq!(
        send(&mut m, "see you there"),
        vec![Effect::Send(Command::Post {
            about: About::Group(council()),
            text: "see you there".into(),
        })]
    );
}
