//! A program's screen, kept by Ghostty's terminal emulator.

use ghostty_vt::Terminal;

/// Lines of history kept above the screen.
const SCROLLBACK: usize = 10_000;

/// What went wrong in the emulator.
#[derive(Debug, thiserror::Error)]
#[error("terminal emulator: {0}")]
pub struct Error(String);

impl From<ghostty_vt::Error> for Error {
    fn from(error: ghostty_vt::Error) -> Self {
        Self(error.to_string())
    }
}

/// A program's screen: fed the program's output, it answers the program's
/// queries and can be redrawn elsewhere.
pub struct Screen {
    terminal: Terminal,
    replies: std::sync::mpsc::Receiver<Vec<u8>>,
}

impl std::fmt::Debug for Screen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Screen").finish_non_exhaustive()
    }
}

impl Screen {
    /// An empty screen of `cols` × `rows`.
    pub fn new(cols: u16, rows: u16) -> Result<Self, Error> {
        let mut terminal = Terminal::new(cols, rows, SCROLLBACK)?;
        let (tx, replies) = std::sync::mpsc::channel();
        terminal.set_write_pty_callback(move |bytes| {
            let _ = tx.send(bytes.to_vec());
        })?;
        Ok(Self { terminal, replies })
    }

    /// Takes in the program's output. Returns what the terminal answers
    /// (device attributes, cursor position, keyboard modes…), which goes
    /// back to the program.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.terminal.write(bytes);
        self.replies.try_iter().flatten().collect()
    }

    /// Changes the size. Returns what the terminal tells the program about
    /// it: programs that turned on in-band resize reports (mode 2048, as
    /// Neovim does) learn the new size from these, not from `SIGWINCH`.
    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<Vec<u8>, Error> {
        self.terminal.resize(cols, rows, 0, 0)?;
        Ok(self.replies.try_iter().flatten().collect())
    }

    /// The screen as VT sequences, with what it takes to redraw it: written
    /// to a fresh terminal of the same size, it shows the same thing.
    pub fn snapshot(&self) -> Result<Vec<u8>, Error> {
        Ok(self.terminal.snapshot_vt()?.into_bytes())
    }

    /// The visible screen as plain text, one line per row.
    pub fn text(&self) -> Result<String, Error> {
        let rows = self.terminal.rows()?;
        let cols = self.terminal.cols()?;
        Ok(self.terminal.read_text_viewport(
            (0, 0),
            (cols.saturating_sub(1), u32::from(rows.saturating_sub(1))),
            false,
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snapshot_redraws_the_screen_elsewhere() {
        let mut screen = Screen::new(40, 6).unwrap();
        screen.feed(b"hello\r\n\x1b[1;31mred\x1b[0m world\r\nprompt> ");
        let mut copy = Screen::new(40, 6).unwrap();
        copy.feed(&screen.snapshot().unwrap());
        assert_eq!(copy.text().unwrap(), screen.text().unwrap());
        assert!(screen.text().unwrap().contains("red world"));
    }

    #[test]
    fn programs_that_ask_are_told_of_resizes() {
        let mut screen = Screen::new(40, 6).unwrap();
        assert!(screen.resize(50, 8).unwrap().is_empty());
        // In-band resize reports.
        screen.feed(b"\x1b[?2048h");
        let report = String::from_utf8(screen.resize(60, 10).unwrap()).unwrap();
        assert!(report.starts_with("\x1b[48;10;60"), "{report:?}");
    }

    #[test]
    fn queries_are_answered() {
        let mut screen = Screen::new(40, 6).unwrap();
        // Primary device attributes.
        let reply = screen.feed(b"\x1b[c");
        assert!(reply.starts_with(b"\x1b[?"), "{reply:?}");
    }
}
