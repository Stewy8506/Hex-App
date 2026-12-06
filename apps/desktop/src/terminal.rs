//! Local terminal sessions backed by a real PTY.
//!
//! The desktop owns the PTY (not the ACP runtime): a shell is spawned in the
//! active workspace, a reader thread parses its ANSI stream into
//! [`TerminalScreen`], and the UI renders the parsed screen and writes input
//! back to the PTY. Process supervision for agent-spawned commands remains in
//! the runtime gateway and is surfaced separately.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use vte::{Params, Perform};

/// Rows kept in the parsed screen before the oldest scroll off.
const SCROLLBACK_LINES: usize = 5_000;
const DEFAULT_COLS: u16 = 100;
const DEFAULT_ROWS: u16 = 30;
const READ_BUFFER: usize = 8 * 1024;

/// Parsed terminal contents. Plain text is kept; SGR colors are ignored.
#[derive(Debug)]
pub struct TerminalScreen {
    lines: Vec<Vec<char>>,
    cursor_row: usize,
    cursor_col: usize,
}

impl Default for TerminalScreen {
    fn default() -> Self {
        Self {
            lines: vec![Vec::new()],
            cursor_row: 0,
            cursor_col: 0,
        }
    }
}

impl TerminalScreen {
    /// Parses one chunk of PTY output. `parser` must persist across chunks so
    /// escape sequences split over reads still decode.
    pub fn advance(&mut self, parser: &mut vte::Parser, bytes: &[u8]) {
        parser.advance(self, bytes);
    }

    pub fn text_lines(&self) -> Vec<String> {
        self.lines
            .iter()
            .map(|line| line.iter().collect::<String>().trim_end().to_string())
            .collect()
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    fn line_mut(&mut self, row: usize) -> &mut Vec<char> {
        while self.lines.len() <= row {
            self.lines.push(Vec::new());
        }
        &mut self.lines[row]
    }

    fn trim_scrollback(&mut self) {
        if self.lines.len() > SCROLLBACK_LINES {
            let excess = self.lines.len() - SCROLLBACK_LINES;
            self.lines.drain(..excess);
            self.cursor_row = self.cursor_row.saturating_sub(excess);
        }
    }
}

impl Perform for TerminalScreen {
    fn print(&mut self, c: char) {
        let (row, col) = (self.cursor_row, self.cursor_col);
        let line = self.line_mut(row);
        while line.len() < col {
            line.push(' ');
        }
        if col < line.len() {
            line[col] = c;
        } else {
            line.push(c);
        }
        self.cursor_col += 1;
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            b'\n' | 0x0b | 0x0c => {
                self.cursor_row += 1;
                self.cursor_col = 0;
                self.line_mut(self.cursor_row);
                self.trim_scrollback();
            }
            b'\r' => self.cursor_col = 0,
            0x08 => self.cursor_col = self.cursor_col.saturating_sub(1),
            0x07 | 0x00 => {}
            _ => {}
        }
    }

    fn csi_dispatch(
        &mut self,
        params: &Params,
        _intermediates: &[u8],
        _ignore: bool,
        action: char,
    ) {
        let values: Vec<usize> = params
            .iter()
            .map(|param| param.first().copied().unwrap_or(0) as usize)
            .collect();
        let first = values.first().copied().unwrap_or(0);
        match action {
            'm' => {}
            'K' => {
                let col = self.cursor_col;
                let line = self.line_mut(self.cursor_row);
                match first {
                    1 => line.truncate(col.min(line.len())),
                    2 => line.clear(),
                    _ => line.truncate(col.min(line.len())),
                }
            }
            'J' => {
                if matches!(first, 2 | 3) {
                    self.lines.clear();
                    self.lines.push(Vec::new());
                    self.cursor_row = 0;
                    self.cursor_col = 0;
                }
            }
            'H' | 'f' => {
                let row = values.first().copied().unwrap_or(1).saturating_sub(1);
                let col = values.get(1).copied().unwrap_or(1).saturating_sub(1);
                self.cursor_row = row;
                self.cursor_col = col;
                self.line_mut(self.cursor_row);
            }
            'A' => self.cursor_row = self.cursor_row.saturating_sub(first.max(1)),
            'B' => {
                self.cursor_row += first.max(1);
                self.line_mut(self.cursor_row);
            }
            'C' => self.cursor_col += first.max(1),
            'D' => self.cursor_col = self.cursor_col.saturating_sub(first.max(1)),
            'G' => self.cursor_col = first.saturating_sub(1),
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, _intermediates: &[u8], _ignore: bool, _byte: u8) {}

    fn hook(&mut self, _params: &Params, _intermediates: &[u8], _ignore: bool, _action: char) {}

    fn put(&mut self, _byte: u8) {}

    fn unhook(&mut self) {}

    fn osc_dispatch(&mut self, _params: &[&[u8]], _bell_terminated: bool) {}
}

/// Live PTY-backed shell plus its parsed screen.
pub struct TerminalSession {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Option<Box<dyn Child + Send + Sync>>,
    screen: Arc<Mutex<TerminalScreen>>,
    rows: u16,
    cols: u16,
}

/// A spawned terminal and the channel that signals parsed output.
pub struct SpawnedTerminal {
    pub session: TerminalSession,
    pub output: tokio::sync::mpsc::UnboundedReceiver<()>,
}

impl TerminalSession {
    /// Spawns `shell` in `cwd` and starts parsing its output.
    pub fn spawn(shell: &str, cwd: &Path) -> Result<SpawnedTerminal, String> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: DEFAULT_ROWS,
                cols: DEFAULT_COLS,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| format!("Could not open a terminal: {error}"))?;

