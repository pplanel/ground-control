//! What the app knows and shows.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crokey::KeyCombination;
use gc_domain::action::Capabilities;
use gc_domain::channel::Policy;
use gc_domain::id::{ActionId, MemberId, MessageId, PageId, PermissionId, ProjectId};
use gc_domain::message::{About, Content};
use gc_domain::page::PageSpec;
use gc_domain::plug::Plug;
use gc_domain::room::Room;
use gc_domain::settings::{Key, Settings};
use gc_domain::signal::{SignalSpec, SubjectKind};
use gc_domain::{Command, World};
use gc_ui::Theme;
use gc_ui::logo::Logo;
use gc_ui::picture::Graphics;
use jiff::Timestamp;
use ratatui::layout::Rect;
use ratatui_textarea::TextArea;

use crate::complete::Completion;
use crate::form::OpenForm;
use crate::inspector::Inspector;
use crate::metrics::Metrics;
use crate::nav::{self, Panel};
use crate::pictures::Pictures;
use crate::reader::Reading;
use crate::registry::Registry;
use crate::switcher::Switcher;

/// Which vim mode the app is in.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Mode {
    /// Keys move and act.
    #[default]
    Normal,
    /// Keys edit the command bar.
    Insert,
}

/// Which screen is up.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Screen {
    /// Every project and room, and what belongs to no room.
    #[default]
    Lobby,
    /// One room.
    Room(Room),
}

/// A tab of a project's room, under its header.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ProjectTab {
    /// The project at a glance; where its room opens.
    #[default]
    Overview,
    /// Its agents: what they run, or their chat.
    Agents(AgentsPage),
    /// A plugged connector's tab, showing this one of its pages (such as
    /// GitHub's, on its workflows).
    Connector(PageId),
    /// The project's settings.
    Settings,
}

/// A page of a project's Agents tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentsPage {
    /// What its agents run: their sessions, subagents, background work
    /// and processes, and its worktrees. Where the tab opens.
    #[default]
    Runtime,
    /// Its members beside their chat.
    Chat,
}

impl AgentsPage {
    /// Every page, in the order the tab lists them.
    pub const ALL: [AgentsPage; 2] = [AgentsPage::Runtime, AgentsPage::Chat];

    /// How the tab's page row and the header name it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Runtime => "Runtime",
            Self::Chat => "Chat",
        }
    }
}

/// A one-line message on the bottom line, as vim shows after a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Something worth knowing, such as where text can't go.
    Info(String),
    /// Something went wrong, such as an unknown command.
    Error(String),
}

