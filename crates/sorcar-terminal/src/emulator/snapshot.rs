use alacritty_terminal::term::cell::{Cell as TermCell, Flags};
use alacritty_terminal::vte::ansi::{Color as TermColor, NamedColor as TermNamedColor, Rgb};
use serde::{Deserialize, Serialize};

/// The active screen and its scrollback at a point in time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridSnapshot {
    /// Number of screen columns.
    pub cols: usize,
    /// Number of visible rows.
    pub rows: usize,
    /// Cursor position within the visible screen.
    pub cursor: Cursor,
    /// Whether the alternate screen is active.
    pub alt_screen: bool,
    /// Visible rows, each with one cell per terminal column, including spacers.
    pub cells: Vec<Vec<Cell>>,
    /// Plain scrollback rows in oldest-to-newest order.
    pub scrollback: Vec<String>,
}

/// Zero-based position in the visible screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    /// Column measured from the left.
    pub col: usize,
    /// Row measured from the top.
    pub row: usize,
}

/// Content and style of one terminal column.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cell {
    /// Base character, or a space for a blank cell or wide-character spacer.
    #[serde(rename = "char")]
    pub character: char,
    /// Combining characters and variation selectors attached to the base character.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub combining: Vec<char>,
    /// Foreground before applying inverse video.
    pub fg: Color,
    /// Background before applying inverse video.
    pub bg: Color,
    /// Text attributes and information about wide characters and wrapping.
    #[serde(default, skip_serializing_if = "CellFlags::is_empty")]
    pub flags: CellFlags,
}

/// Display attributes and layout flags for a cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CellFlags {
    /// Bold text.
    #[serde(skip_serializing_if = "is_false")]
    pub bold: bool,
    /// Italic text.
    #[serde(skip_serializing_if = "is_false")]
    pub italic: bool,
    /// Underlined text.
    #[serde(skip_serializing_if = "is_false")]
    pub underline: bool,
    /// Swapped foreground and background.
    #[serde(skip_serializing_if = "is_false")]
    pub inverse: bool,
    /// The first cell of a double-width character.
    #[serde(skip_serializing_if = "is_false")]
    pub wide: bool,
    /// The second cell of a double-width character.
    #[serde(skip_serializing_if = "is_false")]
    pub wide_spacer: bool,
    /// Padding before a double-width character that wrapped onto the next row.
    #[serde(skip_serializing_if = "is_false")]
    pub leading_wide_spacer: bool,
    /// The next row continues this row after an automatic wrap.
    #[serde(skip_serializing_if = "is_false")]
    pub wrapped: bool,
}

impl CellFlags {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

fn is_false(value: &bool) -> bool {
    !value
}

impl Cell {
    pub(super) fn from_term(cell: &TermCell) -> Self {
        let flags = cell.flags;
        Self {
            character: cell.c,
            combining: cell.zerowidth().unwrap_or_default().to_vec(),
            fg: from_term_color(cell.fg),
            bg: from_term_color(cell.bg),
            flags: CellFlags {
                bold: flags.contains(Flags::BOLD),
                italic: flags.contains(Flags::ITALIC),
                underline: flags.intersects(Flags::ALL_UNDERLINES),
                inverse: flags.contains(Flags::INVERSE),
                wide: flags.contains(Flags::WIDE_CHAR),
                wide_spacer: flags.contains(Flags::WIDE_CHAR_SPACER),
                leading_wide_spacer: flags.contains(Flags::LEADING_WIDE_CHAR_SPACER),
                wrapped: flags.contains(Flags::WRAPLINE),
            },
        }
    }
    pub(super) fn to_term(&self) -> TermCell {
        let style = self.flags;
        let mut flags = Flags::empty();
        flags.set(Flags::BOLD, style.bold);
        flags.set(Flags::ITALIC, style.italic);
        flags.set(Flags::UNDERLINE, style.underline);
        flags.set(Flags::INVERSE, style.inverse);
        flags.set(Flags::WIDE_CHAR, style.wide);
        flags.set(Flags::WIDE_CHAR_SPACER, style.wide_spacer);
        flags.set(Flags::LEADING_WIDE_CHAR_SPACER, style.leading_wide_spacer);
        flags.set(Flags::WRAPLINE, style.wrapped);

        let mut term_cell = TermCell {
            c: self.character,
            fg: to_term_color(self.fg),
            bg: to_term_color(self.bg),
            flags,
            extra: None,
        };
        for &c in &self.combining {
            term_cell.push_zerowidth(c);
        }
        term_cell
    }
}

/// A terminal colour as specified by the text's attributes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Color {
    /// A named ANSI or special terminal colour.
    Named(NamedColor),
    /// A colour from the 256-entry palette.
    Indexed(u8),
    /// A direct, 24-bit colour.
    Rgb {
        /// Red channel.
        r: u8,
        /// Green channel.
        g: u8,
        /// Blue channel.
        b: u8,
    },
}

