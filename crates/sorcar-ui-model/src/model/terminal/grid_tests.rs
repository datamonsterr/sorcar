use super::*;
use crate::model::terminal::selection::{CellPos, Selection};
use crate::model::terminal::{DEFAULT_BG, DEFAULT_FG};
use sorcar_terminal::emulator::Emulator;

fn snapshot(input: &str) -> GridSnapshot {
    let mut emulator = Emulator::new(10, 3, 100);
    emulator.feed(input.as_bytes());
    emulator.snapshot()
}

#[test]
fn spans_split_on_style_and_wide_glyph_takes_two_columns() {
    let rows = styled_rows(&snapshot("a\x1b[31mb世\x1b[0mc"));
    let spans = &rows[0];
    assert_eq!(spans.len(), 3, "{spans:?}");
    assert_eq!((spans[0].start_col, spans[0].width_cols), (0, 1));
    assert_eq!(spans[1].text, "b世");
    assert_eq!((spans[1].start_col, spans[1].width_cols), (1, 3));
    assert_eq!(spans[1].fg, 0xcd3131);
    assert_eq!((spans[2].start_col, spans[2].text.as_str()), (4, "c"));
    assert!(rows[1].is_empty(), "blank rows have no spans");
}

#[test]
fn inverse_swaps_colours() {
    let rows = styled_rows(&snapshot("\x1b[7mx"));
    assert_eq!(rows[0][0].fg, DEFAULT_BG);
    assert_eq!(rows[0][0].bg, Some(DEFAULT_FG));
}

#[test]
fn styled_rows_resolve_theme_colors_without_changing_true_color() {
    let mut palette = DEFAULT_PALETTE;
    palette[1] = 0x123456;
    palette[16] = 0x202020;
    palette[17] = 0xffffff;
    let rows = styled_rows_with_palette(
        &snapshot("a\x1b[31mb\x1b[38;2;255;0;0mc\x1b[0;7md"),
        &palette,
    );
    let row = &rows[0];
    assert_eq!(row[0].fg, 0x202020);
    assert_eq!(row[1].fg, 0x123456);
    assert_eq!(row[2].fg, 0xff0000);
    assert_eq!((row[3].fg, row[3].bg), (0xffffff, Some(0x202020)));
}

#[test]
fn selection_trims_padding_and_skips_spacers() {
    let snap = snapshot("hello  \r\nw世d  ");
    let sel = Selection {
        anchor: CellPos { row: 0, col: 2 },
        head: CellPos { row: 1, col: 9 },
    };
    assert_eq!(sel.text(&snap), "llo\nw世d");
    let reversed = Selection {
        anchor: sel.head,
        head: sel.anchor,
    };
    assert_eq!(reversed.text(&snap), "llo\nw世d");
    let partial = Selection {
        anchor: CellPos { row: 1, col: 0 },
        head: CellPos { row: 1, col: 2 },
    };
    assert_eq!(
        partial.text(&snap),
        "w世",
        "head on a spacer keeps the glyph"
    );
    assert!(sel.contains(CellPos { row: 0, col: 5 }));
    assert!(!sel.contains(CellPos { row: 0, col: 1 }));
}