/// The whole UI state.
#[derive(Debug, Clone)]
pub struct Model {
    pub(crate) theme: Theme,
    pub(crate) logo: Logo,
    pub(crate) world: World,
    pub(crate) me: MemberId,
    pub(crate) now: Timestamp,
    pub(crate) mode: Mode,
    pub(crate) status: Option<Status>,
    /// The permission request the status line announces, so the line
    /// goes once it is decided.
    pub(crate) asking: Option<PermissionId>,
    /// Every action, its commands and its keys.
    pub(crate) registry: Registry,
    /// What the plugged connectors can do, together.
    pub(crate) capabilities: Capabilities,
    /// The signals the plugged connectors keep, in the order plugged.
    pub(crate) signals: Vec<SignalSpec>,
    /// The plugged connectors, in the order plugged.
    pub(crate) plugged: Vec<Plug>,
    /// The open project's tab; other rooms have none.
    pub(crate) project_tab: ProjectTab,
    /// The selected row of the open page's first table.
    pub(crate) selected_row: Option<usize>,
    /// The button with focus among the open page's, when they have
    /// focus; `None` puts it on the primary one.
    pub(crate) selected_button: Option<ActionId>,
    /// The command bar's input.
    pub(crate) bar: TextArea<'static>,
    /// A round of Tab completion under way in the bar.
    pub(crate) completion: Option<Completion>,
    /// Keys of a sequence typed so far, such as the first `g` of `gg`.
    pub(crate) pending: Vec<KeyCombination>,
    /// The terminal's size.
    pub(crate) terminal: Rect,
    pub(crate) focus: Panel,
    pub(crate) selected_room: Option<Room>,
    pub(crate) selected_message: Option<MessageId>,
    pub(crate) selected_member: Option<MemberId>,
    pub(crate) screen: Screen,
    /// Whether the keys overlay is open.
    pub(crate) help: bool,
    /// The room switcher, while it is open.
    pub(crate) switcher: Option<Switcher>,
    /// A connector's form, while it is open.
    pub(crate) form: Option<OpenForm>,
    /// What the app counts about itself.
    pub(crate) metrics: Metrics,
    /// Whether the metrics overlay is open.
    pub(crate) metrics_open: bool,
    /// A text open whole, such as a message the feed cut.
    pub(crate) reader: Option<Reading>,
    /// The selection's details: put away beside the page, or open over
    /// it.
    pub(crate) inspector: Inspector,
    /// When the app started, for its uptime.
    pub(crate) started: Timestamp,
    /// Your home directory, which paths under it are shown from (`~`).
    pub(crate) home: Option<PathBuf>,
    /// Projects' logos, made for the terminal.
    pub(crate) pictures: Pictures,
    /// Every setting, resolved; edited in the Settings tab.
    pub(crate) settings: Settings,
    /// The Agents page last shown in each project, which its tab
    /// reopens on when `agents.remember_page` is on.
    pub(crate) agents_pages: BTreeMap<ProjectId, AgentsPage>,
}

impl Model {
    /// A fresh app for `me`, in Normal mode, drawn with `theme`, showing
    /// `version`, with times shown relative to `now`.
    pub fn new(theme: Theme, version: &str, me: MemberId, now: Timestamp) -> Self {
        let logo = Logo::new(&theme, version);
        Self {
            theme,
            logo,
            world: World::default(),
            me,
            now,
            mode: Mode::default(),
            status: None,
            asking: None,
            registry: Registry::core(),
            capabilities: Capabilities::default(),
            signals: Vec::new(),
            plugged: Vec::new(),
            project_tab: ProjectTab::default(),
            selected_row: None,
            selected_button: None,
            bar: TextArea::default(),
            completion: None,
            pending: Vec::new(),
            terminal: Rect::default(),
            focus: Panel::default(),
            selected_room: None,
            selected_message: None,
            selected_member: None,
            screen: Screen::default(),
            help: false,
            switcher: None,
            form: None,
            metrics: Metrics::default(),
            metrics_open: false,
            reader: None,
            inspector: Inspector::default(),
            started: now,
            home: None,
            pictures: Pictures::default(),
            settings: Settings::default(),
            agents_pages: BTreeMap::new(),
        }
    }

    /// The same, drawing pictures (projects' logos) with `graphics`, as
    /// the terminal can; half blocks until then.
    pub fn with_graphics(mut self, graphics: Graphics) -> Self {
        self.pictures = Pictures::new(graphics);
        self.pictures.sync(&self.world);
        self
    }

    /// The same, with `settings` as read from their files, with this
    /// run's flags and defaults.
    pub fn with_settings(mut self, settings: Settings) -> Self {
        self.settings = settings;
        self
    }

