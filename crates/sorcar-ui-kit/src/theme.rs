//! App and terminal color palettes.
/// Requested theme mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    /// Always use light colours.
    Light,
    /// Always use dark colours.
    Dark,
    /// Follow operating system appearance.
    System,
}
/// Operating system appearance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    /// Light system appearance.
    Light,
    /// Dark system appearance.
    Dark,
}
/// Complete app and terminal colors as RGB values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    /// Main application background.
    pub bg: u32,
    /// Secondary panel background.
    pub panel: u32,
    /// Divider and outline colour.
    pub border: u32,
    /// Primary text colour.
    pub text: u32,
    /// Deemphasized text colour.
    pub muted_text: u32,
    /// Interactive accent colour.
    pub accent: u32,
    /// Added content colour.
    pub added: u32,
    /// Removed content colour.
    pub removed: u32,
    /// Modified content colour.
    pub modified: u32,
    /// Selected item background.
    pub selection: u32,
    /// ANSI 0..15, terminal foreground, and terminal background RGB values.
    pub terminal: [u32; 18],
}
/// Resolves mode to its effective appearance.
pub fn resolve(mode: ThemeMode, os: Appearance) -> Palette {
    match if mode == ThemeMode::System {
        os
    } else if mode == ThemeMode::Dark {
        Appearance::Dark
    } else {
        Appearance::Light
    } {
        Appearance::Dark => dark(),
        Appearance::Light => light(),
    }
}
fn light() -> Palette {
    Palette {
        bg: 0xffffff,
        panel: 0xf6f6f6,
        border: 0xd4d4d4,
        text: 0x202020,
        muted_text: 0x666666,
        accent: 0x2864c5,
        added: 0x2e8b57,
        removed: 0xc43b3b,
        modified: 0xb07800,
        selection: 0xcfe2ff,
        terminal: [
            0x000000, 0xcd0000, 0x00cd00, 0xcdcd00, 0x0000ee, 0xcd00cd, 0x00cdcd, 0xe5e5e5,
            0x7f7f7f, 0xff0000, 0x00ff00, 0xffff00, 0x5c5cff, 0xff00ff, 0x00ffff, 0xffffff,
            0x202020, 0xffffff,
        ],
    }
}
fn dark() -> Palette {
    Palette {
        bg: 0x1e1e1e,
        panel: 0x252526,
        border: 0x3c3c3c,
        text: 0xd4d4d4,
        muted_text: 0x9d9d9d,
        accent: 0x4daafc,
        added: 0x4ec9b0,
        removed: 0xf14c4c,
        modified: 0xd7ba7d,
        selection: 0x264f78,
        terminal: [
            0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5,
            0x666666, 0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xffffff,
            0xd4d4d4, 0x1e1e1e,
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_014_system_dark_resolves_dark_palettes() {
        let p = resolve(ThemeMode::System, Appearance::Dark);
        let d = resolve(ThemeMode::Dark, Appearance::Dark);
        assert_eq!(p, d);
        assert_eq!(p.terminal, d.terminal);
    }
}

impl gpui::Global for ThemeMode {}

impl Palette {
    /// Resolves the app's theme setting for the current window.
    ///
    /// Apps may set a GPUI global [`ThemeMode`]. The desktop defaults to dark
    /// until another mode is selected.
    pub fn current(window: &gpui::Window, cx: &gpui::App) -> Self {
        let mode = cx
            .try_global::<ThemeMode>()
            .copied()
            .unwrap_or(ThemeMode::Dark);
        let appearance = match window.appearance() {
            gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight => {
                Appearance::Light
            }
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark => Appearance::Dark,
        };
        resolve(mode, appearance)
    }

    /// Background for secondary actions.
    pub fn control(&self) -> u32 {
        self.when_light(0xe8e8e8, 0x333333)
    }

    /// Text on an accent-colored background.
    pub fn on_accent(&self) -> u32 {
        self.when_light(0xffffff, 0x1e1e1e)
    }

    /// Background for the status bar.
    pub fn status_background(&self) -> u32 {
        self.when_light(self.panel, 0x007acc)
    }

    /// Text on the status bar.
    pub fn status_text(&self) -> u32 {
        self.when_light(self.text, 0xffffff)
    }

    /// Subtle fill for an added diff line.
    pub fn added_background(&self) -> u32 {
        self.when_light(0xe2f5e9, 0x24402f)
    }

    /// Subtle fill for a removed diff line.
    pub fn removed_background(&self) -> u32 {
        self.when_light(0xfbe7e7, 0x4b2727)
    }

    /// Terminal fallback surface outside the live emulator.
    pub fn terminal_background(&self) -> u32 {
        self.when_light(self.bg, 0x111111)
    }

    /// Returns the color for a syntax token.
    pub fn syntax(&self, color: SyntaxColor) -> u32 {
        let (light, dark) = match color {
            SyntaxColor::Keyword => (0x7a2582, 0xc586c0),
            SyntaxColor::String => (0x9b3420, 0xce9178),
            SyntaxColor::Number => (0x14643a, 0xb5cea8),
            SyntaxColor::Comment => (0x42743a, 0x6a9955),
            SyntaxColor::Type => (0x146e66, 0x4ec9b0),
            SyntaxColor::Heading => (0x265ca3, 0x569cd6),
        };
        self.when_light(light, dark)
    }

    fn when_light(&self, light: u32, dark: u32) -> u32 {
        if gpui::Hsla::from(gpui::rgb(self.bg)).l >= 0.5 {
            light
        } else {
            dark
        }
    }
}

/// Semantic colors for syntax highlighting.
#[derive(Clone, Copy)]
pub enum SyntaxColor {
    /// Language keyword.
    Keyword,
    /// String literal.
    String,
    /// Numeric literal.
    Number,
    /// Comment.
    Comment,
    /// Type name.
    Type,
    /// Document heading.
    Heading,
}
