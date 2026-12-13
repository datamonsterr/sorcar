//! App and terminal color palettes and theme metrics.

use gpui::{BoxShadow, Hsla, px, rgb};

pub use crate::metrics::{ComponentSize, Density, Radii, Spacing, ThemeMetrics, TypeScale};

use crate::assets::UI_FONT_FAMILY;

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
    /// Sidebar and card background.
    pub panel: u32,
    /// Lifted surface background.
    pub elevated: u32,
    /// Menu and floating surface background.
    pub popover: u32,
    /// Text field background.
    pub input_bg: u32,
    /// Recessed background surrounding the chat pane.
    pub chat_canvas: u32,
    /// Chat pane background.
    pub chat_pane: u32,
    /// User message background.
    pub chat_user_surface: u32,
    /// Subtle divider and outline colour.
    pub border: u32,
    /// Emphasized divider and outline colour.
    pub border_strong: u32,
    /// Focus indicator colour.
    pub border_focus: u32,
    /// Floating surface outline colour.
    pub border_floating: u32,
    /// Primary text colour.
    pub text: u32,
    /// Secondary text colour.
    pub secondary_text: u32,
    /// Deemphasized text colour.
    pub muted_text: u32,
    /// Primary action background.
    pub primary: u32,
    /// Hovered primary action background.
    pub primary_hover: u32,
    /// Text and icons on primary action backgrounds.
    pub on_primary: u32,
    /// Interactive accent colour.
    pub accent: u32,
    /// Hovered accent action background.
    pub accent_hover: u32,
    /// Hovered neutral item background.
    pub hover: u32,
    /// Pressed neutral item background.
    pub active: u32,
    /// Selected item background.
    pub selection: u32,
    /// Destructive action fill and danger indicator.
    pub destructive: u32,
    /// Text and icons on the destructive fill.
    pub on_destructive: u32,
    /// Subtle danger background.
    pub destructive_surface: u32,
    /// Danger outline colour.
    pub destructive_border: u32,
    /// Success fill and indicator.
    pub success: u32,
    /// Text and icons on the success fill.
    pub on_success: u32,
    /// Subtle success background.
    pub success_surface: u32,
    /// Success outline colour.
    pub success_border: u32,
    /// Warning fill and indicator.
    pub warning: u32,
    /// Text and icons on the warning fill.
    pub on_warning: u32,
    /// Subtle warning background.
    pub warning_surface: u32,
    /// Warning outline colour.
    pub warning_border: u32,
    /// Informational indicator.
    pub info: u32,
    /// Subtle information background.
    pub info_surface: u32,
    /// Information outline colour.
    pub info_border: u32,
    /// Inverted tooltip background.
    pub tooltip_bg: u32,
    /// Primary text on tooltips.
    pub tooltip_fg: u32,
    /// Deemphasized text on tooltips.
    pub tooltip_muted: u32,
    /// Added content colour.
    pub added: u32,
    /// Removed content colour.
    pub removed: u32,
    /// Modified content colour.
    pub modified: u32,
    /// ANSI 0..15, terminal foreground, and terminal background RGB values.
    pub terminal: [u32; 18],
}
/// Resolves mode to its effective appearance.
pub fn resolve(mode: ThemeMode, os: Appearance) -> Palette {
    match (mode, os) {
        (ThemeMode::Dark, _) | (ThemeMode::System, Appearance::Dark) => dark(),
        (ThemeMode::Light, _) | (ThemeMode::System, Appearance::Light) => light(),
    }
}
fn light() -> Palette {
    Palette {
        bg: 0xffffff,
        panel: 0xf5f5f5,
        elevated: 0xfafafa,
        popover: 0xffffff,
        input_bg: 0xffffff,
        chat_canvas: 0xfafafa,
        chat_pane: 0xffffff,
        chat_user_surface: 0xf3f3f5,
        border: 0xe5e5e5,
        border_strong: 0xd4d4d8,
        border_focus: 0x0969da,
        border_floating: 0xd4d4d8,
        text: 0x0a0a0a,
        secondary_text: 0x3f3f46,
        muted_text: 0x696969,
        primary: 0x171717,
        primary_hover: 0x2e2e2e,
        on_primary: 0xfafafa,
        accent: 0x0969da,
        accent_hover: 0x0758ba,
        hover: 0xededf0,
        active: 0xe4e4e7,
        selection: 0xdbeafe,
        destructive: 0xe40014,
        on_destructive: 0xffffff,
        destructive_surface: 0xfce6e8,
        destructive_border: 0xf8bfc4,
        success: 0x147638,
        on_success: 0xffffff,
        success_surface: 0xe8f1eb,
        success_border: 0xc4ddcd,
        warning: 0xca8a04,
        on_warning: 0x1c1403,
        warning_surface: 0xfaf3e6,
        warning_border: 0xf2e2c0,
        info: 0x0969da,
        info_surface: 0xe6f0fb,
        info_border: 0xc2daf6,
        tooltip_bg: 0x0a0a0a,
        tooltip_fg: 0xfafafa,
        tooltip_muted: 0xa1a1aa,
        added: 0x587c0c,
        removed: 0xad0707,
        modified: 0x895503,
        terminal: [
            0x000000, 0xcd0000, 0x00cd00, 0xcdcd00, 0x0000ee, 0xcd00cd, 0x00cdcd, 0xe5e5e5,
            0x7f7f7f, 0xff0000, 0x00ff00, 0xffff00, 0x5c5cff, 0xff00ff, 0x00ffff, 0xffffff,
            0x202020, 0xffffff,
        ],
    }
}
fn dark() -> Palette {
    Palette {
        bg: 0x0a0a0a,
        panel: 0x171717,
        elevated: 0x222226,
        popover: 0x1b1b1f,
        input_bg: 0x141416,
        chat_canvas: 0x101012,
        chat_pane: 0x141416,
        chat_user_surface: 0x1d1d22,
        border: 0x26262a,
        border_strong: 0x3a3a42,
        border_focus: 0x4493f8,
        border_floating: 0x36363d,
        text: 0xf0f0f0,
        secondary_text: 0xc8c8d0,
        muted_text: 0x9a9aa4,
        primary: 0xe5e5e5,
        primary_hover: 0xd4d4d4,
        on_primary: 0x171717,
        accent: 0x4493f8,
        accent_hover: 0x5ea3fa,
        hover: 0x26262b,
        active: 0x32323a,
        selection: 0x1f3654,
        destructive: 0xff6568,
        on_destructive: 0x450a0a,
        destructive_surface: 0x231313,
        destructive_border: 0x482122,
        success: 0x86efac,
        on_success: 0x052e16,
        success_surface: 0x16211a,
        success_border: 0x294332,
        warning: 0xeab308,
        on_warning: 0x211800,
        warning_surface: 0x201b0a,
        warning_border: 0x423409,
        info: 0x4493f8,
        info_surface: 0x101822,
        info_border: 0x192c46,
        tooltip_bg: 0xf0f0f0,
        tooltip_fg: 0x0a0a0a,
        tooltip_muted: 0x52525b,
        added: 0x81b88b,
        removed: 0xc74e39,
        modified: 0xe2c08d,
        terminal: [
            0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5,
            0x666666, 0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xffffff,
            0xd4d4d4, 0x1e1e1e,
        ],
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

    /// Whether the palette has a light canvas.
    pub fn is_light(&self) -> bool {
        Hsla::from(rgb(self.bg)).l >= 0.5
    }

    /// Colour of the keyboard focus indicator.
    pub fn focus_ring(&self) -> Hsla {
        rgb(self.border_focus).into()
    }

    pub(crate) fn focus_outline(&self) -> Vec<BoxShadow> {
        vec![BoxShadow::new(px(0.), px(0.), self.focus_ring().opacity(0.45)).spread_radius(px(1.))]
    }

    /// Translucent overlay behind modal surfaces.
    pub fn scrim(&self) -> Hsla {
        Hsla::black().opacity(self.when_light(0.28, 0.60))
    }

    /// Close shadow for slightly raised surfaces.
    pub fn shadow_sm(&self) -> Vec<BoxShadow> {
        vec![Self::shadow(1., 3., self.when_light(0.10, 0.34))]
    }

    /// Shadow for menus and other floating surfaces.
    pub fn shadow_floating(&self) -> Vec<BoxShadow> {
        vec![Self::shadow(10., 24., self.when_light(0.18, 0.55))]
    }

    /// Layered shadow for dialogs.
    pub fn shadow_dialog(&self) -> Vec<BoxShadow> {
        vec![
            Self::shadow(4., 12., self.when_light(0.10, 0.30)),
            Self::shadow(24., 64., self.when_light(0.24, 0.65)),
        ]
    }

    /// Bundled font family for UI text.
    pub fn font_ui(&self) -> &'static str {
        UI_FONT_FAMILY
    }

    /// Platform monospace font family for fixed-width text.
    pub fn font_mono(&self) -> &'static str {
        "monospace"
    }

    /// Background for secondary actions.
    pub fn control(&self) -> u32 {
        self.when_light(0xe8e8e8, 0x333333)
    }

    /// Text on an accent-colored background.
    pub fn on_accent(&self) -> u32 {
        self.when_light(0xfafafa, 0x171717)
    }

    /// Warning text with sufficient contrast on the warning surface.
    pub fn warning_text(&self) -> u32 {
        self.when_light(0x815200, self.warning)
    }

    /// Indicator for work in progress.
    pub fn working(&self) -> u32 {
        self.when_light(0x7443c7, 0xb49af8)
    }

    pub(crate) fn destructive_hover(&self) -> Hsla {
        rgb(self.when_light(0xcd0013, 0xff797c)).into()
    }

    pub(crate) fn pressed(&self, fill: u32) -> Hsla {
        let mut color = Hsla::from(rgb(fill));
        color.l *= 0.9;
        color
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

    fn when_light<T>(&self, light: T, dark: T) -> T {
        if self.is_light() { light } else { dark }
    }

    fn shadow(offset_y: f32, blur: f32, opacity: f32) -> BoxShadow {
        BoxShadow::new(px(0.), px(offset_y), Hsla::black().opacity(opacity)).blur_radius(px(blur))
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
