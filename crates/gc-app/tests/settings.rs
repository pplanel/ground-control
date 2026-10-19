//! A project's Settings tab: every setting with its value and where it
//! comes from, edited in the form popup for this project or every one.

use gc_app::{Effect, Model, Msg, ProjectTab, Status, update, view};
use gc_backend::connector::describe_chat;
use gc_backend::domain::action::{ActionSpec, Scope as ActionScope};
use gc_backend::domain::channel::{ActionClass, Channel};
use gc_backend::domain::form::{Field, FormSpec};
use gc_backend::domain::id::{ActionId, ProjectId};
use gc_backend::domain::message::About;
use gc_backend::domain::plug::Plug;
use gc_backend::domain::room::Room;
use gc_backend::domain::settings::{Edit, Key, Scope, Settings, Source, Value};
use gc_backend::domain::{Command, DomainEvent};
use gc_backend::mock::{Responder, fixtures};
use gc_ui::Theme;
use jiff::Timestamp;
use pretty_assertions::assert_eq;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

fn now() -> Timestamp {
    "2026-10-16T12:00:00Z".parse().unwrap()
}

fn gc() -> ProjectId {
    ProjectId::new("ground-control")
}

fn here() -> Scope {
    Scope::Project(gc())
}

fn text(t: &str) -> Value {
    Value::Text(t.into())
}

/// The fixture world with `settings`, in ground-control's room on its
/// Settings tab.
fn on_settings(settings: Settings) -> Model {
    let mut m = Model::new(Theme::default(), "0.1.0", fixtures::me(), now())
        .with_home("/Users/pplanel")
        .with_settings(settings);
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
    m.plug(describe_chat(&Responder::new(
        fixtures::me(),
        &fixtures::events(now()),
    )));
    press(&mut m, "gg");
    for _ in 0..20 {
        if m.selected_room() == Some(&Room::Project(gc())) {
            break;
        }
        press(&mut m, "j");
    }
    code(&mut m, KeyCode::Enter);
    press(&mut m, "H");
    assert_eq!(m.project_tab(), Some(&ProjectTab::Settings));
    m
}

fn press(model: &mut Model, keys: &str) -> Vec<Effect> {
    keys.chars()
        .flat_map(|c| update(model, Msg::Key(KeyEvent::from(KeyCode::Char(c)))))
        .collect()
}

fn code(model: &mut Model, code: KeyCode) -> Vec<Effect> {
    update(model, Msg::Key(KeyEvent::from(code)))
}

/// Selects `key`'s row.
fn pick(model: &mut Model, key: Key) {
    press(model, "gg");
    let at = Key::ALL.iter().position(|k| *k == key).unwrap();
    for _ in 0..at {
        press(model, "j");
    }
}

fn render(model: &Model) -> String {
    let mut terminal = Terminal::new(TestBackend::new(120, 36)).unwrap();
    terminal.draw(|frame| view(model, frame)).unwrap();
    format!("{}", terminal.backend())
}

/// Settings with something at each level: every project's model,
/// this project's effort, and a flag for what Matrix may do.
fn layered() -> Settings {
    let mut settings = Settings::default().with_default(Key::Sources, text("~/src/pplanel"));
    settings
        .apply(Edit::Set {
            scope: Scope::Global,
            key: Key::ClaudeModel,
            value: text("sonnet"),
        })
        .unwrap();
    settings
        .apply(Edit::Set {
            scope: here(),
            key: Key::ClaudeEffort,
            value: text("high"),
        })
        .unwrap();
    settings.with_flag(
        Key::MatrixMay,
        Value::List(vec!["post".into(), "decide".into()]),
    )
}

#[test]
fn the_tab_shows_each_setting_and_where_it_comes_from_120x36() {
    let mut m = on_settings(layered());
    pick(&mut m, Key::ClaudeModel);
    insta::assert_snapshot!(render(&m));
}

#[test]
fn enter_edits_the_selected_setting_for_this_project() {
    let mut m = on_settings(layered());
    pick(&mut m, Key::ClaudeModel);
    code(&mut m, KeyCode::Enter);
    assert!(m.form_open());
    insta::assert_snapshot!("the_form_of_a_choice_120x36", render(&m));
    // sonnet, then fable.
    code(&mut m, KeyCode::Right);
    let effects = code(&mut m, KeyCode::Enter);
    assert!(!m.form_open());
    assert_eq!(
        effects,
        [Effect::Save(Edit::Set {
            scope: here(),
            key: Key::ClaudeModel,
            value: text("fable"),
        })]
    );
    let model = m.settings().get(Some(&gc()), Key::ClaudeModel);
    assert_eq!(
        (model.value, model.source),
        (Some(text("fable")), Source::Project)
    );
    assert!(render(&m).contains("this project"));
}

#[test]
fn reset_here_inherits_every_projects_value_again() {
    let mut m = on_settings(layered());
    pick(&mut m, Key::ClaudeEffort);
    code(&mut m, KeyCode::Enter);
    code(&mut m, KeyCode::Tab);
    // for this project, for every project, then reset here.
    code(&mut m, KeyCode::Right);
    code(&mut m, KeyCode::Right);
    let effects = code(&mut m, KeyCode::Enter);
    assert_eq!(
        effects,
        [Effect::Save(Edit::Reset {
            scope: here(),
            key: Key::ClaudeEffort,
        })]
    );
    assert_eq!(
        m.settings().get(Some(&gc()), Key::ClaudeEffort).source,
        Source::Default
    );
}

