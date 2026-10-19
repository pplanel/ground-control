//! Spike (HGR-265): a held program drawn in a pane, not handed the terminal.
//!
//! Start a holder, then show it here:
//!
//! ```sh
//! ground-control hold spike-sh --cwd ~/src/pplanel/ground-control -- zsh
//! cargo run --release --example term_pane -- spike-sh
//! ```
//!
//! The pane sits in the middle of the screen with a border; keys go to the
//! program; ctrl-q leaves. The bottom line says how many rows each frame
//! read again and how long reading and drawing took.

use std::time::{Duration, Instant};

use crossterm::event::{Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use futures::{FutureExt, StreamExt};
use gc_term::client;
use gc_term::protocol::{FromHolder, ToHolder};
use gc_term::view::{Grid, Shape, View, keys};
use ratatui::buffer::{Buffer, CellDiffOption};
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Widget};

/// The shortest time between two frames: 60 a second.
const FRAME: Duration = Duration::from_micros(16_667);

#[tokio::main(flavor = "current_thread")]
async fn main() -> color_eyre::Result<()> {
    color_eyre::install()?;
    let name = std::env::args().nth(1).unwrap_or_else(|| "spike-sh".into());
    let dir = client::default_dir().ok_or_else(|| color_eyre::eyre::eyre!("no HOME"))?;
    let (info, mut link) = client::connect(&dir, &name).await.map_err(|e| {
        color_eyre::eyre::eyre!(
            "no holder named {name} ({e}); start one: ground-control hold {name} -- zsh"
        )
    })?;

    let mut terminal = ratatui::init();
    let size = terminal.size()?;
    let mut pane = pane(Rect::new(0, 0, size.width, size.height));
    let mut view = View::new(pane.width, pane.height)?;
    link.send(&ToHolder::Attach {
        cols: pane.width,
        rows: pane.height,
    })
    .await?;

    let mut events = EventStream::new();
    let mut stats = Stats::default();
    let result: color_eyre::Result<()> = async {
        // Drawn when something changed, at most once a frame: a program
        // pouring output out must not cost a frame per message.
        let mut changed = true;
        let mut drawn = Instant::now() - FRAME;
        loop {
            if changed && drawn.elapsed() >= FRAME {
                let started = Instant::now();
                let read = view.refresh()?;
                let refreshed = started.elapsed();
                terminal.draw(|frame| {
                    let area = frame.area();
                    draw(frame.buffer_mut(), area, pane, view.grid(), &info.name, &stats);
                })?;
                stats.record(read, refreshed, started.elapsed());
                changed = false;
                drawn = started;
            }
            let next_frame = tokio::time::sleep_until((drawn + FRAME).into());

            tokio::select! {
                () = next_frame, if changed => {}
                message = link.recv() => {
                    // Everything already here goes in before the next frame.
                    let mut message = message?;
                    loop {
                        match message {
                            Some(FromHolder::Screen(bytes) | FromHolder::Output(bytes)) => view.feed(&bytes),
                            Some(FromHolder::Exited(_)) | None => return Ok(()),
                            Some(FromHolder::Hello(_)) => {}
                        }
                        match link.recv().now_or_never() {
                            Some(next) => message = next?,
                            None => break,
                        }
                    }
                    changed = true;
                }
                event = events.next() => match event {
                    Some(Ok(Event::Key(key))) if key.kind != KeyEventKind::Release => {
                        if key.code == KeyCode::Char('q') && key.modifiers.contains(KeyModifiers::CONTROL) {
                            return Ok(());
                        }
                        let bytes = encode(&mut view, key)?;
                        if !bytes.is_empty() {
                            link.send(&ToHolder::Input(bytes)).await?;
                        }
                    }
                    Some(Ok(Event::Paste(text))) => {
                        link.send(&ToHolder::Input(text.into_bytes())).await?;
                    }
                    Some(Ok(Event::Resize(width, height))) => {
                        pane = pane_of(width, height);
                        view.resize(pane.width, pane.height)?;
                        link.send(&ToHolder::Resize { cols: pane.width, rows: pane.height }).await?;
                        changed = true;
                    }
                    Some(Err(e)) => return Err(e.into()),
                    None => return Ok(()),
                    _ => {}
                },
            }
        }
    }
    .await;
    ratatui::restore();
    result
}