        let mut command = CommandBuilder::new(shell);
        command.cwd(cwd);
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|error| format!("Could not start {shell}: {error}"))?;
        drop(pair.slave);

        let reader = pair
            .master
            .try_clone_reader()
            .map_err(|error| format!("Could not read the terminal: {error}"))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|error| format!("Could not write to the terminal: {error}"))?;
        let screen = Arc::new(Mutex::new(TerminalScreen::default()));
        let screen_for_thread = Arc::clone(&screen);
        let (output, receiver) = tokio::sync::mpsc::unbounded_channel();

        std::thread::Builder::new()
            .name("hex-terminal-reader".to_string())
            .spawn(move || {
                let mut reader = reader;
                let mut parser = vte::Parser::new();
                let mut buffer = [0u8; READ_BUFFER];
                loop {
                    match reader.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(read) => {
                            if let Ok(mut screen) = screen_for_thread.lock() {
                                screen.advance(&mut parser, &buffer[..read]);
                            }
                            if output.send(()).is_err() {
                                break;
                            }
                        }
                    }
                }
            })
            .map_err(|error| format!("Could not start the terminal reader: {error}"))?;

        Ok(SpawnedTerminal {
            session: Self {
                master: pair.master,
                writer,
                child: Some(child),
                screen,
                rows: DEFAULT_ROWS,
                cols: DEFAULT_COLS,
            },
            output: receiver,
        })
    }

    pub fn screen(&self) -> Arc<Mutex<TerminalScreen>> {
        Arc::clone(&self.screen)
    }

    pub fn write(&mut self, data: &str) -> Result<(), String> {
        self.writer
            .write_all(data.as_bytes())
            .and_then(|_| self.writer.flush())
            .map_err(|error| format!("Could not write to the terminal: {error}"))
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        if (rows, cols) == (self.rows, self.cols) {
            return;
        }
        self.rows = rows;
        self.cols = cols;
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
    }

    pub fn kill(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
        }
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(screen: &mut TerminalScreen, parser: &mut vte::Parser, text: &str) {
        screen.advance(parser, text.as_bytes());
    }

    #[test]
    fn prints_text_and_handles_carriage_returns() {
        let mut screen = TerminalScreen::default();
        let mut parser = vte::Parser::new();
        feed(&mut screen, &mut parser, "hello\r\nworld");
        assert_eq!(screen.text_lines(), vec!["hello", "world"]);
    }

    #[test]
    fn erase_line_and_cursor_moves_are_applied() {
        let mut screen = TerminalScreen::default();
        let mut parser = vte::Parser::new();
        feed(&mut screen, &mut parser, "abcdef\r");
        feed(&mut screen, &mut parser, "XY");
        assert_eq!(screen.text_lines(), vec!["XYcdef"]);
        feed(&mut screen, &mut parser, "\r\x1b[K");
        assert_eq!(screen.text_lines(), vec![""]);
        feed(&mut screen, &mut parser, "\x1b[2J");
        assert_eq!(screen.text_lines(), vec![""]);
    }

    #[test]
    fn scrolls_past_the_scrollback_cap() {
        let mut screen = TerminalScreen::default();
        let mut parser = vte::Parser::new();
        for index in 0..(SCROLLBACK_LINES + 50) {
            feed(&mut screen, &mut parser, &format!("line{index}\r\n"));
        }
        assert!(screen.line_count() <= SCROLLBACK_LINES + 1);
        assert_eq!(screen.text_lines().last().map(String::as_str), Some(""));
    }

    #[test]
    fn spawns_a_shell_and_round_trips_output() {
        let cwd = std::env::temp_dir();
        let spawned = TerminalSession::spawn("sh", &cwd).expect("spawn sh");
        let mut session = spawned.session;
        let mut output = spawned.output;
        let screen = session.screen();
        session.write("printf hex-terminal\\n").expect("write");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let text = screen.lock().unwrap().text_lines().join("\n");
            if text.contains("hex-terminal") {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "timed out: {text}");
            let _ = output.blocking_recv();
        }
        session.kill();
    }
}
