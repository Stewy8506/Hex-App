//! Local terminal sessions backed by a real PTY.
//!
//! The desktop owns the PTY (not the ACP runtime): a shell is spawned in the
//! active workspace and a reader thread feeds its output into an
//! `alacritty_terminal` emulator (colors, cursor modes, alternate screen,
//! scrollback). The UI renders [`Snapshot`]s of that grid and sends raw key
//! bytes back. Process supervision for agent-spawned commands remains in the
//! runtime gateway and is surfaced separately.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Processor};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};

/// Lines kept above the screen for scrolling back.
pub const SCROLLBACK_LINES: usize = 10_000;
const DEFAULT_COLS: u16 = 100;
const DEFAULT_ROWS: u16 = 30;
const READ_BUFFER: usize = 64 * 1024;

type SharedWriter = Arc<Mutex<Box<dyn Write + Send>>>;

/// Answers the emulator's requests (device status reports and the like)
/// by writing back to the PTY, and records the window title.
#[derive(Clone)]
struct Listener {
    writer: SharedWriter,
    title: Arc<Mutex<Option<String>>>,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(text) => {
                if let Ok(mut writer) = self.writer.lock() {
                    let _ = writer.write_all(text.as_bytes());
                    let _ = writer.flush();
                }
            }
            Event::Title(title) => {
                if let Ok(mut slot) = self.title.lock() {
                    *slot = Some(title);
                }
            }
            Event::ResetTitle => {
                if let Ok(mut slot) = self.title.lock() {
                    *slot = None;
                }
            }
            _ => {}
        }
    }
}

/// A color as the renderer should resolve it against its theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    /// The theme's text color.
    Foreground,
    /// The theme's canvas color (no fill when used as a background).
    Background,
    /// One of the 256 xterm palette entries (0–15 come from the theme).
    Indexed(u8),
    Rgb(u8, u8, u8),
}

/// Consecutive cells of one row that share a style.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    /// First column the run covers.
    pub column: usize,
    /// Columns covered (wide characters count twice).
    pub width: usize,
    pub fg: Paint,
    pub bg: Paint,
    pub bold: bool,
    pub italic: bool,
    pub dim: bool,
    pub underline: bool,
    pub strikeout: bool,
    pub selected: bool,
}

impl Run {
    fn same_style(&self, other: &Run) -> bool {
        self.fg == other.fg
            && self.bg == other.bg
            && self.bold == other.bold
            && self.italic == other.italic
            && self.dim == other.dim
            && self.underline == other.underline
            && self.strikeout == other.strikeout
            && self.selected == other.selected
    }

    /// Blank and unstyled: safe to drop from the end of a row.
    fn is_plain_blank(&self) -> bool {
        self.bg == Paint::Background
            && !self.selected
            && !self.underline
            && !self.strikeout
            && self.text.chars().all(|c| c == ' ')
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorKind {
    Block,
    Underline,
    Beam,
    HollowBlock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorPos {
    pub row: usize,
    pub column: usize,
    pub kind: CursorKind,
}

/// Everything the UI needs to draw one frame of the terminal.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub rows: Vec<Vec<Run>>,
    pub columns: usize,
    /// `None` when hidden by the program or scrolled out of view.
    pub cursor: Option<CursorPos>,
    /// Lines scrolled back from the bottom; 0 follows output.
    pub display_offset: usize,
    pub history: usize,
    pub alt_screen: bool,
}

/// Terminal modes that change how keys and pastes are encoded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InputModes {
    pub app_cursor: bool,
    pub bracketed_paste: bool,
    pub alt_screen: bool,
    pub alternate_scroll: bool,
}

/// Selection granularity: drag, double-click and triple-click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectKind {
    Simple,
    Word,
    Line,
}

/// Live PTY-backed shell plus its emulator.
pub struct TerminalSession {
    master: Box<dyn MasterPty + Send>,
    writer: SharedWriter,
    child: Option<Box<dyn Child + Send + Sync>>,
    #[cfg_attr(not(unix), allow(dead_code))]
    child_pid: Option<u32>,
    term: Arc<Mutex<Term<Listener>>>,
    title: Arc<Mutex<Option<String>>>,
    exited: Arc<AtomicBool>,
    rows: u16,
    cols: u16,
}