/// The pane's inside for a screen of `width` × `height`.
fn pane_of(width: u16, height: u16) -> Rect {
    pane(Rect::new(0, 0, width, height))
}

/// The pane's inside: the middle of `area`, below a title, above the stats,
/// inside a border.
fn pane(area: Rect) -> Rect {
    let [_, middle, _] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(area);
    let [_, middle, _] = Layout::horizontal([
        Constraint::Percentage(10),
        Constraint::Percentage(80),
        Constraint::Percentage(10),
    ])
    .areas(middle);
    middle.inner(Margin::new(1, 1))
}

/// The screen: a title, the pane in its border, the stats.
fn draw(buf: &mut Buffer, area: Rect, pane: Rect, grid: &Grid, name: &str, stats: &Stats) {
    Line::styled(
        format!(" Ground Control · a held program in a pane: {name} · ctrl-q leaves"),
        Style::new()
            .fg(Color::Rgb(0x6b, 0x50, 0xff))
            .add_modifier(Modifier::BOLD),
    )
    .render(Rect::new(area.x, area.y, area.width, 1), buf);
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(Color::Rgb(0x85, 0x84, 0x91)))
        .title(format!(" {name} "))
        .render(pane.outer(Margin::new(1, 1)), buf);
    cells(buf, pane, grid);
    Line::styled(stats.line(), Style::new().fg(Color::Rgb(0x85, 0x84, 0x91))).render(
        Rect::new(area.x, area.bottom().saturating_sub(1), area.width, 1),
        buf,
    );
}

/// The grid's cells into `area`, and its cursor.
fn cells(buf: &mut Buffer, area: Rect, grid: &Grid) {
    let rgb = |c: gc_term::view::Rgb| Color::Rgb(c.r, c.g, c.b);
    for y in 0..grid.rows.min(area.height) {
        let row = grid.row(y);
        for (x, cell) in row.iter().enumerate().take(usize::from(area.width)) {
            // The emulator decided how wide each cell is; Ratatui's own
            // count of a grapheme (an emoji with a variation selector) can
            // differ, and its diff would then write beside it.
            let wide = row.get(x + 1).is_some_and(|next| next.tail);
            let x = u16::try_from(x).unwrap_or(u16::MAX);
            let Some(out) = buf.cell_mut((area.x + x, area.y + y)) else {
                continue;
            };
            // The wide character before it covers this one.
            if cell.tail {
                out.reset();
                continue;
            }
            let (mut fg, mut bg) = (cell.fg.unwrap_or(grid.fg), cell.bg.unwrap_or(grid.bg));
            if cell.inverse {
                std::mem::swap(&mut fg, &mut bg);
            }
            let mut style = Style::new().fg(rgb(fg)).bg(rgb(bg));
            for (on, modifier) in [
                (cell.bold, Modifier::BOLD),
                (cell.italic, Modifier::ITALIC),
                (cell.faint, Modifier::DIM),
                (cell.underline, Modifier::UNDERLINED),
                (cell.strike, Modifier::CROSSED_OUT),
            ] {
                if on {
                    style = style.add_modifier(modifier);
                }
            }
            out.set_symbol(if cell.text.is_empty() {
                " "
            } else {
                &cell.text
            });
            out.set_style(style);
            let width = std::num::NonZeroU16::new(if wide { 2 } else { 1 })
                .unwrap_or(std::num::NonZeroU16::MIN);
            out.set_diff_option(CellDiffOption::ForcedWidth(width));
        }
    }
    if let Some(cursor) = grid.cursor
        && cursor.x < area.width
        && cursor.y < area.height
        && let Some(out) = buf.cell_mut((area.x + cursor.x, area.y + cursor.y))
    {
        let style = match cursor.shape {
            Shape::Block | Shape::Hollow => Style::new().add_modifier(Modifier::REVERSED),
            Shape::Bar | Shape::Underline => Style::new().add_modifier(Modifier::UNDERLINED),
        };
        out.set_style(style);
    }
}

