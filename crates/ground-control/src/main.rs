//! Ground Control: a terminal command center shaped like a chat lobby.
//!
//! Every project is a room. Its center is the chat and feed, its side bars
//! show the agents working on it and the project's state, and tabs inside
//! the room manage Linear, GitHub issues, workflows, environments and
//! secrets. One level up, the lobby merges every room's feed and holds the
//! direct messages with coordinators and colleagues.
//!
//! This binary only wires the pieces together:
//!
//! ```text
//!   terminal ──keys──▶ ┌─────────┐ ──Effect──▶ runtime (this crate)
//!                      │ gc-app  │                 │
//!   gc-backend ─event─▶│ update  │ ◀──Command──────┘
//!   (mock, later       │ view    │──draws with──▶ gc-ui
//!    adapters)         └─────────┘
//!                           ▲
//!                       gc-domain: the shared vocabulary
//! ```
//!
//! - `gc-domain` holds projects, rooms, members and messages, with no I/O.
//! - `gc-backend` holds the connectors: integrations, each running as
//!   tasks of its own, that report domain events and carry commands out.
//! - `gc-app` keeps the state, decides, and lays out the screens.
//! - `gc-ui` draws view models in the charmtone theme.
//!
//! # Settings and flags
//!
//! Settings are kept in `~/.config/ground-control/settings.toml` (every
//! project's) and `projects.d/<name>.toml` (each project's own); see
//! `gc_backend::settings`. A value comes from a flag given for this run,
//! else the project's file, else the global file, else the default.
//! Flags that are settings too only count when given (on the command
//! line or by their variable), and win for this run without being
//! saved:
//!
//! - `--matrix-may` is `matrix.may`, for every project;
//! - `--sources` is `sources`, and so moves every working copy left to
//!   its default.
//!
//! `--project` doesn't layer: it lists the projects to show, as the
//! `projects` file does when it isn't given; a project with a settings
//! file of its own is listed too, then.

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

mod install;
mod term;

use clap::{Parser, ValueEnum};
use color_eyre::Result;
use futures::StreamExt;
use gc_app::nav::Direction;
use gc_app::{Effect, Model, Msg, update, view};
use gc_backend::claude::{Claude, ClaudeSessions, Held, Peers};
use gc_backend::connector::{
    Outbox, Plugged, Stamper, Submission, spawn, spawn_agents, spawn_chat, spawn_chat_agents,
};
use gc_backend::cost::Costs;
use gc_backend::domain::id::{HostId, ProjectId};
use gc_backend::domain::message::About;
use gc_backend::domain::project::Project;
use gc_backend::domain::settings::{Edit, Key, MATRIX_MAX_TURNS, Settings, Source, Value};
use gc_backend::github::GhGithub;
use gc_backend::hooks::{self, AgentHooks};
use gc_backend::local::Local;
use gc_backend::matrix::{Config as MatrixConfig, Matrix};
use gc_backend::mock::{MockGithub, MockLinear, MockMesh, Responder, fixtures};
use gc_backend::permissions::{self, AgentPermissions};
use gc_backend::processes::{Processes, Roots};
use gc_backend::settings::{self, Loaded, Store};
use gc_ui::Theme;
use gc_ui::icons::Icons;
use gc_ui::motion::Motion;
use gc_ui::picture::Graphics;
use jiff::Timestamp;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{
    DisableFocusChange, EnableFocusChange, Event, EventStream, KeyEventKind,
};
use ratatui::crossterm::execute;
use ratatui_image::FontSize;
use ratatui_image::picker::{Picker, ProtocolType};
use tokio::sync::mpsc;
use tokio::time::{Instant, MissedTickBehavior};
use tracing_subscriber::EnvFilter;

/// How many backend events may wait before senders have to.
const BACKLOG: usize = 1024;
/// How often a transition draws a frame.
const FRAME: Duration = Duration::from_millis(16);
/// How often the clock moves on, for "4m ago" to stay true.
const CLOCK: Duration = Duration::from_secs(15);

/// How often the projects' working copies are read again, outside the
/// demo: their branch, commits ahead and behind, and changes.
const GIT_EVERY: Duration = Duration::from_secs(10);

/// How often the processes under agents are read, while there are
/// agents whose processes are known.
const PROCESSES_EVERY: Duration = Duration::from_secs(5);

/// How often the Claude transcripts are read again for what projects'
/// agents spent; only what was appended is read.
const COST_EVERY: Duration = Duration::from_secs(60);

