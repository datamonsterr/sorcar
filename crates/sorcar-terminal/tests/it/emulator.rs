//! Acceptance tests for the headless terminal.

use sorcar_terminal::emulator::{Cursor, Emulator, GridSnapshot, Match, SearchCursor};

const VT_FIXTURE: &str = concat!(
    "abcdefghij\x1b[1;7H\x1b[K",
    "\x1b[2;1H0123456789\x1b[2;5H\x1b[1K",
    "\x1b[3;1HAXXXX\x1b[4;1Hjunk\x1b[3;2H\x1b[J",
    "\x1b[2;2H\x1b[1;3;4;7;38;5;196;48;2;10;20;30mZ\x1b[0m",
    "\x1b[1B\x1b[2C界🙂",
    "\x1b[?1049h\x1b[1;1Halt",
    "\x1b[2;5H\x1b[31;48;5;17m!\x1b[0m\x1b[1A\x1b[2D",
);

#[test]
fn term_022_vt_fixture() -> Result<(), serde_json::Error> {
    let alt: GridSnapshot =
        serde_json::from_str(include_str!("../fixtures/emulator/vt-alt.expected.json"))?;
    let primary: GridSnapshot = serde_json::from_str(include_str!(
        "../fixtures/emulator/vt-primary.expected.json"
    ))?;
    let mut terminal = Emulator::new(10, 4, 10);
    terminal.feed(VT_FIXTURE.as_bytes());
    assert_eq!(terminal.snapshot(), alt);

    terminal.feed(b"\x1b[?1049l");
    assert_eq!(terminal.snapshot(), primary);
    assert_eq!(
        terminal.visible_text(),
        ["abcdef", " Z   56789", "A   界🙂", ""]
    );
    Ok(())
}

#[test]
fn term_022_queries_and_metadata_stay_out_of_the_grid() {
    let mut terminal = Emulator::new(10, 3, 10);
    let text = "hi🙂".as_bytes();
    terminal.feed(&text[..4]);
    terminal.feed(&text[4..]);
    assert_eq!(terminal.visible_text(), ["hi🙂", "", ""]);

    let before_queries = terminal.snapshot();
    terminal.feed(b"\x1b[5n\x1b[6n\x1b[c\x1b]4;196;?\x07");
    terminal.feed(b"\x1b]10;#123456\x1b\\\x1b]10;?\x1b\\\x1b]10;#abcdef\x07");
    terminal.feed(b"\x1b[?2026h\x1b]4;16;?;16;#405060;16;?\x07\x1b[?2026l");
    terminal.feed(b"\x1b]0;first title\x07\x1b]7;file://host/work");
    terminal.feed(b"space/a%20b\x1b");
    terminal.feed(b"\\\x1b]2;latest; title\x07");
    assert_eq!(terminal.title(), Some("latest; title"));
    assert_eq!(terminal.cwd(), Some("/workspace/a b"));
    assert_eq!(
        terminal.take_replies(),
        [
            b"\x1b[0n".to_vec(),
            b"\x1b[1;5R".to_vec(),
            b"\x1b[?6c".to_vec(),
            b"\x1b]4;196;rgb:ffff/0000/0000\x07".to_vec(),
            b"\x1b]10;rgb:1212/3434/5656\x1b\\".to_vec(),
            b"\x1b]4;16;rgb:0000/0000/0000\x07".to_vec(),
            b"\x1b]4;16;rgb:4040/5050/6060\x07".to_vec(),
        ]
    );
    assert!(terminal.take_replies().is_empty());
    assert_eq!(terminal.snapshot(), before_queries);
}

#[test]
fn term_022_resize_reflows_primary_screen() {
    let mut terminal = Emulator::new(4, 2, 10);
    terminal.feed(b"abcdef");
    assert_eq!(terminal.visible_text(), ["abcd", "ef"]);
    terminal.resize(8, 2);
    let snapshot = terminal.snapshot();
    assert_eq!((snapshot.cols, snapshot.rows), (8, 2));
    assert_eq!(terminal.visible_text(), ["abcdef", ""]);
}