/// A crossterm key, as the program wants it.
fn encode(view: &mut View, key: KeyEvent) -> color_eyre::Result<Vec<u8>> {
    let mut mods = 0u16;
    for (on, bit) in [
        (KeyModifiers::SHIFT, keys::GHOSTTY_MODS_SHIFT),
        (KeyModifiers::CONTROL, keys::GHOSTTY_MODS_CTRL),
        (KeyModifiers::ALT, keys::GHOSTTY_MODS_ALT),
        (KeyModifiers::SUPER, keys::GHOSTTY_MODS_SUPER),
    ] {
        if key.modifiers.contains(on) {
            mods |= bit as u16;
        }
    }
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let (code, text) = match key.code {
        KeyCode::Char(c) => {
            let lower = c.to_ascii_lowercase();
            let code = match lower {
                'a'..='z' => keys::GhosttyKey_GHOSTTY_KEY_A + (lower as i32 - 'a' as i32),
                '0'..='9' => keys::GhosttyKey_GHOSTTY_KEY_DIGIT_0 + (lower as i32 - '0' as i32),
                ' ' => keys::GhosttyKey_GHOSTTY_KEY_SPACE,
                _ => keys::GhosttyKey_GHOSTTY_KEY_UNIDENTIFIED,
            };
            (code, if ctrl { String::new() } else { c.to_string() })
        }
        KeyCode::Enter => (keys::GhosttyKey_GHOSTTY_KEY_ENTER, String::new()),
        KeyCode::Tab | KeyCode::BackTab => (keys::GhosttyKey_GHOSTTY_KEY_TAB, String::new()),
        KeyCode::Backspace => (keys::GhosttyKey_GHOSTTY_KEY_BACKSPACE, String::new()),
        KeyCode::Esc => (keys::GhosttyKey_GHOSTTY_KEY_ESCAPE, String::new()),
        KeyCode::Up => (keys::GhosttyKey_GHOSTTY_KEY_ARROW_UP, String::new()),
        KeyCode::Down => (keys::GhosttyKey_GHOSTTY_KEY_ARROW_DOWN, String::new()),
        KeyCode::Left => (keys::GhosttyKey_GHOSTTY_KEY_ARROW_LEFT, String::new()),
        KeyCode::Right => (keys::GhosttyKey_GHOSTTY_KEY_ARROW_RIGHT, String::new()),
        KeyCode::Home => (keys::GhosttyKey_GHOSTTY_KEY_HOME, String::new()),
        KeyCode::End => (keys::GhosttyKey_GHOSTTY_KEY_END, String::new()),
        KeyCode::PageUp => (keys::GhosttyKey_GHOSTTY_KEY_PAGE_UP, String::new()),
        KeyCode::PageDown => (keys::GhosttyKey_GHOSTTY_KEY_PAGE_DOWN, String::new()),
        KeyCode::Delete => (keys::GhosttyKey_GHOSTTY_KEY_DELETE, String::new()),
        KeyCode::Insert => (keys::GhosttyKey_GHOSTTY_KEY_INSERT, String::new()),
        KeyCode::F(n @ 1..=12) => (
            keys::GhosttyKey_GHOSTTY_KEY_F1 + i32::from(n - 1),
            String::new(),
        ),
        _ => return Ok(Vec::new()),
    };
    if key.code == KeyCode::BackTab {
        mods |= keys::GHOSTTY_MODS_SHIFT as u16;
    }
    Ok(view.key(code, mods, &text)?)
}

/// What the last frames cost.
#[derive(Default)]
struct Stats {
    frames: u64,
    rows: usize,
    refresh: Duration,
    frame: Duration,
    worst: Duration,
}

impl Stats {
    fn record(&mut self, rows: usize, refresh: Duration, frame: Duration) {
        self.frames += 1;
        self.rows = rows;
        self.refresh = refresh;
        self.frame = frame;
        self.worst = self.worst.max(frame);
    }

    fn line(&self) -> String {
        format!(
            " frame {} · rows read {} · refresh {:.2} ms · frame {:.2} ms · worst {:.2} ms",
            self.frames,
            self.rows,
            self.refresh.as_secs_f64() * 1e3,
            self.frame.as_secs_f64() * 1e3,
            self.worst.as_secs_f64() * 1e3,
        )
    }
}
