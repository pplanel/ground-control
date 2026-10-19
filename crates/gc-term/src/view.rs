//! A held program's screen, shown here: the client's own emulator.
//!
//! The holder keeps the program's screen in one emulator and answers the
//! program's queries. A client that draws the screen itself (a pane in the
//! app, rather than a whole terminal handed over) keeps a second one, the
//! pane's size, fed the holder's screen and then its output, and reads
//! cells from it. Only rows that changed are read again.
//!
//! What this emulator would answer the program is dropped: the holder has
//! answered already, and the program would hear everything twice.

use ghostty_vt::{
    CellWide, CursorVisualStyle, Dirty, KeyEncoder, KeyEvent, RenderState, RgbColor, RowCells,
    RowIterator, Terminal,
};

pub use ghostty_vt::bindings as keys;

/// Lines of history the client keeps: none, the holder has them.
const SCROLLBACK: usize = 0;

/// What went wrong in the emulator.
#[derive(Debug, thiserror::Error)]
#[error("terminal emulator: {0}")]
pub struct Error(String);

impl From<ghostty_vt::Error> for Error {
    fn from(error: ghostty_vt::Error) -> Self {
        Self(error.to_string())
    }
}

/// A colour, as the emulator resolved it.
pub type Rgb = RgbColor;

/// One cell of the screen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cell {
    /// What it shows; empty for a blank cell, or for the second half of a
    /// wide character (see [`Cell::tail`]).
    pub text: String,
    /// Its foreground, when not the default.
    pub fg: Option<Rgb>,
    /// Its background, when not the default.
    pub bg: Option<Rgb>,
    /// Bold.
    pub bold: bool,
    /// Italic.
    pub italic: bool,
    /// Faint.
    pub faint: bool,
    /// Underlined.
    pub underline: bool,
    /// Struck through.
    pub strike: bool,
    /// Foreground and background swapped.
    pub inverse: bool,
    /// The second column of a wide character, drawn by the first.
    pub tail: bool,
}

/// The cursor, where it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    /// Column.
    pub x: u16,
    /// Row.
    pub y: u16,
    /// Its shape.
    pub shape: Shape,
}

/// A cursor's shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// A block.
    Block,
    /// A hollow block.
    Hollow,
    /// A bar before the cell.
    Bar,
    /// A line under the cell.
    Underline,
}

/// The screen as cells, row after row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grid {
    /// Columns.
    pub cols: u16,
    /// Rows.
    pub rows: u16,
    /// `cols × rows` cells.
    pub cells: Vec<Cell>,
    /// The cursor, if visible.
    pub cursor: Option<Cursor>,
    /// The default foreground.
    pub fg: Rgb,
    /// The default background.
    pub bg: Rgb,
}

impl Grid {
    /// Row `y`'s cells.
    pub fn row(&self, y: u16) -> &[Cell] {
        let cols = usize::from(self.cols);
        let start = usize::from(y) * cols;
        self.cells.get(start..start + cols).unwrap_or(&[])
    }
}

/// A held program's screen, in an emulator of the pane's size.
pub struct View {
    terminal: Terminal,
    render: RenderState,
    rows: RowIterator,
    cells: RowCells,
    keys: KeyEncoder,
    grid: Grid,
}

impl std::fmt::Debug for View {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("View")
            .field("cols", &self.grid.cols)
            .field("rows", &self.grid.rows)
            .finish_non_exhaustive()
    }
}

impl View {
    /// An empty screen of `cols` × `rows`.
    pub fn new(cols: u16, rows: u16) -> Result<Self, Error> {
        let mut terminal = Terminal::new(cols, rows, SCROLLBACK)?;
        // The holder answers the program; this one keeps quiet.
        terminal.set_write_pty_callback(|_| {})?;
        Ok(Self {
            terminal,
            render: RenderState::new()?,
            rows: RowIterator::new()?,
            cells: RowCells::new()?,
            keys: KeyEncoder::new()?,
            grid: Grid {
                cols,
                rows,
                cells: vec![Cell::default(); usize::from(cols) * usize::from(rows)],
                ..Grid::default()
            },
        })
    }