/// Command-line options.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Args {
    /// Something to do instead of opening the app.
    #[command(subcommand)]
    command: Option<Sub>,

    /// Which icons to draw. `auto` uses Nerd Font glyphs when the terminal
    /// is known to render them (set `NERD_FONT=1` to force it) and plain
    /// Unicode otherwise, as over SSH.
    #[arg(long, value_enum, default_value_t = IconSet::Auto)]
    icons: IconSet,

    /// The demo: the scripted mock world, with its projects, Macs and
    /// agents, whose agents reply to what you write. Without it, Ground
    /// Control shows only what is real: this machine, you, the projects
    /// you list (`--project`), and the sessions, hooks, GitHub and Matrix
    /// plugged in.
    #[arg(long, env = "GROUND_CONTROL_DEMO")]
    demo: bool,

    /// The projects, comma-separated or repeated: each is the directory
    /// of the same name under `--sources` (or its `working_copy`
    /// setting), the GitHub repository of the same name, and, with
    /// Matrix, the room `#gc-<project>` (or its `matrix.room` setting).
    /// Default: the lines of `~/.config/ground-control/projects` (blank
    /// lines and `#` comments left out) and the projects with settings
    /// of their own. Ignored by the demo, which has its own.
    #[arg(
        long = "project",
        env = "GROUND_CONTROL_PROJECTS",
        value_name = "NAME",
        value_delimiter = ','
    )]
    projects: Vec<String>,

    /// How fast the mock's scripted time runs: 4 plays its replies, CI
    /// runs and agents' comings and goings four times as fast.
    #[arg(long, default_value_t = 1.0, value_parser = positive)]
    speed: f64,

    /// No transitions: screens change at once.
    #[arg(long)]
    reduced_motion: bool,

    /// Which GitHub to plug: the scripted mock, or the real one through
    /// the `gh` command (read when plugged and every two minutes; its
    /// actions change things on GitHub). Default: the mock in the demo,
    /// the real one otherwise.
    #[arg(long, value_enum)]
    github: Option<GithubSource>,

    /// Whose repositories the real GitHub reads: each project is the
    /// repository of the same name under this owner.
    #[arg(long, default_value = "pplanel")]
    github_owner: String,

    /// Follow Claude Code's sessions from this config directory (such as
    /// `~/.claude`): each project's newest session shows in its room.
    #[arg(long)]
    claude: Option<PathBuf>,

    /// Who the Claude Code agent is in the rooms, such as `liet`.
    #[arg(long, default_value = "claude")]
    claude_agent: String,

    /// Where the projects' working copies are: each project is the
    /// directory of the same name, unless its settings say otherwise.
    /// Given, it wins over the `sources` setting for this run. Default:
    /// the `sources` setting, else `~/src/pplanel` if it exists,
    /// otherwise `~/src`.
    #[arg(long)]
    sources: Option<PathBuf>,

    /// The Matrix homeserver where the project rooms also live, such as
    /// `https://imperium.tail81576.ts.net`. Off unless given and the
    /// appservice's token file exists.
    #[arg(long, env = "GROUND_CONTROL_MATRIX")]
    matrix: Option<String>,

    /// Where the Matrix appservice's `as_token` is, alone in the file.
    /// Default: `~/.config/ground-control/matrix-as-token`.
    #[arg(long, env = "GROUND_CONTROL_MATRIX_TOKEN_FILE")]
    matrix_token_file: Option<PathBuf>,

    /// The Matrix server name the users and room aliases end in.
    #[arg(long, default_value = "pplanel.dev")]
    matrix_server: String,

    /// You on Matrix: what this user writes in a project's Matrix room
    /// comes in as your line.
    #[arg(long, default_value = "@pplanel:pplanel.dev")]
    matrix_user: String,

    /// This machine's agents (such as `liet`) who take direct messages on
    /// Matrix: what you write them reaches the session held here with that
    /// name (`/claude new`, name `liet`), as yours, else their terminal
    /// session (`claude --name liet`), as from a peer. Repeat for each.
    #[arg(long = "matrix-dm", value_name = "AGENT")]
    matrix_dm: Vec<String>,

    /// What Matrix may do on your behalf, comma-separated or repeated:
    /// `post` (what you write in a project's Matrix room is your post
    /// there, heard by its agents) and `decide` (your ✅ or 👍, ❌ or 👎
    /// on a permission request shown there approves or denies it).
    /// Anything not listed is refused, whatever is asked on Matrix; it
    /// is set here or in the Settings tab only, never from Matrix.
    /// Without `decide`, requests are still shown there, saying to
    /// decide them in Ground Control. Given, the list wins over the
    /// `matrix.may` setting of every project for this run:
    /// `--matrix-may post,decide` for both. Default: the settings, which
    /// default to `post`.
    #[arg(
        long = "matrix-may",
        env = "GROUND_CONTROL_MATRIX_MAY",
        value_name = "WHAT",
        value_enum,
        value_delimiter = ','
    )]
    matrix_may: Vec<MatrixMay>,

    /// The program held Claude sessions run: `claude`, or a wrapper that
    /// sets the agent up, such as `claude-personal` (with its identity).
    #[arg(long = "claude-bin", default_value = "claude")]
    claude_bin: String,

    /// Where to write the log; how much goes in it follows `RUST_LOG`
    /// (`info` by default, `debug` for every command a connector takes).
    /// Default: `~/Library/Logs/ground-control.log`.
    #[arg(long)]
    log: Option<PathBuf>,
}

/// Sends tracing to `path` (or the default log), never to the screen the
/// app draws on. A log that can't be opened leaves logging off.
fn start_logging(path: Option<PathBuf>) -> Option<PathBuf> {
    let path = path.or_else(|| {
        std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join("Library/Logs/ground-control.log"))
    })?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok()?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .ok()?;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_writer(Mutex::new(file))
        .with_ansi(false)
        .with_env_filter(filter)
        .init();
    Some(path)
}

