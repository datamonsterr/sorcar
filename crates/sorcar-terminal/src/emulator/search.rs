use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::search::RegexSearch;

use super::{Emulator, snapshot::append_cell_text};

/// A span of matching terminal columns within one row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    /// Zero-based visible row, or a negative row in scrollback.
    pub line: i32,
    /// First column, inclusive.
    pub col_start: usize,
    /// Last column boundary, exclusive.
    pub col_end: usize,
}

/// Navigation through a fixed list of matches. Navigation wraps at both ends.
#[derive(Clone, Debug, Default)]
pub struct SearchCursor {
    matches: Vec<Match>,
    current: Option<usize>,
}

impl SearchCursor {
    /// Start before the first match when going forward, or after the last when going backward.
    pub fn new(matches: Vec<Match>) -> Self {
        Self {
            matches,
            current: None,
        }
    }

    /// Move backward, wrapping to the last match after the first.
    pub fn prev(&mut self) -> Option<Match> {
        let last = self.matches.len().checked_sub(1)?;
        let index = self
            .current
            .and_then(|index| index.checked_sub(1))
            .unwrap_or(last);
        self.current = Some(index);
        Some(self.matches[index])
    }
}

impl Iterator for SearchCursor {
    type Item = Match;

    /// Move forward, wrapping to the first match after the last.
    ///
    /// With any matches present this iterator cycles indefinitely.
    fn next(&mut self) -> Option<Match> {
        let len = self.matches.len();
        if len == 0 {
            return None;
        }
        let index = self.current.map_or(0, |index| (index + 1) % len);
        self.current = Some(index);
        Some(self.matches[index])
    }
}

impl Emulator {
    /// Find case-sensitive, non-overlapping literal matches in the active screen and history.
    ///
    /// Searches within individual grid rows, from the oldest history row to the bottom
    /// of the screen. Columns measure cells and include both columns of wide glyphs.
    pub fn search(&self, needle: &str) -> Vec<Match> {
        if needle.is_empty() {
            return Vec::new();
        }

        let mut literal = String::from("(?-i:");
        for c in needle.chars() {
            if "\\.+*?()|[]{}^$".contains(c) {
                literal.push('\\');
            }
            literal.push(c);
        }
        literal.push(')');
        let mut regex = RegexSearch::new(&literal).ok();
        let grid = self.term.grid();
        let mut matches = Vec::new();
        for line in grid.topmost_line().0..=grid.bottommost_line().0 {
            let row = &grid[Line(line)][..];
            // Alacritty's search skips wide placeholders and searches only the base
            // codepoint. Search the projected text when cell boundaries differ from it.
            let needs_projection = row.iter().any(|cell| {
                cell.flags.intersects(
                    Flags::WIDE_CHAR | Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER,
                ) || cell.zerowidth().is_some_and(|chars| !chars.is_empty())
                    || cell.c == '\t'
            });
            if let Some(regex) = &mut regex
                && !needs_projection
            {
                self.search_regular_row(line, row, regex, &mut matches);
            } else {
                search_projected_row(line, row, needle, &mut matches);
            }
        }
        matches
    }

    fn search_regular_row(
        &self,
        line: i32,
        row: &[Cell],
        regex: &mut RegexSearch,
        matches: &mut Vec<Match>,
    ) {
        let Some(last) = row.iter().rposition(|cell| cell.c != ' ') else {
            return;
        };
        let end = Point::new(Line(line), Column(last));
        let mut start = Point::new(Line(line), Column(0));
        while start <= end {
            let Some(found) = self.term.regex_search_right(regex, start, end) else {
                break;
            };
            let col_end = found.end().column.0 + 1;
            matches.push(Match {
                line,
                col_start: found.start().column.0,
                col_end,
            });
            start.column = Column(col_end);
        }
    }
}

fn search_projected_row(line: i32, row: &[Cell], needle: &str, matches: &mut Vec<Match>) {
    let mut text = String::new();
    let mut columns = Vec::new();
    for (column, cell) in row.iter().enumerate() {
        append_cell_text(&mut text, cell);
        let has_spacer = cell.flags.contains(Flags::WIDE_CHAR)
            && row
                .get(column + 1)
                .is_some_and(|cell| cell.flags.contains(Flags::WIDE_CHAR_SPACER));
        columns.resize(text.len(), (column, column + 1 + usize::from(has_spacer)));
    }
    for (offset, found) in text.trim_end_matches(' ').match_indices(needle) {
        matches.push(Match {
            line,
            col_start: columns[offset].0,
            col_end: columns[offset + found.len() - 1].1,
        });
    }
}
