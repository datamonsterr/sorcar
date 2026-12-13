//! Styled rows built from emulator grid snapshots (no gpui).

use sorcar_terminal::emulator::{Cell, GridSnapshot};

use super::palette::{self, DEFAULT_PALETTE};

/// A run of adjacent cells that share one style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    /// First column covered by the span.
    pub start_col: usize,
    /// Number of terminal columns covered, wide glyphs counting two.
    pub width_cols: usize,
    /// Text of the span; wide-glyph spacer cells contribute nothing.
    pub text: String,
    /// Foreground RGB after inverse video.
    pub fg: u32,
    /// Background RGB after inverse video, or `None` for the default background.
    pub bg: Option<u32>,
    /// Bold text.
    pub bold: bool,
    /// Italic text.
    pub italic: bool,
    /// Underlined text.
    pub underline: bool,
}

type Style = (u32, Option<u32>, bool, bool, bool);

fn style_of(cell: &Cell, palette: &[u32; 18]) -> Style {
    let mut fg = palette::resolve(cell.fg, palette);
    let mut bg = palette::resolve(cell.bg, palette);
    if cell.flags.inverse {
        let (f, b) = (fg.unwrap_or(palette[16]), bg.unwrap_or(palette[17]));
        fg = Some(b);
        bg = Some(f);
    }
    (
        fg.unwrap_or(palette[16]),
        bg,
        cell.flags.bold,
        cell.flags.italic,
        cell.flags.underline,
    )
}

fn push_text(text: &mut String, cell: &Cell) {
    if cell.flags.wide_spacer || cell.flags.leading_wide_spacer {
        return;
    }
    text.push(if cell.character == '\t' {
        ' '
    } else {
        cell.character
    });
    text.extend(&cell.combining);
}

/// Builds one span list per row. Trailing blank default-background cells produce no span.
pub fn styled_rows(snapshot: &GridSnapshot) -> Vec<Vec<Span>> {
    styled_rows_with_palette(snapshot, &DEFAULT_PALETTE)
}

/// Builds styled rows using ANSI colors 0–15 followed by the default foreground and background.
pub fn styled_rows_with_palette(snapshot: &GridSnapshot, palette: &[u32; 18]) -> Vec<Vec<Span>> {
    snapshot
        .cells
        .iter()
        .map(|row| row_spans(row, palette))
        .collect()
}

fn is_blank(cell: &Cell, palette: &[u32; 18]) -> bool {
    let style = style_of(cell, palette);
    (cell.character == ' ' || cell.character == '\0')
        && cell.combining.is_empty()
        && style.1.is_none()
        && !style.4
}

fn row_spans(row: &[Cell], palette: &[u32; 18]) -> Vec<Span> {
    let used = row
        .iter()
        .rposition(|c| !is_blank(c, palette))
        .map_or(0, |i| i + 1);
    let row = &row[..used];
    let mut spans: Vec<Span> = Vec::new();
    let mut current: Option<(Span, Style)> = None;
    for (col, cell) in row.iter().enumerate() {
        let style = style_of(cell, palette);
        match &mut current {
            Some((span, existing)) if *existing == style => {
                span.width_cols += 1;
                push_text(&mut span.text, cell);
            }
            _ => {
                if let Some((span, _)) = current.take() {
                    spans.push(span);
                }
                let mut text = String::new();
                push_text(&mut text, cell);
                current = Some((
                    Span {
                        start_col: col,
                        width_cols: 1,
                        text,
                        fg: style.0,
                        bg: style.1,
                        bold: style.2,
                        italic: style.3,
                        underline: style.4,
                    },
                    style,
                ));
            }
        }
    }
    spans.extend(current.map(|(span, _)| span));
    spans
}

#[cfg(test)]
#[path = "grid_tests.rs"]
mod tests;