    /// Every setting, as edited so far.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// What a channel may do with `command`, by the settings of the
    /// project it is about: a post's project, a request's or a
    /// question's, an action's. One about no project is held to the
    /// global settings.
    ///
    /// ```
    /// use gc_app::Model;
    /// use gc_domain::Command;
    /// use gc_domain::channel::{ActionClass, Channel};
    /// use gc_domain::id::{MemberId, ProjectId};
    /// use gc_domain::message::About;
    /// use gc_domain::settings::{Edit, Key, Scope, Settings, Value};
    /// use gc_ui::Theme;
    ///
    /// let airshell = ProjectId::new("airshell");
    /// let mut settings = Settings::default();
    /// let here = Scope::Project(airshell.clone());
    /// settings.apply(Edit::Set { scope: here, key: Key::MatrixMay, value: Value::List(vec![]) }).unwrap();
    /// let now = "2026-10-16T12:00:00Z".parse().unwrap();
    /// let model = Model::new(Theme::default(), "0.1.0", MemberId::new("pedro"), now)
    ///     .with_settings(settings);
    /// let post = |p: &str| Command::Post { about: About::Project(ProjectId::new(p)), text: "hi".into() };
    /// assert!(!model.policy_for(&post("airshell")).allows(Channel::Matrix, ActionClass::Post));
    /// assert!(model.policy_for(&post("nix-darwin")).allows(Channel::Matrix, ActionClass::Post));
    /// ```
    pub fn policy_for(&self, command: &Command) -> Policy {
        let project = match command {
            Command::Post { about, .. } => match about {
                About::Project(project) => Some(project.clone()),
                _ => None,
            },
            Command::Resolve { permission, .. } => {
                self.world
                    .all_messages()
                    .find_map(|m| match (&m.content, &m.about) {
                        (Content::Permission(r), About::Project(project))
                            if r.id == *permission =>
                        {
                            Some(project.clone())
                        }
                        _ => None,
                    })
            }
            Command::Answer { question, .. } => self
                .world
                .questions()
                .find(|q| q.id == *question)
                .and_then(|q| q.project.clone()),
            Command::Invoke { context, .. } => context.project.clone(),
        };
        self.settings.policy(project.as_ref())
    }

    /// The same, showing paths under `home` from `~`.
    pub fn with_home(mut self, home: impl Into<PathBuf>) -> Self {
        self.home = Some(home.into());
        self
    }

    /// Registers a plugged connector: its actions, so their commands and
    /// keys work and help lists them; its signals, so the screens show
    /// them; and what it can do. Whatever clashes with what is already
    /// there is left out and reported on the bottom line.
    pub fn plug(&mut self, plug: Plug) {
        self.capabilities = self.capabilities.union(plug.capabilities);
        self.signals.extend(plug.signals.iter().cloned());
        let mut problems = self.registry.plug(plug.actions.clone());
        problems.extend(self.registry.plug_pages(&plug.pages));
        let name = plug.name.clone();
        self.plugged.push(plug);
        if !problems.is_empty() {
            self.status = Some(Status::Error(format!("{name}: {}", problems.join("; "))));
        }
    }

    /// Every action, its commands and its keys.
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// Everything known so far.
    pub fn world(&self) -> &World {
        &self.world
    }

    /// The current mode.
    pub fn mode(&self) -> &Mode {
        &self.mode
    }

    /// The message on the bottom line, if any.
    pub fn status(&self) -> Option<&Status> {
        self.status.as_ref()
    }

    /// The panel with focus, among those on screen.
    pub fn focus(&self) -> Panel {
        self.panels().visible(self.focus)
    }

    /// The selected room in the navigator, if any.
    pub fn selected_room(&self) -> Option<&Room> {
        self.selected_room.as_ref()
    }

    /// The selected message in the feed, if any.
    pub fn selected_message(&self) -> Option<&MessageId> {
        self.selected_message.as_ref()
    }

    /// What the command bar holds.
    pub fn draft(&self) -> String {
        self.bar.lines().join("\n")
    }

    /// The screen that is up.
    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    /// The open project's page: the one its connector's tab shows, if
    /// that tab is up.
    pub fn page(&self) -> Option<&PageId> {
        match (&self.screen, &self.project_tab) {
            (Screen::Room(Room::Project(_)), ProjectTab::Connector(page)) => Some(page),
            _ => None,
        }
    }

    /// The open project's tab; `None` outside a project's room.
    pub fn project_tab(&self) -> Option<&ProjectTab> {
        match &self.screen {
            Screen::Room(Room::Project(_)) => Some(&self.project_tab),
            _ => None,
        }
    }