/// A spawned terminal and the channel that signals parsed output.
pub struct SpawnedTerminal {
    pub session: TerminalSession,
    pub output: tokio::sync::mpsc::UnboundedReceiver<()>,
}

/// The interactive shell a new terminal starts: `$SHELL` on Unix, PowerShell on Windows.
pub fn default_shell() -> String {
    #[cfg(windows)]
    {
        "powershell.exe".to_string()
    }
    #[cfg(not(windows))]
    {
        std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string())
    }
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
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        command.env("TERM_PROGRAM", "Hex");
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|error| format!("Could not start {shell}: {error}"))?;
        drop(pair.slave);
        let child_pid = child.process_id();

        let reader = pair
            .master
            .try_clone_reader()
            .map_err(|error| format!("Could not read the terminal: {error}"))?;
        let writer: SharedWriter =
            Arc::new(Mutex::new(pair.master.take_writer().map_err(|error| {
                format!("Could not write to the terminal: {error}")
            })?));
        let title = Arc::new(Mutex::new(None));
        let listener = Listener {
            writer: Arc::clone(&writer),
            title: Arc::clone(&title),
        };
        let term = Arc::new(Mutex::new(Term::new(
            Config {
                scrolling_history: SCROLLBACK_LINES,
                ..Config::default()
            },
            &TermSize::new(DEFAULT_COLS as usize, DEFAULT_ROWS as usize),
            listener,
        )));
        let exited = Arc::new(AtomicBool::new(false));
        let (output, receiver) = tokio::sync::mpsc::unbounded_channel();

        let term_for_thread = Arc::clone(&term);
        let exited_for_thread = Arc::clone(&exited);
        std::thread::Builder::new()
            .name("hex-terminal-reader".to_string())
            .spawn(move || {
                let mut reader = reader;
                let mut parser: Processor = Processor::new();
                let mut buffer = vec![0u8; READ_BUFFER];
                loop {
                    match reader.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(read) => {
                            if let Ok(mut term) = term_for_thread.lock() {
                                parser.advance(&mut *term, &buffer[..read]);
                            }
                            if output.send(()).is_err() {
                                return;
                            }
                        }
                    }
                }
                exited_for_thread.store(true, Ordering::SeqCst);
                let _ = output.send(());
            })
            .map_err(|error| format!("Could not start the terminal reader: {error}"))?;

        Ok(SpawnedTerminal {
            session: Self {
                master: pair.master,
                writer,
                child: Some(child),
                child_pid,
                term,
                title,
                exited,
                rows: DEFAULT_ROWS,
                cols: DEFAULT_COLS,
            },
            output: receiver,
        })
    }

    pub fn write(&mut self, data: &str) -> Result<(), String> {
        self.write_bytes(data.as_bytes())
    }

    /// Sends raw input to the program and returns the view to the bottom,
    /// like any terminal does on a keypress.
    pub fn write_bytes(&mut self, data: &[u8]) -> Result<(), String> {
        self.scroll_to_bottom();
        let mut writer = self
            .writer
            .lock()
            .map_err(|_| "The terminal writer is unavailable".to_string())?;
        writer
            .write_all(data)
            .and_then(|_| writer.flush())
            .map_err(|error| format!("Could not write to the terminal: {error}"))
    }

    /// Pastes text the way terminals do: bracketed when the program asked
    /// for it (with escapes stripped so a paste can't end the bracket),
    /// otherwise with newlines sent as carriage returns.
    pub fn paste(&mut self, text: &str) -> Result<(), String> {
        let bytes = encode_paste(text, self.modes().bracketed_paste);
        self.write_bytes(&bytes)
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        let (rows, cols) = (rows.max(2), cols.max(10));
        if (rows, cols) == (self.rows, self.cols) {
            return;
        }
        self.rows = rows;
        self.cols = cols;
        if let Ok(mut term) = self.term.lock() {
            term.resize(TermSize::new(cols as usize, rows as usize));
        }
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
    }

    pub fn size(&self) -> (u16, u16) {
        (self.rows, self.cols)
    }

    pub fn modes(&self) -> InputModes {
        self.term
            .lock()
            .map(|term| {
                let mode = *term.mode();
                InputModes {
                    app_cursor: mode.contains(TermMode::APP_CURSOR),
                    bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
                    alt_screen: mode.contains(TermMode::ALT_SCREEN),
                    alternate_scroll: mode.contains(TermMode::ALTERNATE_SCROLL),
                }
            })
            .unwrap_or_default()
    }

    /// The title the shell or program set, if any.
    pub fn title(&self) -> Option<String> {
        self.title.lock().ok().and_then(|title| title.clone())
    }

    /// The shell has exited and the PTY closed.
    pub fn exited(&self) -> bool {
        self.exited.load(Ordering::SeqCst)
    }

    /// Scrolls history by `lines`; positive goes back in time.
    pub fn scroll(&mut self, lines: i32) {
        if let Ok(mut term) = self.term.lock() {
            term.scroll_display(Scroll::Delta(lines));
        }
    }

    pub fn scroll_to_bottom(&mut self) {
        if let Ok(mut term) = self.term.lock() {
            if term.grid().display_offset() != 0 {
                term.scroll_display(Scroll::Bottom);
            }
        }
    }

    /// Drops the scrollback, for the Clear button.
    pub fn clear_history(&mut self) {
        if let Ok(mut term) = self.term.lock() {
            term.grid_mut().clear_history();
        }
    }

    /// Starts a selection at a visible cell (`row` counts from the top of
    /// the view). `right_half` says which half of the cell was hit.
    pub fn start_selection(
        &mut self,
        row: usize,
        column: usize,
        right_half: bool,
        kind: SelectKind,
    ) {
        if let Ok(mut term) = self.term.lock() {
            let point = view_point(&term, row, column);
            let ty = match kind {
                SelectKind::Simple => SelectionType::Simple,
                SelectKind::Word => SelectionType::Semantic,
                SelectKind::Line => SelectionType::Lines,
            };
            term.selection = Some(Selection::new(ty, point, side(right_half)));
        }
    }

    pub fn update_selection(&mut self, row: usize, column: usize, right_half: bool) {
        if let Ok(mut term) = self.term.lock() {
            let point = view_point(&term, row, column);
            if let Some(selection) = term.selection.as_mut() {
                selection.update(point, side(right_half));
            }
        }
    }

    pub fn clear_selection(&mut self) {
        if let Ok(mut term) = self.term.lock() {
            term.selection = None;
        }
    }

    /// Selects the whole buffer, scrollback included.
    pub fn select_all(&mut self) {
        if let Ok(mut term) = self.term.lock() {
            let top = Point::new(term.grid().topmost_line(), Column(0));
            let bottom = Point::new(term.grid().bottommost_line(), term.grid().last_column());
            let mut selection = Selection::new(SelectionType::Simple, top, Side::Left);
            selection.update(bottom, Side::Right);
            term.selection = Some(selection);
        }
    }

    pub fn selection_text(&self) -> Option<String> {
        self.term
            .lock()
            .ok()
            .and_then(|term| term.selection_to_string())
            .filter(|text| !text.is_empty())
    }

    pub fn snapshot(&self) -> Snapshot {
        let Ok(term) = self.term.lock() else {
            return Snapshot::default();
        };
        snapshot_of(&term)
    }

    /// Every line from the top of the scrollback to the bottom of the
    /// screen, without trailing blanks.
    pub fn text_lines(&self) -> Vec<String> {
        let Ok(term) = self.term.lock() else {
            return Vec::new();
        };
        let grid = term.grid();
        let columns = grid.columns();
        (grid.topmost_line().0..=grid.bottommost_line().0)
            .map(|line| {
                let row = &grid[Line(line)];
                (0..columns)
                    .map(|column| &row[Column(column)])
                    .filter(|cell| !cell.flags.contains(Flags::WIDE_CHAR_SPACER))
                    .map(|cell| cell.c)
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }

    /// Name of the program running in the foreground, when it is not the
    /// shell itself (a build, `vim`, a server). Closing would kill it.
    pub fn foreground_process(&self) -> Option<String> {
        if self.exited() {
            return None;
        }
        #[cfg(unix)]
        {
            let leader = self.master.process_group_leader()?;
            if leader <= 0 || Some(leader as u32) == self.child_pid {
                return None;
            }
            Some(process_name(leader).unwrap_or_else(|| format!("process {leader}")))
        }
        // ConPTY has no foreground process group to ask about.
        #[cfg(not(unix))]
        {
            None
        }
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

fn side(right_half: bool) -> Side {
    if right_half {
        Side::Right
    } else {
        Side::Left
    }
}

/// Grid point for a visible cell, accounting for scrollback.
fn view_point<T>(term: &Term<T>, row: usize, column: usize) -> Point {
    let grid = term.grid();
    let row = row.min(grid.screen_lines().saturating_sub(1));
    let column = column.min(grid.columns().saturating_sub(1));
    Point::new(
        Line(row as i32 - grid.display_offset() as i32),
        Column(column),
    )
}

fn paint_of(color: Color, colors: &alacritty_terminal::term::color::Colors) -> Paint {
    match color {
        Color::Spec(rgb) => Paint::Rgb(rgb.r, rgb.g, rgb.b),
        Color::Indexed(index) => match colors[index as usize] {
            // A program redefined this palette entry (OSC 4).
            Some(rgb) => Paint::Rgb(rgb.r, rgb.g, rgb.b),
            None => Paint::Indexed(index),
        },
        Color::Named(named) => {
            if let Some(rgb) = colors[named] {
                return Paint::Rgb(rgb.r, rgb.g, rgb.b);
            }
            let index = named as usize;
            match named {
                NamedColor::Foreground
                | NamedColor::BrightForeground
                | NamedColor::DimForeground
                | NamedColor::Cursor => Paint::Foreground,
                NamedColor::Background => Paint::Background,
                _ if index < 16 => Paint::Indexed(index as u8),
                // Dim variants (DimBlack..DimWhite) map onto 0–7.
                _ => Paint::Indexed((index - NamedColor::DimBlack as usize).min(7) as u8),
            }
        }
    }
}

fn run_for(
    cell: &Cell,
    column: usize,
    selected: bool,
    colors: &alacritty_terminal::term::color::Colors,
) -> Run {
    let flags = cell.flags;
    let mut fg = paint_of(cell.fg, colors);
    let mut bg = paint_of(cell.bg, colors);
    // Bold text in the low 8 colors shows the bright variant, as xterm does.
    if flags.contains(Flags::BOLD) {
        if let Paint::Indexed(index @ 0..=7) = fg {
            fg = Paint::Indexed(index + 8);
        }
    }
    if flags.contains(Flags::INVERSE) {
        std::mem::swap(&mut fg, &mut bg);
    }
    let text = if flags.contains(Flags::HIDDEN) || cell.c == '\t' || cell.c < ' ' {
        ' '.to_string()
    } else {
        let mut text = cell.c.to_string();
        if let Some(zerowidth) = cell.zerowidth() {
            text.extend(zerowidth);
        }
        text
    };
    Run {
        text,
        column,
        width: if flags.contains(Flags::WIDE_CHAR) {
            2
        } else {
            1
        },
        fg,
        bg,
        bold: flags.contains(Flags::BOLD),
        italic: flags.contains(Flags::ITALIC),
        dim: flags.contains(Flags::DIM),
        underline: flags.intersects(Flags::ALL_UNDERLINES),
        strikeout: flags.contains(Flags::STRIKEOUT),
        selected,
    }
}

fn snapshot_of<T: EventListener>(term: &Term<T>) -> Snapshot {
    let content = term.renderable_content();
    let display_offset = content.display_offset;
    let colors = content.colors;
    let selection = content.selection;
    let screen_lines = term.grid().screen_lines();
    let columns = term.grid().columns();
    let mut rows: Vec<Vec<Run>> = vec![Vec::new(); screen_lines];
    for indexed in content.display_iter {
        if indexed.cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            continue;
        }
        let row = indexed.point.line.0 + display_offset as i32;
        if row < 0 || row as usize >= screen_lines {
            continue;
        }
        let selected = selection.is_some_and(|range| range.contains(indexed.point));
        let run = run_for(indexed.cell, indexed.point.column.0, selected, colors);
        let runs = &mut rows[row as usize];
        match runs.last_mut() {
            Some(last) if last.same_style(&run) && last.column + last.width == run.column => {
                last.text.push_str(&run.text);
                last.width += run.width;
            }
            _ => runs.push(run),
        }
    }
    for runs in &mut rows {
        while runs.last().is_some_and(Run::is_plain_blank) {
            runs.pop();
        }
        // Blank cells merged into the last run need no element either.
        if let Some(last) = runs.last_mut() {
            if last.bg == Paint::Background && !last.selected && !last.underline && !last.strikeout
            {
                let trimmed = last.text.trim_end_matches(' ').len();
                last.width -= last.text.len() - trimmed;
                last.text.truncate(trimmed);
            }
        }
    }

    let cursor_point = content.cursor.point;
    let cursor_row = cursor_point.line.0 + display_offset as i32;
    let cursor = match content.cursor.shape {
        CursorShape::Hidden => None,
        _ if cursor_row < 0 || cursor_row as usize >= screen_lines => None,
        shape => Some(CursorPos {
            row: cursor_row as usize,
            column: cursor_point.column.0,
            kind: match shape {
                CursorShape::Underline => CursorKind::Underline,
                CursorShape::Beam => CursorKind::Beam,
                CursorShape::HollowBlock => CursorKind::HollowBlock,
                _ => CursorKind::Block,
            },
        }),
    };

    Snapshot {
        rows,
        columns,
        cursor,
        display_offset,
        history: term.grid().history_size(),
        alt_screen: content.mode.contains(TermMode::ALT_SCREEN),
    }
}

/// Bytes for pasted text; see [`TerminalSession::paste`].
pub fn encode_paste(text: &str, bracketed: bool) -> Vec<u8> {
    if bracketed {
        let clean: String = text.chars().filter(|&c| c != '\u{1b}').collect();
        format!("\u{1b}[200~{clean}\u{1b}[201~").into_bytes()
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}

/// Modifier state for [`encode_key`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyMods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl KeyMods {
    /// xterm's modifier parameter (`1 + shift + 2·alt + 4·ctrl`).
    fn param(self) -> u8 {
        1 + u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.ctrl)
    }
}

/// Encodes a key press the way xterm does. `key` is the key name (`a`,
/// `enter`, `left`, `f5`); `typed` is the text the key produces, if any.
/// Returns `None` for keys the terminal doesn't send.
pub fn encode_key(
    key: &str,
    typed: Option<&str>,
    mods: KeyMods,
    app_cursor: bool,
) -> Option<Vec<u8>> {
    let esc = |rest: &str| format!("\u{1b}{rest}").into_bytes();
    let modified = mods.shift || mods.alt || mods.ctrl;
    // Cursor keys and Home/End: `ESC [ 1;m X` with modifiers, else
    // `ESC O X` in application-cursor mode, else `ESC [ X`.
    let cursor_key = |letter: char| {
        if modified {
            esc(&format!("[1;{}{letter}", mods.param()))
        } else if app_cursor {
            esc(&format!("O{letter}"))
        } else {
            esc(&format!("[{letter}"))
        }
    };
    // Keys like PageUp: `ESC [ n ~`, or `ESC [ n;m ~` with modifiers.
    let tilde_key = |number: u8| {
        if modified {
            esc(&format!("[{number};{}~", mods.param()))
        } else {
            esc(&format!("[{number}~"))
        }
    };
    // F1–F4: `ESC O X`, or `ESC [ 1;m X` with modifiers.
    let fn_key = |letter: char| {
        if modified {
            esc(&format!("[1;{}{letter}", mods.param()))
        } else {
            esc(&format!("O{letter}"))
        }
    };
    let bytes = match key {
        // Option+arrows jump by word, as in Terminal.app and iTerm.
        "left" if mods.alt && !mods.ctrl && !mods.shift => esc("b"),
        "right" if mods.alt && !mods.ctrl && !mods.shift => esc("f"),
        "up" => cursor_key('A'),
        "down" => cursor_key('B'),
        "right" => cursor_key('C'),
        "left" => cursor_key('D'),
        "home" => cursor_key('H'),
        "end" => cursor_key('F'),
        "insert" => tilde_key(2),
        "delete" => tilde_key(3),
        "pageup" => tilde_key(5),
        "pagedown" => tilde_key(6),
        "f1" => fn_key('P'),
        "f2" => fn_key('Q'),
        "f3" => fn_key('R'),
        "f4" => fn_key('S'),
        "f5" => tilde_key(15),
        "f6" => tilde_key(17),
        "f7" => tilde_key(18),
        "f8" => tilde_key(19),
        "f9" => tilde_key(20),
        "f10" => tilde_key(21),
        "f11" => tilde_key(23),
        "f12" => tilde_key(24),
        "enter" => {
            if mods.alt {
                esc("\r")
            } else {
                b"\r".to_vec()
            }
        }
        "tab" if mods.shift => esc("[Z"),
        "tab" => b"\t".to_vec(),
        "escape" => b"\x1b".to_vec(),
        "backspace" => {
            if mods.ctrl {
                vec![0x08]
            } else if mods.alt {
                b"\x1b\x7f".to_vec()
            } else {
                vec![0x7f]
            }
        }
        "space" if mods.ctrl => vec![0],
        _ if mods.ctrl => {
            let mut chars = key.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else {
                return None;
            };
            let byte = match c.to_ascii_lowercase() {
                c @ 'a'..='z' => c as u8 - b'a' + 1,
                '@' | '2' => 0,
                '[' | '3' => 0x1b,
                '\\' | '4' => 0x1c,
                ']' | '5' => 0x1d,
                '^' | '6' => 0x1e,
                '_' | '-' | '7' => 0x1f,
                '8' | '?' => 0x7f,
                _ => return None,
            };
            if mods.alt {
                vec![0x1b, byte]
            } else {
                vec![byte]
            }
        }
        "space" => {
            if mods.alt {
                b"\x1b ".to_vec()
            } else {
                b" ".to_vec()
            }
        }
        _ => {
            let text = typed.filter(|text| !text.is_empty())?;
            text.as_bytes().to_vec()
        }
    };
    Some(bytes)
}

#[cfg(unix)]
fn process_name(pid: i32) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: the buffer is valid for its full length for the call.
        let written =
            unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
        if written <= 0 {
            return None;
        }
        buffer.truncate(written as usize);
        let path = String::from_utf8_lossy(&buffer).into_owned();
        Path::new(&path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .ok()
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term(cols: usize, rows: usize) -> Term<alacritty_terminal::event::VoidListener> {
        Term::new(
            Config {
                scrolling_history: 100,
                ..Config::default()
            },
            &TermSize::new(cols, rows),
            alacritty_terminal::event::VoidListener,
        )
    }

    fn feed<T: EventListener>(term: &mut Term<T>, text: &str) {
        let mut parser: Processor = Processor::new();
        parser.advance(term, text.as_bytes());
    }

    fn row_text(snapshot: &Snapshot, row: usize) -> String {
        snapshot.rows[row]
            .iter()
            .map(|run| run.text.as_str())
            .collect()
    }

    #[test]
    fn colors_and_styles_become_runs() {
        let mut term = term(20, 4);
        feed(
            &mut term,
            "plain \x1b[1;31mred\x1b[0m \x1b[38;2;1;2;3mrgb\x1b[7m inv",
        );
        let snapshot = snapshot_of(&term);
        let runs = &snapshot.rows[0];
        assert_eq!(row_text(&snapshot, 0), "plain red rgb inv");
        let red = runs.iter().find(|run| run.text == "red").expect("red run");
        // Bold red shows as bright red.
        assert_eq!(red.fg, Paint::Indexed(9));
        assert!(red.bold);
        let rgb = runs.iter().find(|run| run.text == "rgb").expect("rgb run");
        assert_eq!(rgb.fg, Paint::Rgb(1, 2, 3));
        let inverse = runs
            .iter()
            .find(|run| run.text == " inv")
            .expect("inverse run");
        assert_eq!(inverse.bg, Paint::Rgb(1, 2, 3));
        assert_eq!(inverse.fg, Paint::Background);
        assert_eq!(snapshot.cursor.map(|c| (c.row, c.column)), Some((0, 17)));
    }

    #[test]
    fn alternate_screen_hides_and_restores_the_shell() {
        let mut term = term(20, 4);
        feed(&mut term, "$ vim");
        feed(&mut term, "\x1b[?1049h\x1b[2J\x1b[Hediting");
        let snapshot = snapshot_of(&term);
        assert!(snapshot.alt_screen);
        assert_eq!(row_text(&snapshot, 0), "editing");
        feed(&mut term, "\x1b[?1049l");
        let snapshot = snapshot_of(&term);
        assert!(!snapshot.alt_screen);
        assert_eq!(row_text(&snapshot, 0), "$ vim");
    }

    #[test]
    fn scrollback_and_selection_follow_the_view() {
        let mut term = term(10, 3);
        for index in 0..10 {
            feed(&mut term, &format!("line{index}\r\n"));
        }
        assert_eq!(term.grid().history_size(), 8);
        term.scroll_display(Scroll::Delta(2));
        let snapshot = snapshot_of(&term);
        assert_eq!(snapshot.display_offset, 2);
        assert_eq!(row_text(&snapshot, 0), "line6");
        assert!(snapshot.cursor.is_none(), "the prompt row is scrolled away");

        let point = view_point(&term, 0, 0);
        let mut selection = Selection::new(SelectionType::Simple, point, Side::Left);
        selection.update(view_point(&term, 1, 4), Side::Right);
        term.selection = Some(selection);
        assert_eq!(term.selection_to_string().as_deref(), Some("line6\nline7"));
        assert!(snapshot_of(&term).rows[0].iter().all(|run| run.selected));
    }

    #[test]
    fn keys_encode_like_xterm() {
        let none = KeyMods::default();
        let ctrl = KeyMods { ctrl: true, ..none };
        let alt = KeyMods { alt: true, ..none };
        let shift = KeyMods {
            shift: true,
            ..none
        };
        let key = |k, typed, mods, app| encode_key(k, typed, mods, app).unwrap();
        assert_eq!(key("c", Some("c"), ctrl, false), vec![3]);
        assert_eq!(key("r", None, ctrl, false), vec![0x12]);
        assert_eq!(key("up", None, none, false), b"\x1b[A");
        assert_eq!(key("up", None, none, true), b"\x1bOA");
        assert_eq!(key("left", None, shift, true), b"\x1b[1;2D");
        assert_eq!(key("left", None, alt, false), b"\x1bb");
        assert_eq!(key("tab", None, shift, false), b"\x1b[Z");
        assert_eq!(key("backspace", None, none, false), vec![0x7f]);
        assert_eq!(key("pageup", None, none, false), b"\x1b[5~");
        assert_eq!(key("f1", None, none, false), b"\x1bOP");
        assert_eq!(key("f5", None, ctrl, false), b"\x1b[15;5~");
        assert_eq!(key("enter", Some("\r"), none, false), b"\r");
        assert_eq!(key("é", Some("é"), none, false), "é".as_bytes());
        assert_eq!(encode_key("shift", None, shift, false), None);
    }

    #[test]
    fn pastes_are_bracketed_only_when_asked() {
        assert_eq!(encode_paste("a\nb", false), b"a\rb");
        assert_eq!(
            encode_paste("x\x1b[201~y", true),
            b"\x1b[200~x[201~y\x1b[201~"
        );
    }

    #[test]
    fn spawns_a_shell_and_round_trips_output() {
        let cwd = std::env::temp_dir();
        let spawned = TerminalSession::spawn("sh", &cwd).expect("spawn sh");
        let mut session = spawned.session;
        let mut output = spawned.output;
        session
            .write("printf 'hex-%s\\n' terminal\r")
            .expect("write");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let text = session.text_lines().join("\n");
            if text.contains("hex-terminal") {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "timed out: {text}");
            let _ = output.blocking_recv();
        }
        assert_eq!(session.foreground_process(), None);
        session.kill();
    }
}