/// Runs an agent's hook: the step from standard input, recorded for the
/// app. Nothing it does can fail the agent.
fn record_step(agent: &str, event: Option<&str>) {
    // Sessions Ground Control holds report through their own stream;
    // through the hook too, they'd show twice and ask twice.
    if std::env::var_os("GROUND_CONTROL_HEADLESS").is_some() {
        return;
    }
    use std::io::Read as _;
    let mut stdin = String::new();
    // Hooks send a JSON object; a few megabytes is plenty.
    let _ = std::io::stdin().take(8 << 20).read_to_string(&mut stdin);
    if let Some(dir) = hooks::default_dir() {
        hooks::run(&dir, agent, event, &stdin, agent_process());
    }
    // Antigravity's CLI wants a JSON object back; empty changes nothing.
    if agent == "agy" {
        println!("{{}}");
    }
    // Claude Code is about to ask whether a tool may run: ask the app
    // first. No app, or no answer in time: say nothing, and Claude Code
    // asks in its terminal as always.
    let asking = serde_json::from_str::<serde_json::Value>(&stdin)
        .is_ok_and(|v| v["hook_event_name"] == "PermissionRequest");
    if agent == "claude" && asking {
        let decided = permissions::default_socket()
            .zip(permissions::request_from_hook(agent, &stdin))
            .and_then(|(socket, request)| permissions::ask(&socket, &request, PERMISSION_WAIT));
        if let Some(reply) = decided {
            println!("{}", permissions::claude_output(reply, &stdin));
        }
    }
}

/// How long the hook waits for a decision before Claude Code asks in its
/// own terminal instead.
const PERMISSION_WAIT: Duration = Duration::from_secs(45);

/// The agent's process: the hook's parent, or past the shells in
/// between when the agent runs hooks through `sh -c` (agy does), so the
/// app can tell a live session from a dead one.
fn agent_process() -> u32 {
    let ps = |pid: u32, field: &str| {
        std::process::Command::new("ps")
            .args(["-o", &format!("{field}="), "-p", &pid.to_string()])
            .output()
            .ok()
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let mut pid = std::os::unix::process::parent_id();
    for _ in 0..4 {
        let command = ps(pid, "comm").unwrap_or_default();
        let name = command
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .trim_start_matches('-');
        if !matches!(name, "sh" | "bash" | "zsh" | "dash" | "fish") {
            break;
        }
        match ps(pid, "ppid").and_then(|p| p.parse().ok()) {
            Some(parent) if parent > 1 => pid = parent,
            _ => break,
        }
    }
    pid
}

/// The projects outside the demo: `--project`, else the lines of
/// `~/.config/ground-control/projects` and the projects with settings of
/// their own, else none.
fn listed_projects(args: &Args, settings: &Settings) -> Vec<ProjectId> {
    let names = if args.projects.is_empty() {
        std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join(".config/ground-control/projects"))
            .and_then(|file| std::fs::read_to_string(file).ok())
            .map(|text| project_lines(&text))
            .unwrap_or_default()
            .into_iter()
            .chain(settings.projects().map(ToString::to_string))
            .collect()
    } else {
        args.projects.clone()
    };
    let mut projects: Vec<ProjectId> = Vec::new();
    for name in names {
        let project = ProjectId::new(name.trim());
        if !project.to_string().is_empty() && !projects.contains(&project) {
            projects.push(project);
        }
    }
    projects
}

/// The projects a projects file lists: one a line, without blank lines
/// and `#` comments.
fn project_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(|line| line.split('#').next().unwrap_or_default().trim())
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect()
}

/// The branch checked out in the working copy at `path`, from its
/// `.git/HEAD`: `None` for a detached head, a linked worktree or no
/// working copy there.
fn branch(path: &Path) -> Option<String> {
    let head = std::fs::read_to_string(path.join(".git/HEAD")).ok()?;
    head.trim()
        .strip_prefix("ref: refs/heads/")
        .map(String::from)
}

/// Where projects are by default: `~/src/pplanel` on the machine where
/// personal projects live under it, `~/src` elsewhere.
fn default_sources() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let personal = home.join("src/pplanel");
    if personal.is_dir() {
        personal
    } else {
        home.join("src")
    }
}

