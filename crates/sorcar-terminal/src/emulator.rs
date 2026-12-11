//! Headless VT emulation, with a serializable screen and plain scrollback.

mod events;
mod search;
mod snapshot;

use std::sync::mpsc::{self, Receiver};
use std::time::Instant;

use alacritty_terminal::Term;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::{Config, MIN_COLUMNS, MIN_SCREEN_LINES, Osc52, TermMode};
use alacritty_terminal::vte::Parser;
use alacritty_terminal::vte::ansi::{Handler, NamedPrivateMode, Processor};

use events::{Directory, QueryHandler, ReplyListener};
pub use search::{Match, SearchCursor};
use snapshot::plain_line;
pub use snapshot::{Cell, CellFlags, Color, Cursor, GridSnapshot, NamedColor};

/// A terminal that consumes output bytes without I/O or a graphical display.
pub struct Emulator {
    term: Term<ReplyListener>,
    processor: Processor,
    directory_parser: Parser,
    directory: Directory,
    title: Option<String>,
    events: Receiver<events::Reply>,
    replies: Vec<Vec<u8>>,
}

impl Emulator {
    /// Create a terminal with up to `scrollback_lines` rows of primary-screen history.
    ///
    /// Sizes below two columns or one row are rounded up to those minima.
    pub fn new(cols: usize, rows: usize, scrollback_lines: usize) -> Self {
        let (sender, events) = mpsc::channel();
        let config = Config {
            scrolling_history: scrollback_lines,
            osc52: Osc52::Disabled,
            ..Config::default()
        };
        Self {
            term: Term::new(config, &Size::new(cols, rows), ReplyListener(sender)),
            processor: Processor::new(),
            directory_parser: Parser::new(),
            directory: Directory::default(),
            title: None,
            events,
            replies: Vec::new(),
        }
    }

    /// Process output bytes, retaining incomplete escape sequences and UTF-8 across calls.
    pub fn feed(&mut self, bytes: &[u8]) {
        let mut handler = QueryHandler {
            term: &mut self.term,
            title: &mut self.title,
            events: &self.events,
            replies: &mut self.replies,
        };
        if self
            .processor
            .sync_timeout()
            .sync_timeout()
            .is_some_and(|until| until <= Instant::now())
        {
            self.processor.stop_sync(&mut handler);
        }
        self.directory_parser.advance(&mut self.directory, bytes);
        self.processor.advance(&mut handler, bytes);
        handler.collect_replies();
    }

    /// Resize both screen buffers. The primary screen reflows its wrapped lines.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        self.term.resize(Size::new(cols, rows));
    }

    /// Capture every visible cell and the active screen's scrollback text.
    pub fn snapshot(&self) -> GridSnapshot {
        let grid = self.term.grid();
        let point = grid.cursor.point;
        GridSnapshot {
            cols: grid.columns(),
            rows: grid.screen_lines(),
            cursor: Cursor {
                col: point.column.0,
                row: point.line.0 as usize,
            },
            alt_screen: self.term.mode().contains(TermMode::ALT_SCREEN),
            cells: (0..grid.screen_lines())
                .map(|row| {
                    grid[Line::from(row)][..]
                        .iter()
                        .map(Cell::from_term)
                        .collect()
                })
                .collect(),
            scrollback: self.scrollback_text(),
        }
    }

    /// Restore the captured screen, cursor and plain scrollback into a fresh terminal.
    ///
    /// The history capacity is the number of rows in the snapshot. An alternate-screen
    /// snapshot captures only that screen, so its underlying primary screen starts empty.
    pub fn restore(snapshot: &GridSnapshot) -> Self {
        let mut emulator = Self::new(snapshot.cols, snapshot.rows, snapshot.scrollback.len());
        emulator.restore_history(&snapshot.scrollback);
        if snapshot.alt_screen {
            emulator.term.swap_alt();
        }

        let grid = emulator.term.grid_mut();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        for (row, cells) in snapshot.cells.iter().take(rows).enumerate() {
            for (col, cell) in cells.iter().take(cols).enumerate() {
                grid[Line::from(row)][Column(col)] = cell.to_term();
            }
        }
        grid.cursor.point = Point::new(
            Line::from(snapshot.cursor.row.min(rows - 1)),
            Column(snapshot.cursor.col.min(cols - 1)),
        );
        emulator
    }

    /// Return the active screen's visible rows in display order, with trailing spaces trimmed.
    pub fn visible_text(&self) -> Vec<String> {
        (0..self.term.screen_lines())
            .map(|row| plain_line(&self.term.grid()[Line::from(row)][..]))
            .collect()
    }

    /// Return the active screen's oldest-to-newest history, with trailing spaces trimmed.
    pub fn scrollback_text(&self) -> Vec<String> {
        let grid = self.term.grid();
        (grid.topmost_line().0..0)
            .map(|row| plain_line(&grid[Line(row)][..]))
            .collect()
    }

    /// Return the last title set by OSC 0 or OSC 2.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Return the last valid OSC 7 file URI's decoded path.
    pub fn cwd(&self) -> Option<&str> {
        self.directory.0.as_deref()
    }

    /// Drain terminal query replies in the order they were produced.
    pub fn take_replies(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.replies)
    }

    fn restore_history(&mut self, history: &[String]) {
        if history.is_empty() {
            return;
        }

        // Restore plain text through the same character-width logic as live input, without
        // interpreting escape sequences. Each row is already split at the original wrap.
        self.term
            .unset_private_mode(NamedPrivateMode::LineWrap.into());
        let screen = Line(0)..Line::from(self.term.screen_lines());
        for row in history {
            for c in row.chars().filter(|c| !c.is_control()) {
                self.term.input(c);
            }
            self.term.carriage_return();
            self.term.grid_mut().scroll_up(&screen, 1);
        }
        self.term
            .set_private_mode(NamedPrivateMode::LineWrap.into());
    }
}

struct Size {
    cols: usize,
    rows: usize,
}

impl Size {
    fn new(cols: usize, rows: usize) -> Self {
        Self {
            cols: cols.max(MIN_COLUMNS),
            rows: rows.max(MIN_SCREEN_LINES),
        }
    }
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}
