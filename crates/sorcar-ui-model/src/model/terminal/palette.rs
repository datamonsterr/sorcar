//! Terminal colour resolution to 24-bit RGB (no gpui).

use sorcar_terminal::emulator::{Color, NamedColor};

/// Default foreground used when a cell has no explicit colour.
pub const DEFAULT_FG: u32 = 0x00d4_d4d4;
/// Default background used when inverse video needs a concrete colour.
pub const DEFAULT_BG: u32 = 0x0011_1111;

pub(super) const DEFAULT_PALETTE: [u32; 18] = [
    0x0000_0000,
    0x00cd_3131,
    0x000d_bc79,
    0x00e5_e510,
    0x0024_72c8,
    0x00bc_3fbc,
    0x0011_a8cd,
    0x00e5_e5e5,
    0x0066_6666,
    0x00f1_4c4c,
    0x0023_d18b,
    0x00f5_f543,
    0x003b_8eea,
    0x00d6_70d6,
    0x0029_b8db,
    0x00ff_ffff,
    DEFAULT_FG,
    DEFAULT_BG,
];

fn dim(rgb: u32) -> u32 {
    let channel = |shift: u32| ((rgb >> shift) & 0xff) * 2 / 3;
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

/// Resolves a terminal colour; `None` means the default foreground/background.
pub(super) fn resolve(color: Color, palette: &[u32; 18]) -> Option<u32> {
    match color {
        Color::Rgb { r, g, b } => Some((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)),
        Color::Indexed(index) => Some(indexed(index, palette)),
        Color::Named(named) => named_rgb(named, palette),
    }
}

fn indexed(index: u8, palette: &[u32; 18]) -> u32 {
    match index {
        0..=15 => palette[usize::from(index)],
        16..=231 => {
            let value = u32::from(index) - 16;
            let level = |n: u32| if n == 0 { 0 } else { 55 + n * 40 };
            (level(value / 36) << 16) | (level(value / 6 % 6) << 8) | level(value % 6)
        }
        _ => {
            let gray = 8 + (u32::from(index) - 232) * 10;
            (gray << 16) | (gray << 8) | gray
        }
    }
}

fn named_rgb(named: NamedColor, palette: &[u32; 18]) -> Option<u32> {
    use NamedColor::*;
    let ansi = |i: usize| Some(palette[i]);
    let dimmed = |i: usize| Some(dim(palette[i]));
    match named {
        Black => ansi(0),
        Red => ansi(1),
        Green => ansi(2),
        Yellow => ansi(3),
        Blue => ansi(4),
        Magenta => ansi(5),
        Cyan => ansi(6),
        White => ansi(7),
        BrightBlack => ansi(8),
        BrightRed => ansi(9),
        BrightGreen => ansi(10),
        BrightYellow => ansi(11),
        BrightBlue => ansi(12),
        BrightMagenta => ansi(13),
        BrightCyan => ansi(14),
        BrightWhite => ansi(15),
        DimBlack => dimmed(0),
        DimRed => dimmed(1),
        DimGreen => dimmed(2),
        DimYellow => dimmed(3),
        DimBlue => dimmed(4),
        DimMagenta => dimmed(5),
        DimCyan => dimmed(6),
        DimWhite => dimmed(7),
        BrightForeground => Some(0x00ff_ffff),
        DimForeground => Some(dim(palette[16])),
        Foreground | Background | Cursor => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_named_indexed_and_rgb() {
        assert_eq!(
            resolve(Color::Named(NamedColor::Red), &DEFAULT_PALETTE),
            Some(0xcd3131)
        );
        assert_eq!(
            resolve(Color::Named(NamedColor::Foreground), &DEFAULT_PALETTE),
            None
        );
        assert_eq!(
            resolve(Color::Indexed(196), &DEFAULT_PALETTE),
            Some(0xff0000)
        );
        assert_eq!(
            resolve(Color::Indexed(232), &DEFAULT_PALETTE),
            Some(0x080808)
        );
        assert_eq!(
            resolve(Color::Rgb { r: 1, g: 2, b: 3 }, &DEFAULT_PALETTE),
            Some(0x010203)
        );
    }
}