/// `path` as settings show it: from `~` when under `home`.
fn tilde(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// The settings in `store` (none without one), with this run's defaults
/// and the flags given, which win for this run; what couldn't be read
/// goes to the log, and comes back to be shown.
fn settings(args: &Args, store: Option<&Store>) -> (Settings, Vec<String>) {
    let Loaded { settings, problems } = store.map(Store::load).unwrap_or_default();
    for problem in &problems {
        tracing::warn!(%problem, "settings: left out");
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let home = home.as_deref();
    let mut settings =
        settings.with_default(Key::Sources, Value::Text(tilde(&default_sources(), home)));
    if let Some(sources) = &args.sources {
        settings = settings.with_flag(Key::Sources, Value::Text(tilde(sources, home)));
    }
    if !args.matrix_may.is_empty() {
        let may = args.matrix_may.iter().map(|m| m.name().to_string());
        settings = settings.with_flag(Key::MatrixMay, Value::List(may.collect()));
    }
    (settings, problems)
}

/// Claude Code's config directory, for the sessions Ground Control starts
/// and lists: `--claude`, else `$CLAUDE_CONFIG_DIR`, else the personal one
/// next to the personal projects (`~/src/pplanel/.claude`), else none
/// (Claude Code's default). Never left to chance on a machine where plain
/// `claude` is another account.
fn claude_config(args: &Args) -> Option<PathBuf> {
    args.claude
        .clone()
        .or_else(|| std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from))
        .or_else(|| {
            let personal = std::env::var_os("HOME")
                .map(PathBuf::from)?
                .join("src/pplanel/.claude");
            personal.is_dir().then_some(personal)
        })
}

/// Matrix, if set up: `--matrix` given and the token file there. What
/// keeps it off goes to the log, never the token.
fn matrix_config(args: &Args) -> Option<MatrixConfig> {
    let homeserver = args.matrix.as_deref()?;
    let token_file = args.matrix_token_file.clone().or_else(|| {
        std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join(".config/ground-control/matrix-as-token"))
    })?;
    match MatrixConfig::load(
        homeserver,
        &args.matrix_server,
        &token_file,
        &args.matrix_user,
    ) {
        Ok(Some(config)) => Some(config.with_direct(args.matrix_dm.clone(), claude_config(args))),
        Ok(None) => {
            tracing::warn!(file = %token_file.display(), "matrix: no token file, staying off");
            None
        }
        Err(e) => {
            tracing::warn!(error = %e, "matrix: staying off");
            None
        }
    }
}

/// This machine's short name, such as `arrakis`.
fn this_host() -> HostId {
    let name = std::process::Command::new("hostname")
        .arg("-s")
        .output()
        .ok()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_lowercase())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "localhost".into());
    HostId::new(name)
}