#[test]
fn term_021_search_positions_and_cycle() {
    let mut terminal = Emulator::new(20, 2, 10);
    terminal.feed(b"first error\r\nsecond error\r\nclean\r\nerror");
    let matches = terminal.search("error");
    let first = Match {
        line: -2,
        col_start: 6,
        col_end: 11,
    };
    let second = Match {
        line: -1,
        col_start: 7,
        col_end: 12,
    };
    let third = Match {
        line: 1,
        col_start: 0,
        col_end: 5,
    };
    assert_eq!(matches, [first, second, third]);
    assert_eq!(terminal.scrollback_text(), ["first error", "second error"]);
    assert!(terminal.search("").is_empty());

    let mut cursor = SearchCursor::new(matches);
    assert_eq!(cursor.prev(), Some(third));
    assert_eq!(cursor.next(), Some(first));
    assert_eq!(cursor.next(), Some(second));
    assert_eq!(cursor.next(), Some(third));
    assert_eq!(cursor.next(), Some(first));
    assert_eq!(cursor.prev(), Some(third));
    assert_eq!(cursor.prev(), Some(second));

    let mut empty = SearchCursor::new(terminal.search("missing"));
    assert_eq!(empty.next(), None);
    assert_eq!(empty.prev(), None);
}

#[test]
fn term_021_search_uses_cell_columns_and_literal_text() {
    let mut terminal = Emulator::new(12, 3, 10);
    terminal.feed("界error.e\u{301}🙂\r\nabc.defghijkL".as_bytes());
    assert_eq!(
        terminal.search("error."),
        [Match {
            line: 0,
            col_start: 2,
            col_end: 8
        }]
    );
    assert_eq!(
        terminal.search("e\u{301}🙂"),
        [Match {
            line: 0,
            col_start: 8,
            col_end: 11
        }]
    );
    assert_eq!(
        terminal.search("🙂"),
        [Match {
            line: 0,
            col_start: 9,
            col_end: 11
        }]
    );
    assert_eq!(
        terminal.search("."),
        [
            Match {
                line: 0,
                col_start: 7,
                col_end: 8
            },
            Match {
                line: 1,
                col_start: 3,
                col_end: 4
            },
        ]
    );
    assert_eq!(
        terminal.search("ijk"),
        [Match {
            line: 1,
            col_start: 9,
            col_end: 12
        }]
    );
    assert!(terminal.search("kL").is_empty());
    assert!(terminal.search("ERROR").is_empty());
}

#[test]
fn term_010_snapshot_roundtrip() -> Result<(), serde_json::Error> {
    let mut terminal = Emulator::new(16, 7, 10);
    terminal.feed(
        concat!(
            "\x1b[?1049h\x1b[38;5;120;48;2;22;44;66;1;3;4;7m界🙂e\u{301} \x1b[0m",
            "\x1b[2;16H界\x1b[4;1H\x1b[92mgreen\x1b[0m\x1b[6;13H",
        )
        .as_bytes(),
    );
    let snapshot = terminal.snapshot();
    assert!(snapshot.alt_screen);
    assert_eq!(snapshot.cursor, Cursor { col: 12, row: 5 });
    let persisted: GridSnapshot = serde_json::from_slice(&serde_json::to_vec(&snapshot)?)?;
    assert_eq!(Emulator::restore(&persisted).snapshot(), snapshot);
    Ok(())
}

#[test]
fn term_010_primary_scrollback_roundtrip() {
    let mut terminal = Emulator::new(8, 2, 5);
    terminal.feed("界🙂e\u{301}\r\n\r\n123456界\r\nvisible\r\nlast".as_bytes());
    let snapshot = terminal.snapshot();
    assert_eq!(snapshot.scrollback, ["界🙂e\u{301}", "", "123456界"]);
    assert_eq!(Emulator::restore(&snapshot).snapshot(), snapshot);
}