#[test]
fn what_matrix_may_do_is_toggled_and_holds_for_every_project() {
    let mut m = on_settings(Settings::default());
    let post = |p: &str| Command::Post {
        about: About::Project(ProjectId::new(p)),
        text: "hi".into(),
    };
    let decides = |m: &Model| {
        m.policy_for(&post("airshell"))
            .allows(Channel::Matrix, ActionClass::Decide)
    };
    assert!(!decides(&m));
    pick(&mut m, Key::MatrixMay);
    code(&mut m, KeyCode::Enter);
    // post, decide, save.
    code(&mut m, KeyCode::Tab);
    press(&mut m, " ");
    code(&mut m, KeyCode::Tab);
    code(&mut m, KeyCode::Right);
    let effects = code(&mut m, KeyCode::Enter);
    assert_eq!(
        effects,
        [Effect::Save(Edit::Set {
            scope: Scope::Global,
            key: Key::MatrixMay,
            value: Value::List(vec!["post".into(), "decide".into()]),
        })]
    );
    assert!(decides(&m), "for airshell too");
}

#[test]
fn a_flag_still_wins_and_the_bottom_line_says_so() {
    let mut m = on_settings(layered());
    pick(&mut m, Key::MatrixMay);
    code(&mut m, KeyCode::Enter);
    // post on, decide off: nothing.
    press(&mut m, " ");
    code(&mut m, KeyCode::Tab);
    press(&mut m, " ");
    let effects = code(&mut m, KeyCode::Enter);
    assert_eq!(effects.len(), 1);
    let Some(Status::Info(said)) = m.status() else {
        panic!("{:?}", m.status());
    };
    assert!(said.contains("a flag given at start wins"), "{said}");
    assert_eq!(
        m.settings().get(Some(&gc()), Key::MatrixMay).source,
        Source::Flag
    );
}

#[test]
fn a_working_copy_is_only_this_projects_and_cant_be_empty() {
    let mut m = on_settings(layered());
    pick(&mut m, Key::WorkingCopy);
    code(&mut m, KeyCode::Enter);
    for _ in 0..40 {
        code(&mut m, KeyCode::Backspace);
    }
    assert_eq!(code(&mut m, KeyCode::Enter), []);
    assert!(m.form_open(), "it stays, saying why");
    assert!(render(&m).contains("working_copy can't be empty"));
    press(&mut m, "~/code/gc");
    code(&mut m, KeyCode::Tab);
    // Only this project, or reset here: never every project.
    code(&mut m, KeyCode::Right);
    code(&mut m, KeyCode::Right);
    let effects = code(&mut m, KeyCode::Enter);
    assert_eq!(
        effects,
        [Effect::Save(Edit::Set {
            scope: here(),
            key: Key::WorkingCopy,
            value: text("~/code/gc"),
        })]
    );
    let Some(Status::Info(said)) = m.status() else {
        panic!("{:?}", m.status());
    };
    assert!(said.contains("starts again"), "{said}");
}

#[test]
fn sources_are_every_projects_only() {
    let mut m = on_settings(layered());
    pick(&mut m, Key::Sources);
    code(&mut m, KeyCode::Enter);
    for _ in 0..40 {
        code(&mut m, KeyCode::Backspace);
    }
    press(&mut m, "/srv");
    let effects = code(&mut m, KeyCode::Enter);
    assert_eq!(
        effects,
        [Effect::Save(Edit::Set {
            scope: Scope::Global,
            key: Key::Sources,
            value: text("/srv"),
        })]
    );
    assert_eq!(
        m.settings().working_copy(&gc(), None),
        Some("/srv/ground-control".into())
    );
}

#[test]
fn enter_with_nothing_selected_says_how_to_pick() {
    let mut m = on_settings(Settings::default());
    code(&mut m, KeyCode::Enter);
    assert!(!m.form_open());
    assert_eq!(
        m.status(),
        Some(&Status::Info("select a setting first: j and k move".into()))
    );
}

#[test]
fn a_settings_problem_shows_on_the_bottom_line() {
    let mut m = on_settings(Settings::default());
    update(&mut m, Msg::SettingsProblem("not saved: disk full".into()));
    assert_eq!(
        m.status(),
        Some(&Status::Error("settings: not saved: disk full".into()))
    );
}

#[test]
fn a_description_set_here_leads_the_overview() {
    let mut settings = Settings::default();
    settings
        .apply(Edit::Set {
            scope: here(),
            key: Key::Description,
            value: text("Mission control for agents."),
        })
        .unwrap();
    let mut m = on_settings(settings);
    press(&mut m, "L");
    assert_eq!(m.project_tab(), Some(&ProjectTab::Overview));
    assert!(render(&m).contains("Mission control for agents."));
}

#[test]
fn claude_news_form_starts_where_the_settings_say() {
    let mut settings = Settings::default();
    settings
        .apply(Edit::Set {
            scope: here(),
            key: Key::ClaudeModel,
            value: text("opus"),
        })
        .unwrap();
    let mut m = on_settings(settings);
    let new = ActionSpec {
        id: ActionId::new("claude.new"),
        summary: "start a Claude session here".into(),
        scope: ActionScope::Project,
        command: Some("claude new".into()),
        keys: None,
        form: Some(FormSpec {
            fields: vec![Field::choice("model", "Model", &["default", "opus"])],
        }),
        primary: false,
        icon: None,
    };
    m.plug(Plug {
        name: "claude".into(),
        actions: vec![new],
        ..Plug::default()
    });
    press(&mut m, "i/claude new");
    code(&mut m, KeyCode::Enter);
    assert!(m.form_open());
    let effects = code(&mut m, KeyCode::Enter);
    let [Effect::Send(Command::Invoke { context, .. })] = &effects[..] else {
        panic!("{effects:?}");
    };
    assert_eq!(
        context.answers.get("model").map(String::as_str),
        Some("opus")
    );
}