    /// Whether the screen shows a feed: the lobby's, a view's or a direct
    /// room's, or a project's on its Agents tab's Chat.
    pub(crate) fn shows_feed(&self) -> bool {
        matches!(
            self.project_tab(),
            None | Some(ProjectTab::Agents(AgentsPage::Chat))
        )
    }

    /// Whether the open project's Agents tab is up on its Runtime page.
    pub(crate) fn on_runtime(&self) -> bool {
        self.project_tab() == Some(&ProjectTab::Agents(AgentsPage::Runtime))
    }

    /// The page the Agents tab opens on in the project in play: Runtime,
    /// or with `agents.remember_page` on, the one last shown there.
    pub(crate) fn agents_opens_on(&self) -> AgentsPage {
        let project = self.project_in_play();
        if !self.settings.on(project.as_ref(), Key::AgentsRememberPage) {
            return AgentsPage::Runtime;
        }
        project
            .and_then(|p| self.agents_pages.get(&p).copied())
            .unwrap_or_default()
    }

    /// Puts `tab` up in the open project, remembering the Agents page
    /// it shows, if it is one.
    pub(crate) fn put_tab(&mut self, tab: ProjectTab) {
        if let (ProjectTab::Agents(page), Some(project)) = (&tab, self.project_in_play()) {
            self.agents_pages.insert(project, *page);
        }
        self.project_tab = tab;
    }

    /// Whether `a` and `b` are the same tab, whichever page each shows:
    /// a connector's by its connector, the Agents tab on either page.
    pub(crate) fn same_tab(&self, a: &ProjectTab, b: &ProjectTab) -> bool {
        match (a, b) {
            (ProjectTab::Connector(a), ProjectTab::Connector(b)) => {
                self.plug_of(a).map(|p| &p.name) == self.plug_of(b).map(|p| &p.name)
            }
            (ProjectTab::Agents(_), ProjectTab::Agents(_)) => true,
            _ => a == b,
        }
    }

    /// A project's tabs, in order: its overview, its agents (on the page
    /// they open on), a tab for each plugged connector with pages about
    /// projects (on its first one), and its settings.
    pub(crate) fn project_tabs(&self) -> Vec<ProjectTab> {
        let connectors = self.plugged.iter().filter_map(|plug| {
            Self::pages_of(plug)
                .first()
                .map(|t| ProjectTab::Connector(t.id.clone()))
        });
        std::iter::once(ProjectTab::Overview)
            .chain([ProjectTab::Agents(self.agents_opens_on())])
            .chain(connectors)
            .chain([ProjectTab::Settings])
            .collect()
    }

    /// The pages `plug` keeps about projects, which its tab shows one at
    /// a time, under the tab bar.
    pub(crate) fn pages_of(plug: &Plug) -> Vec<&PageSpec> {
        plug.pages
            .iter()
            .filter(|p| p.about == SubjectKind::Project)
            .collect()
    }

    /// The pages of the open project's tab, by title, and which one
    /// shows; fewer than two leave nothing to choose between, and the
    /// tab bar shows no row for them. Each kind of tab says here what
    /// its pages are, and in `tab_on_page` how to put one up.
    pub fn tab_pages(&self) -> (Vec<String>, usize) {
        match self.project_tab() {
            Some(ProjectTab::Connector(open)) => {
                let Some(plug) = self.plug_of(open) else {
                    return (Vec::new(), 0);
                };
                let pages = Self::pages_of(plug);
                let current = pages.iter().position(|p| p.id == *open).unwrap_or(0);
                (pages.iter().map(|p| p.label.clone()).collect(), current)
            }
            Some(ProjectTab::Agents(open)) => {
                let pages = AgentsPage::ALL.map(|p| p.label().to_string()).to_vec();
                let current = AgentsPage::ALL.iter().position(|p| p == open);
                (pages, current.unwrap_or(0))
            }
            _ => (Vec::new(), 0),
        }
    }