fn from_term_color(color: TermColor) -> Color {
    match color {
        TermColor::Named(color) => Color::Named(named_from_term(color)),
        TermColor::Indexed(index) => Color::Indexed(index),
        TermColor::Spec(Rgb { r, g, b }) => Color::Rgb { r, g, b },
    }
}

fn to_term_color(color: Color) -> TermColor {
    match color {
        Color::Named(color) => TermColor::Named(named_to_term(color)),
        Color::Indexed(index) => TermColor::Indexed(index),
        Color::Rgb { r, g, b } => TermColor::Spec(Rgb { r, g, b }),
    }
}

macro_rules! named_colors {
    ($($(#[$doc:meta])* $color:ident),+ $(,)?) => {
        /// Named ANSI colours and the terminal's special default colours.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        pub enum NamedColor {
            $($(#[$doc])* $color),+
        }

        fn named_from_term(color: TermNamedColor) -> NamedColor {
            match color {
                $(TermNamedColor::$color => NamedColor::$color),+
            }
        }

        fn named_to_term(color: NamedColor) -> TermNamedColor {
            match color {
                $(NamedColor::$color => TermNamedColor::$color),+
            }
        }
    }
}

named_colors! {
    /// ANSI black.
    Black,
    /// ANSI red.
    Red,
    /// ANSI green.
    Green,
    /// ANSI yellow.
    Yellow,
    /// ANSI blue.
    Blue,
    /// ANSI magenta.
    Magenta,
    /// ANSI cyan.
    Cyan,
    /// ANSI white.
    White,
    /// Bright ANSI black.
    BrightBlack,
    /// Bright ANSI red.
    BrightRed,
    /// Bright ANSI green.
    BrightGreen,
    /// Bright ANSI yellow.
    BrightYellow,
    /// Bright ANSI blue.
    BrightBlue,
    /// Bright ANSI magenta.
    BrightMagenta,
    /// Bright ANSI cyan.
    BrightCyan,
    /// Bright ANSI white.
    BrightWhite,
    /// Default foreground.
    Foreground,
    /// Default background.
    Background,
    /// Default cursor colour.
    Cursor,
    /// Dim ANSI black.
    DimBlack,
    /// Dim ANSI red.
    DimRed,
    /// Dim ANSI green.
    DimGreen,
    /// Dim ANSI yellow.
    DimYellow,
    /// Dim ANSI blue.
    DimBlue,
    /// Dim ANSI magenta.
    DimMagenta,
    /// Dim ANSI cyan.
    DimCyan,
    /// Dim ANSI white.
    DimWhite,
    /// Bright default foreground.
    BrightForeground,
    /// Dim default foreground.
    DimForeground,
}

pub(super) fn append_cell_text(text: &mut String, cell: &TermCell) {
    if !cell
        .flags
        .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
    {
        // A tab occupies its original columns in the grid, even if tab stops have changed.
        text.push(if cell.c == '\t' { ' ' } else { cell.c });
        text.extend(cell.zerowidth().unwrap_or_default());
    }
}

pub(super) fn plain_line(row: &[TermCell]) -> String {
    let mut text = String::new();
    for cell in row {
        append_cell_text(&mut text, cell);
    }
    text.truncate(text.trim_end_matches(' ').len());
    text
}
