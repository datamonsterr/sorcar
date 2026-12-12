//! Mouse selection over a terminal grid (no gpui).

use sorcar_terminal::emulator::GridSnapshot;

/// Zero-based cell position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct CellPos {
    /// Row from the top; ordering compares rows first.
    pub row: usize,
    /// Column from the left.
    pub col: usize,
}

/// Selection between the cell where the drag started and its current end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    /// Cell where the mouse went down.
    pub anchor: CellPos,
    /// Cell under the mouse now.
    pub head: CellPos,
}

impl Selection {
    /// Starts a selection at one cell.
    pub fn new(at: CellPos) -> Self {
        Self {
            anchor: at,
            head: at,
        }
    }
    /// Returns `(start, end)` in reading order, both inclusive.
    pub fn normalised(&self) -> (CellPos, CellPos) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }
    /// Whether a cell lies inside the selection.
    pub fn contains(&self, pos: CellPos) -> bool {
        let (start, end) = self.normalised();
        pos >= start && pos <= end
    }
    /// Extracts the selected text: rows joined by `\n`, trailing spaces trimmed per row,
    /// wide-glyph spacer cells skipped.
    pub fn text(&self, snapshot: &GridSnapshot) -> String {
        let (start, end) = self.normalised();
        let mut lines = Vec::new();
        for row in start.row..=end.row.min(snapshot.cells.len().saturating_sub(1)) {
            let Some(cells) = snapshot.cells.get(row) else {
                break;
            };
            let mut from = if row == start.row { start.col } else { 0 };
            if cells.get(from).is_some_and(|c| c.flags.wide_spacer) {
                from = from.saturating_sub(1);
            }
            let to = if row == end.row {
                end.col
            } else {
                cells.len().saturating_sub(1)
            };
            let mut line = String::new();
            for (col, cell) in cells.iter().enumerate() {
                if col < from || col > to {
                    continue;
                }
                if cell.flags.wide_spacer || cell.flags.leading_wide_spacer {
                    continue;
                }
                line.push(if cell.character == '\t' {
                    ' '
                } else {
                    cell.character
                });
                line.extend(&cell.combining);
            }
            lines.push(line.trim_end_matches(' ').to_owned());
        }
        lines.join("\n")
    }
}