    /// The open project's tab showing its page at `index`, among
    /// [`Model::tab_pages`]; `None` when it has no such page.
    pub(crate) fn tab_on_page(&self, index: usize) -> Option<ProjectTab> {
        match self.project_tab()? {
            ProjectTab::Connector(open) => {
                let page = Self::pages_of(self.plug_of(open)?).get(index)?.id.clone();
                Some(ProjectTab::Connector(page))
            }
            ProjectTab::Agents(_) => AgentsPage::ALL.get(index).copied().map(ProjectTab::Agents),
            _ => None,
        }
    }

    /// The plugged connector that keeps `page`.
    pub(crate) fn plug_of(&self, page: &PageId) -> Option<&Plug> {
        self.plugged
            .iter()
            .find(|plug| plug.pages.iter().any(|p| p.id == *page))
    }

    /// The selected member in a room, if any.
    pub fn selected_member(&self) -> Option<&MemberId> {
        self.selected_member.as_ref()
    }

    /// Whether the keys overlay is open.
    pub fn help_open(&self) -> bool {
        self.help
    }

    /// What the app has counted about itself.
    pub fn metrics(&self) -> &Metrics {
        &self.metrics
    }

    /// Whether anything is open over the screen: a form, the switcher,
    /// the keys, the metrics, the reader or the details of the selection.
    pub fn overlay_open(&self) -> bool {
        self.form.is_some()
            || self.switcher.is_some()
            || self.help
            || self.metrics_open
            || self.reader.is_some()
            || self.inspector.open.is_some()
    }

    /// Closes whatever is open over the screen, so the one opening next is
    /// both on top and the one keys go to. One at a time.
    pub(crate) fn close_overlays(&mut self) {
        self.form = None;
        self.switcher = None;
        self.help = false;
        self.metrics_open = false;
        self.reader = None;
        self.inspector.open = None;
    }

    /// Whether a connector's form is open.
    pub fn form_open(&self) -> bool {
        self.form.is_some()
    }

    /// Whether the selection's details are open over the screen.
    pub fn inspecting(&self) -> bool {
        self.inspector.open.is_some()
    }

    /// What the reader shows, title and text, while it is open.
    pub fn reading(&self) -> Option<(&str, &str)> {
        self.reader
            .as_ref()
            .map(|r| (r.title.as_str(), r.text.as_str()))
    }

    /// Whether the room switcher is open.
    pub fn switcher_open(&self) -> bool {
        self.switcher.is_some()
    }

    /// The project an action runs on: the open project room's, or in the
    /// lobby, the selected project's.
    pub(crate) fn project_in_play(&self) -> Option<ProjectId> {
        let room = match &self.screen {
            Screen::Room(room) => Some(room),
            Screen::Lobby => self.selected_room.as_ref(),
        };
        match room {
            Some(Room::Project(project)) => Some(project.clone()),
            _ => None,
        }
    }

    /// The focusable panels, left to right. On a narrow screen only the
    /// focused one shows, but all of them stay reachable.
    pub(crate) fn panels(&self) -> nav::Layout {
        match (&self.screen, self.project_tab()) {
            (Screen::Lobby, _) => nav::Layout::new([Panel::Navigator, Panel::Feed]),
            // Members show beside a project's chat only.
            (Screen::Room(_), None | Some(ProjectTab::Agents(AgentsPage::Chat))) => {
                nav::Layout::new([Panel::Members, Panel::Feed])
            }
            // A connector's buttons take focus on the right of its tab.
            (Screen::Room(_), Some(ProjectTab::Connector(_)))
                if !crate::present::pages::buttons(self).is_empty() =>
            {
                nav::Layout::new([Panel::Feed, Panel::Buttons])
            }
            (Screen::Room(_), Some(_)) => nav::Layout::new([Panel::Feed]),
        }
    }
}