/// `name` with its first letter capital, as members are shown: `Liet`.
fn capitalized(name: &str) -> String {
    let mut chars = name.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// Parses a positive, finite number, for `--speed`.
fn positive(text: &str) -> Result<f64, String> {
    match text.parse::<f64>() {
        Ok(n) if n.is_finite() && n > 0.0 => Ok(n),
        _ => Err(format!("{text:?} isn't a positive number")),
    }
}

/// What `ground-control` can do besides opening the app.
#[derive(Debug, clap::Subcommand)]
enum Sub {
    /// Record an agent's step, for an agent's hook to run: reads the step
    /// from standard input and keeps the session's state where the app
    /// reads it. Never fails and prints nothing, so it can't get in the
    /// agent's way.
    Hook {
        /// Which agent: `claude`, `gemini`, `pi` or `agy`.
        agent: String,
        /// The step, for agents that don't put it in the input (pi).
        event: Option<String>,
    },
    /// Run a program kept by a holder of its own, outliving this command
    /// and the app: `ground-control hold claude-1 -- claude`.
    Hold {
        /// The holder's name.
        name: String,
        /// Where the program runs. Default: here.
        #[arg(long)]
        cwd: Option<PathBuf>,
        /// Columns, until someone attaches.
        #[arg(long, default_value_t = 120)]
        cols: u16,
        /// Rows, until someone attaches.
        #[arg(long, default_value_t = 40)]
        rows: u16,
        /// The program talks JSON lines through pipes (such as `claude -p
        /// --output-format stream-json`) rather than through a terminal.
        #[arg(long)]
        lines: bool,
        /// A line to write to the program's input as it starts.
        #[arg(long)]
        first: Option<String>,
        /// A variable for the program, KEY=VALUE; repeatable.
        #[arg(long)]
        env: Vec<String>,
        /// Be the holder, rather than start one (what `hold` runs).
        #[arg(long, hide = true)]
        inner: bool,
        /// The program and its arguments.
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Show a held program in this terminal; `ctrl-\` detaches.
    Attach {
        /// The holder's name.
        name: String,
    },
    /// List the held programs.
    Terms,
    /// Ask the terminal how it draws pictures and say so on standard
    /// error, for the app to run while it starts.
    #[command(hide = true)]
    Graphics,
    /// End a held program.
    Kill {
        /// The holder's name.
        name: String,
    },
    /// Hooks the agents on this machine into Ground Control.
    Hooks {
        /// What to do with them.
        #[command(subcommand)]
        action: HooksAction,
    },
}

/// What `ground-control hooks` does.
#[derive(Debug, clap::Subcommand)]
enum HooksAction {
    /// Add Ground Control's hook to Claude Code's settings, Gemini CLI's
    /// settings and pi's extensions, next to the hooks already there.
    Install {
        /// Claude Code's config directory. Default: `$CLAUDE_CONFIG_DIR`,
        /// or `~/.claude`.
        #[arg(long)]
        claude_config: Option<PathBuf>,
    },
}

/// The choice behind `--github`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum GithubSource {
    /// The scripted mock.
    Mock,
    /// GitHub through `gh`.
    Real,
}

/// What `--matrix-may` allows Matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum MatrixMay {
    /// Your lines there are your posts.
    Post,
    /// Your reactions decide permission requests.
    Decide,
}

impl MatrixMay {
    /// Its name in the `matrix.may` setting.
    fn name(self) -> &'static str {
        match self {
            Self::Post => "post",
            Self::Decide => "decide",
        }
    }
}

/// The choice behind `--icons`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum IconSet {
    /// Detect the terminal.
    Auto,
    /// Nerd Font glyphs.
    Nerd,
    /// Plain Unicode.
    Unicode,
}

impl IconSet {
    /// The icons to draw with, detecting the terminal for `Auto`. Only a
    /// clear yes picks Nerd Font glyphs; an unknown terminal gets Unicode.
    fn resolve(self) -> Icons {
        let nerd = match self {
            Self::Nerd => true,
            Self::Unicode => false,
            Self::Auto => {
                has_nerd_font::detect(&std::env::vars().collect::<Vec<_>>()).detected == Some(true)
            }
        };
        if nerd {
            Icons::nerd()
        } else {
            Icons::unicode()
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    color_eyre::install()?;
    let args = Args::parse();
    match &args.command {
        Some(Sub::Hook { agent, event }) => {
            record_step(agent, event.as_deref());
            return Ok(());
        }
        Some(Sub::Hooks {
            action: HooksAction::Install { claude_config },
        }) => {
            let binary = std::env::current_exe()?.canonicalize()?;
            let said = install::install(&binary, claude_config.clone());
            if said.is_empty() {
                println!("already hooked");
            }
            for line in said {
                println!("{line}");
            }
            return Ok(());
        }
        Some(Sub::Hold {
            name,
            cwd,
            cols,
            rows,
            lines,
            first,
            env,
            inner,
            command,
        }) => {
            if *inner {
                start_logging(args.log.clone());
            }
            let spec = term::spec(
                name.clone(),
                cwd.as_deref(),
                (*cols, *rows),
                (*lines, first.clone()),
                env,
                command.clone(),
            )?;
            return term::hold(spec, *inner).await;
        }
        Some(Sub::Attach { name }) => return term::attach(name).await,
        Some(Sub::Terms) => return term::list().await,
        Some(Sub::Graphics) => {
            ask_graphics();
            return Ok(());
        }
        Some(Sub::Kill { name }) => return term::kill(name).await,
        None => {}
    }
    let log = start_logging(args.log.clone());
    tracing::info!(version = env!("CARGO_PKG_VERSION"), speed = args.speed, log = ?log, "starting");
    let theme = Theme {
        icons: args.icons.resolve(),
        ..Theme::default()
    };
    let mut terminal = ratatui::init();
    let graphics = graphics(&theme);
    // Focus coming back says when a tmux pane shows again, and pictures
    // it missed while out of sight must be sent again.
    let _ = execute!(std::io::stdout(), EnableFocusChange);
    let motion = Motion::new(!args.reduced_motion);
    let result = run(&mut terminal, theme, graphics, &args, motion).await;
    tracing::info!(ok = result.is_ok(), "leaving");
    let _ = execute!(std::io::stdout(), DisableFocusChange);
    ratatui::restore();
    result
}

/// How this terminal draws pictures, asked of it: kitty's graphics,
/// iTerm2's or sixel, through tmux too, else half blocks.
///
/// The answer arrives on the terminal's input, so it is asked before the
/// event loop reads it, and by a process of its own: a terminal that never
/// answers leaves the asker reading its input, and that reader would take
/// keys from the app if it were a thread of it. The process takes it away
/// as it ends.
fn graphics(theme: &Theme) -> Graphics {
    let asked = std::env::current_exe().and_then(|binary| {
        std::process::Command::new(binary)
            .arg("graphics")
            .stderr(std::process::Stdio::piped())
            .output()
    });
    let answer = asked
        .ok()
        .and_then(|out| String::from_utf8(out.stderr).ok())
        .and_then(|text| picker(&text));
    match answer {
        Some(picker) => {
            tracing::info!(
                protocol = ?picker.protocol_type(),
                cell = ?picker.font_size(),
                tmux = picker.tmux_detected(),
                "graphics"
            );
            Graphics::new(picker, theme.background)
        }
        None => {
            tracing::warn!("graphics: no answer, half blocks");
            Graphics::default().on(theme.background)
        }
    }
}

/// `ground-control graphics`: asks the terminal, and says what it
/// answered on standard error as the protocol and a cell's size in
/// pixels, such as `kitty 10 21`.
fn ask_graphics() {
    let Ok(picker) = Picker::from_query_stdio() else {
        return;
    };
    let protocol = match picker.protocol_type() {
        ProtocolType::Halfblocks => "halfblocks",
        ProtocolType::Sixel => "sixel",
        ProtocolType::Kitty => "kitty",
        ProtocolType::Iterm2 => "iterm2",
    };
    let FontSize { width, height } = picker.font_size();
    eprintln!("{protocol} {width} {height}");
}

/// The picker for what `ground-control graphics` said, `kitty 10 21`.
fn picker(said: &str) -> Option<Picker> {
    let mut words = said.split_whitespace();
    let protocol = match words.next()? {
        "halfblocks" => ProtocolType::Halfblocks,
        "sixel" => ProtocolType::Sixel,
        "kitty" => ProtocolType::Kitty,
        "iterm2" => ProtocolType::Iterm2,
        _ => return None,
    };
    let width = words.next()?.parse().ok()?;
    let height = words.next()?.parse().ok()?;
    // The one way to make a picker from what another process found; it
    // also finds whether this is tmux, as the asker did.
    #[allow(deprecated)]
    let mut picker = Picker::from_fontsize(FontSize::new(width, height));
    picker.set_protocol_type(protocol);
    Some(picker)
}

/// Draws, waits for the next key, backend event or clock tick, updates,
/// and carries out effects until one of them is [`Effect::Quit`].
///
/// Backend events reach the model through one channel, so the model has a
/// single owner and needs no lock. Everything waiting in the channel is
/// applied before the next draw, so a burst of events costs one frame.
async fn run(
    terminal: &mut DefaultTerminal,
    theme: Theme,
    graphics: Graphics,
    args: &Args,
    mut motion: Motion,
) -> Result<()> {
    let now = Timestamp::now();
    // Pictures sent once are sent again when focus comes back, on a
    // screen drawn anew.
    let resend = graphics.sends_once();
    let mut model = Model::new(
        theme.clone(),
        env!("CARGO_PKG_VERSION"),
        fixtures::me(),
        now,
    )
    .with_graphics(graphics);
    if let Some(home) = std::env::var_os("HOME") {
        model = model.with_home(home);
    }
    let store = settings::default_dir().map(Store::new);
    let (settings, problems) = settings(args, store.as_ref());
    let home = std::env::var_os("HOME").map(PathBuf::from);
    // In the demo, pretend connectors stand in for real sources: the mesh
    // reports the fixture world first, and the chat's agents need its
    // members to reply. Outside it, the projects are the ones you list.
    let projects: Vec<_> = if args.demo {
        fixtures::world(now)
            .projects()
            .map(|p| p.id.clone())
            .collect()
    } else {
        listed_projects(args, &settings)
    };
    tracing::info!(demo = args.demo, ?projects, "projects");
    let (out, mut emits) = Outbox::channel(BACKLOG);
    // What connectors hear you ask elsewhere (Matrix) comes back here, to
    // be carried out as far as its channel may.
    let (submitted, mut submissions) = mpsc::unbounded_channel();
    // Enforced per project as commands arrive (`submit`); this one is
    // what Matrix says it may do.
    let policy = settings.policy(None);
    tracing::info!(?policy, "what other channels may do");
    let out = out.with_speed(args.speed).with_submissions(submitted);
    let github = args.github.unwrap_or(if args.demo {
        GithubSource::Mock
    } else {
        GithubSource::Real
    });
    let github = match github {
        GithubSource::Mock => spawn(MockGithub::new(projects.clone()), out.clone()),
        GithubSource::Real => spawn(
            GhGithub::new(args.github_owner.clone(), projects.clone()),
            out.clone(),
        ),
    };
    // Claude sessions held here; the chat stays out of their rooms.
    let paths: Vec<_> = projects
        .iter()
        .map(|p| {
            let path = settings
                .working_copy(p, home.as_deref())
                .unwrap_or_else(|| default_sources().join(p.to_string()));
            (p.clone(), path)
        })
        .collect();
    let config = claude_config(args);
    tracing::info!(config = ?config, "claude sessions use this config directory");
    // Agents' processes, put here by the sources that know them; what
    // runs under them is read while there are some.
    let roots = Roots::default();
    let held = gc_term::client::default_dir().map(|dir| {
        Held::new(dir, this_host(), paths.clone(), fixtures::me())
            .with_config(config.clone())
            .with_program(args.claude_bin.clone())
            .with_roots(roots.clone())
    });
    let peers = Peers::new(config.clone(), this_host(), paths.clone(), "ground-control");
    let held_here = {
        let held = held.clone();
        move |about: &About| match about {
            About::Project(project) => held.as_ref().is_some_and(|h| h.has_session(project)),
            _ => false,
        }
    };
    let mut connectors = if args.demo {
        vec![
            spawn_agents(MockMesh::new(fixtures::world(now)), out.clone()),
            spawn_chat(
                Responder::new(fixtures::me(), &fixtures::events(now)).quiet_where(held_here),
                out.clone(),
            ),
            github,
            spawn(MockLinear::new(projects.clone()), out.clone()),
        ]
    } else {
        let me = (fixtures::me(), "Pedro".to_string(), "pplanel".to_string());
        let listed = paths
            .iter()
            .map(|(project, path)| Project {
                branch: branch(path),
                path: Some(path.clone()),
                logo_file: settings
                    .text(Some(project), Key::Logo)
                    .map(|file| gc_backend::domain::settings::expand(&file, home.as_deref())),
                ..Project::new(project.clone())
            })
            .collect();
        let local = Local::new(me, this_host(), listed, now)
            .watching_git(GIT_EVERY)
            .quiet_where(held_here);
        vec![spawn_chat(local, out.clone()), github]
    };
    connectors.push(spawn(
        Processes::new(roots.clone(), PROCESSES_EVERY),
        out.clone(),
    ));
    if let Some(config) = config.filter(|_| !args.demo) {
        connectors.push(spawn(
            Costs::new(config, paths.clone(), COST_EVERY),
            out.clone(),
        ));
    }
    if let Some(dir) = hooks::default_dir() {
        let agents = AgentHooks::new(dir, this_host(), projects.clone()).with_roots(roots.clone());
        connectors.push(spawn(agents, out.clone()));
    }
    // Matrix hears what agents say through the relay, which sees every
    // event as it is stamped.
    let mut relay = None;
    if let Some(config) = matrix_config(args) {
        let rooms = projects.iter().filter_map(|project| {
            let room = settings.get(Some(project), Key::MatrixRoom);
            match (room.source, room.value) {
                (Source::Project, Some(Value::Text(room))) => Some((project.clone(), room)),
                _ => None,
            }
        });
        let max_turns = settings
            .text(None, Key::MatrixMaxTurns)
            .and_then(|n| n.parse().ok())
            .unwrap_or(MATRIX_MAX_TURNS);
        let config = config
            .with_held(held.clone())
            .with_policy(policy)
            .with_rooms(rooms.collect::<Vec<_>>())
            .with_host(this_host())
            .with_max_turns(max_turns);
        tracing::info!(?config, "matrix: on");
        let (matrix, tap) = Matrix::new(config, projects.clone(), fixtures::me());
        // It also carries what you write in a project room to Matrix,
        // for the other Macs.
        connectors.push(spawn_chat(matrix, out.clone()));
        relay = Some(tap);
    }
    // Claude Code, one connector: sessions held here, terminal sessions'
    // permission requests, and (with --claude) their transcripts.
    let hook = permissions::default_socket()
        .map(|socket| AgentPermissions::new(socket, this_host(), projects.clone()));
    let transcripts = args.claude.as_ref().map(|config| {
        let name = capitalized(&args.claude_agent);
        let agent = (args.claude_agent.as_str(), name.as_str(), this_host());
        ClaudeSessions::new(config.clone(), paths.clone(), fixtures::me(), agent)
    });
    if let Some(held) = held {
        let binary = std::env::current_exe()?.canonicalize()?;
        let claude = Claude::new(binary, held, hook, transcripts).with_peers(peers);
        connectors.push(spawn_chat_agents(claude, out));
    }
    for Plugged { plug, .. } in &connectors {
        tracing::info!(
            connector = %plug.name,
            actions = plug.actions.len(),
            signals = plug.signals.len(),
            pages = plug.pages.len(),
            "plugged"
        );
        model.plug(plug.clone());
    }
    let mut model = model.with_settings(settings);
    if let Some(first) = problems.first() {
        let more = match problems.len() {
            1 => String::new(),
            n => format!(" (and {} more in the log)", n - 1),
        };
        update(&mut model, Msg::SettingsProblem(format!("{first}{more}")));
    }
    let mut stamper = Stamper::default();
    let size = terminal.size()?;
    update(
        &mut model,
        Msg::Resize {
            width: size.width,
            height: size.height,
        },
    );
    let mut terminal_events = EventStream::new();
    let mut clock = tokio::time::interval(CLOCK);
    clock.set_missed_tick_behavior(MissedTickBehavior::Skip);
    // Frames for transitions, ticking only while one runs.
    let mut frames = tokio::time::interval(FRAME);
    frames.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut last_frame = Instant::now();
    loop {
        let elapsed = last_frame.elapsed();
        last_frame = Instant::now();
        let drawing = Instant::now();
        terminal.draw(|frame| {
            view(&model, frame);
            let area = frame.area();
            motion.apply(elapsed, frame.buffer_mut(), area);
        })?;
        update(&mut model, Msg::Drawn(drawing.elapsed()));
        let msgs = tokio::select! {
            event = terminal_events.next() => {
                let Some(event) = event else { return Ok(()) };
                match event? {
                    Event::Key(key) if key.kind == KeyEventKind::Press => vec![Msg::Key(key)],
                    Event::Resize(width, height) => vec![Msg::Resize { width, height }],
                    Event::FocusGained if resend => {
                        terminal.clear()?;
                        vec![Msg::FocusGained]
                    }
                    _ => continue,
                }
            }
            Some(emit) = emits.recv() => {
                // Stamped as delivered, so ids follow arrival order.
                let now = Timestamp::now();
                let mut stamp = |emit| {
                    let event = stamper.stamp(emit, now);
                    if let Some(relay) = &mut relay {
                        relay.observe(&event);
                    }
                    Msg::Domain(event)
                };
                let mut msgs = vec![Msg::Now(now), stamp(emit)];
                while let Ok(emit) = emits.try_recv() {
                    msgs.push(stamp(emit));
                }
                msgs
            }
            Some(submission) = submissions.recv() => {
                if submit(submission, &model, &connectors).is_break() {
                    return Ok(());
                }
                continue;
            }
            _ = clock.tick() => vec![Msg::Now(Timestamp::now())],
            _ = frames.tick(), if motion.running() => vec![],
        };
        let screen = model.screen().clone();
        let mut msgs = std::collections::VecDeque::from(msgs);
        while let Some(msg) = msgs.pop_front() {
            for effect in update(&mut model, msg) {
                if let Effect::Save(edit) = &effect {
                    msgs.extend(save(store.as_ref(), &model, edit));
                    continue;
                }
                if carry_out(effect, &connectors).is_break() {
                    return Ok(());
                }
            }
        }
        if *model.screen() != screen {
            motion.screen_changed(&theme);
        }
    }
}

/// Does what an effect asks, outside the model: a command goes to every
/// plugged connector, each answering what is its own. Breaks on
/// [`Effect::Quit`]. Saving settings needs the model, so the loop does
/// it ([`save`]).
fn carry_out(effect: Effect, connectors: &[Plugged]) -> ControlFlow<()> {
    match effect {
        Effect::Quit => return ControlFlow::Break(()),
        Effect::FocusPane(direction) => focus_tmux_pane(direction),
        Effect::Send(command) => {
            tracing::info!(?command, "sending");
            for connector in connectors {
                connector.send(command.clone());
            }
        }
        Effect::Save(_) => {}
    }
    ControlFlow::Continue(())
}

/// Keeps `edit`, which `model` has made, in its file: the value as the
/// model keeps it, or none for a reset. What goes wrong comes back as a
/// message for the model.
fn save(store: Option<&Store>, model: &Model, edit: &Edit) -> Option<Msg> {
    let Some(store) = store else {
        return Some(Msg::SettingsProblem(
            "no home to keep them in: set HOME or XDG_CONFIG_HOME".into(),
        ));
    };
    let scope = edit.scope();
    let key = edit.key();
    let layer = model.settings().layer(scope);
    match store.save(scope, key, layer.get(key)) {
        Ok(path) => {
            tracing::info!(setting = key.name(), file = %path.display(), "settings: saved");
            None
        }
        Err(why) => {
            tracing::warn!(setting = key.name(), %why, "settings: not saved");
            Some(Msg::SettingsProblem(format!("not saved: {why}")))
        }
    }
}

/// Carries out what a connector heard you ask on another channel, as the
/// same command from the keyboard would be, if the settings of the
/// project it is about let that channel ask it (see
/// [`Model::policy_for`]).
fn submit(submission: Submission, model: &Model, connectors: &[Plugged]) -> ControlFlow<()> {
    let policy = model.policy_for(&submission.command);
    match submission.admitted(&policy) {
        Some(command) => carry_out(Effect::Send(command), connectors),
        None => ControlFlow::Continue(()),
    }
}

/// Moves focus to the tmux pane in `direction`, as vim-tmux-navigator does
/// from vim. Outside tmux there is nowhere to go, so nothing happens. While
/// the window is zoomed no other pane is visible, so focus stays here too,
/// like the vim plugin's `tmux_navigator_disable_when_zoomed`; otherwise
/// `select-pane` would unzoom. A failed `tmux` call is ignored.
fn focus_tmux_pane(direction: Direction) {
    if std::env::var_os("TMUX").is_none() {
        return;
    }
    let flag = match direction {
        Direction::Left => "-L",
        Direction::Down => "-D",
        Direction::Up => "-U",
        Direction::Right => "-R",
    };
    // On a thread, so the children are reaped without blocking the UI.
    // This app's own pane, so the commands act from here even if another
    // pane took focus in the meantime.
    let pane = std::env::var("TMUX_PANE").unwrap_or_default();
    std::thread::spawn(move || {
        if tmux_window_zoomed(&pane) {
            return;
        }
        let _ = std::process::Command::new("tmux")
            .args(["select-pane", "-t", &pane, flag])
            .status();
    });
}

/// Whether the tmux window holding `pane` is zoomed.
fn tmux_window_zoomed(pane: &str) -> bool {
    std::process::Command::new("tmux")
        .args(["display-message", "-p", "-t", pane, "#{window_zoomed_flag}"])
        .output()
        .is_ok_and(|out| out.stdout.trim_ascii() == b"1")
}

#[cfg(test)]
mod tests {
    use super::{picker, project_lines};
    use ratatui_image::picker::ProtocolType;

    #[test]
    fn what_the_terminal_answered_makes_a_picker() {
        let kitty = picker("kitty 10 21\n").expect("a picker");
        assert_eq!(kitty.protocol_type(), ProtocolType::Kitty);
        assert_eq!(
            (kitty.font_size().width, kitty.font_size().height),
            (10, 21)
        );
        assert!(picker("").is_none(), "no answer");
        assert!(picker("vt100 1 2").is_none());
    }

    #[test]
    fn a_projects_file_is_a_name_a_line() {
        let text = "ground-control\n\n# the Macs\nnix-darwin  # config\n  airshell\n";
        assert_eq!(
            project_lines(text),
            ["ground-control", "nix-darwin", "airshell"]
        );
    }
}