    /// Takes in the holder's screen, then the program's output.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.terminal.write(bytes);
    }

    /// Changes the size; the holder is told separately.
    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<(), Error> {
        self.terminal.resize(cols, rows, 0, 0)?;
        self.grid.cols = cols;
        self.grid.rows = rows;
        self.grid.cells = vec![Cell::default(); usize::from(cols) * usize::from(rows)];
        self.render.set_dirty(Dirty::Full)?;
        Ok(())
    }

    /// Reads what changed since last time into the grid; how many rows were
    /// read again (0: nothing to redraw).
    pub fn refresh(&mut self) -> Result<usize, Error> {
        self.render.update(&self.terminal)?;
        let colors = self.render.colors()?;
        self.grid.fg = colors.foreground;
        self.grid.bg = colors.background;
        self.grid.cursor = cursor(&self.render)?;
        let dirty = self.render.dirty()?;
        if dirty == Dirty::Clean {
            return Ok(0);
        }
        // Switching screens (a full-screen program leaving) dirties the
        // whole screen at once: every row is read, not only those marked.
        let every = dirty == Dirty::Full;
        let cols = usize::from(self.grid.cols);
        let mut read = 0;
        let mut text_bytes = Vec::new();
        let mut rows = self.render.populate_row_iterator(&mut self.rows)?;
        let mut next_y = 0u16;
        loop {
            let y = if every {
                if !rows.next() {
                    break;
                }
                next_y += 1;
                next_y - 1
            } else {
                match rows.next_dirty() {
                    Some(y) => y,
                    None => break,
                }
            };
            if y >= self.grid.rows {
                continue;
            }
            let start = usize::from(y) * cols;
            let mut cells = rows.populate_cells(&mut self.cells)?;
            let mut x = 0;
            while x < cols && cells.next() {
                let cell = &mut self.grid.cells[start + x];
                if cells.is_default_blank()? {
                    *cell = Cell::default();
                } else {
                    let data = cells.basic_data()?;
                    let mut text = String::new();
                    cells.grapheme_text_into(&mut text_bytes, &mut text)?;
                    *cell = Cell {
                        text,
                        fg: cells.fg_color()?,
                        bg: cells.bg_color()?,
                        bold: data.style.bold,
                        italic: data.style.italic,
                        faint: data.style.faint,
                        underline: data.style.underlined,
                        strike: data.style.strikethrough,
                        inverse: data.style.inverse,
                        tail: matches!(data.wide, CellWide::SpacerTail | CellWide::SpacerHead),
                    };
                }
                x += 1;
            }
            // A row the emulator gave fewer cells for than the grid is wide
            // must not keep what was there before.
            for cell in &mut self.grid.cells[start + x..start + cols] {
                *cell = Cell::default();
            }
            rows.clear_dirty()?;
            read += 1;
        }
        self.render.clean()?;
        Ok(read)
    }

    /// The screen as last refreshed.
    pub fn grid(&self) -> &Grid {
        &self.grid
    }

    /// The bytes a key press means to the program, encoded as its modes
    /// ask (cursor keys, kitty keyboard protocol…): `key` is Ghostty's key
    /// ([`keys`]), `mods` its modifier bits, `text` what it types.
    pub fn key(&mut self, key: keys::GhosttyKey, mods: u16, text: &str) -> Result<Vec<u8>, Error> {
        let mut event = KeyEvent::new()?;
        event.set_action(keys::GhosttyKeyAction_GHOSTTY_KEY_ACTION_PRESS);
        event.set_key(key);
        event.set_mods(mods);
        if !text.is_empty() {
            event.set_utf8(text);
            if let Some(c) = text.chars().next() {
                event.set_unshifted_codepoint(u32::from(c.to_ascii_lowercase()));
            }
        }
        self.keys.set_from_terminal(&self.terminal);
        self.keys.set_macos_option_as_alt(true);
        Ok(self.keys.encode(&event)?)
    }
}

/// Where the cursor shows, if it does.
fn cursor(render: &RenderState) -> Result<Option<Cursor>, Error> {
    let cursor = render.cursor()?;
    let Some(at) = cursor.viewport.filter(|_| cursor.visible) else {
        return Ok(None);
    };
    let shape = match cursor.visual_style {
        CursorVisualStyle::Block => Shape::Block,
        CursorVisualStyle::BlockHollow => Shape::Hollow,
        CursorVisualStyle::Bar => Shape::Bar,
        CursorVisualStyle::Underline => Shape::Underline,
    };
    Ok(Some(Cursor {
        x: at.x,
        y: at.y,
        shape,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_fed_shows_as_cells() {
        let mut view = View::new(20, 3).unwrap();
        view.feed(b"hi \x1b[1;31mred\x1b[0m\r\n\xe7\x95\x8c!");
        assert_eq!(view.refresh().unwrap(), 3, "every row, the first time");
        let grid = view.grid();
        let text: String = grid.row(0).iter().map(|c| c.text.as_str()).collect();
        assert_eq!(
            text, "hi red",
            "a space written is a cell; a blank one is empty"
        );
        let red = &grid.row(0)[3];
        assert!(red.bold && red.fg.is_some_and(|c| c.r > c.g), "{red:?}");
        assert_eq!(grid.row(1)[0].text, "界");
        assert!(grid.row(1)[1].tail, "a wide character takes two columns");
        assert_eq!(grid.row(1)[2].text, "!");
        assert_eq!(view.refresh().unwrap(), 0, "nothing changed");
        view.feed(b"?");
        assert_eq!(view.refresh().unwrap(), 1, "only the cursor's row");
    }

    #[test]
    fn leaving_a_full_screen_program_leaves_nothing_of_it() {
        let mut view = View::new(20, 3).unwrap();
        view.feed(b"$ top\r\n");
        view.refresh().unwrap();
        // The alternate screen, filled to its last column, then left.
        view.feed(b"\x1b[?1049h\x1b[H");
        for _ in 0..3 {
            view.feed(b"xxxxxxxxxxxxxxxxxxxk");
        }
        view.refresh().unwrap();
        view.feed(b"\x1b[?1049l");
        view.refresh().unwrap();
        let text = |y| -> String { view.grid().row(y).iter().map(|c| c.text.as_str()).collect() };
        assert_eq!(text(0).trim_end(), "$ top");
        assert_eq!(text(1).trim_end(), "");
        assert_eq!(text(2).trim_end(), "");
    }

    #[test]
    fn keys_follow_the_programs_modes() {
        let mut view = View::new(20, 3).unwrap();
        let up = keys::GhosttyKey_GHOSTTY_KEY_ARROW_UP;
        assert_eq!(view.key(up, 0, "").unwrap(), b"\x1b[A");
        // Application cursor keys, as less and vim ask.
        view.feed(b"\x1b[?1h");
        assert_eq!(view.key(up, 0, "").unwrap(), b"\x1bOA");
        let a = keys::GhosttyKey_GHOSTTY_KEY_A;
        assert_eq!(view.key(a, 0, "a").unwrap(), b"a");
        let ctrl = keys::GHOSTTY_MODS_CTRL as u16;
        assert_eq!(
            view.key(keys::GhosttyKey_GHOSTTY_KEY_C, ctrl, "").unwrap(),
            b"\x03"
        );
    }
}
