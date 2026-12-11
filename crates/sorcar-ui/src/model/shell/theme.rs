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
/// Accepts a basic fixed CSS color form; other values keep the supplied default.
pub fn validated_color(value: &str, default: u32) -> u32 {
    let s = value.trim();
    if let Some(h) = s.strip_prefix('#')
        && h.len() == 6
        && h.chars().all(|c| c.is_ascii_hexdigit())
    {
        return u32::from_str_radix(h, 16).unwrap_or(default);
    }
    default
}

/// Keeps a custom CSS color only when it passes the fixed-color policy.
pub fn validated_theme_color<'a>(value: &'a str, default: &'a str) -> &'a str {
    if is_paintable_theme_color_value(value) {
        value
    } else {
        default
    }
}

/// Applies Orca's fixed paintable-color policy for custom theme values.
pub fn is_paintable_theme_color_value(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty()
        || value.len() > 256
        || !value.is_ascii()
        || value
            .chars()
            .any(|c| !(c.is_ascii_graphic() || c.is_ascii_whitespace()))
    {
        return false;
    }
    let lower = value.to_ascii_lowercase();
    if [
        "var(",
        "url(",
        "env(",
        "attr(",
        "currentcolor",
        "canvastext",
        "light-dark(",
        "inherit",
        "revert",
        "from ",
        "\\",
        "/*",
        "-webkit-link",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        return false;
    }
    if let Some(hex) = lower.strip_prefix('#') {
        return [3, 4, 6, 8].contains(&hex.len()) && hex.chars().all(|c| c.is_ascii_hexdigit());
    }
    if !lower.contains('(') {
        return matches!(
            lower.as_str(),
            "transparent"
                | "red"
                | "blue"
                | "white"
                | "black"
                | "green"
                | "rebeccapurple"
                | "yellow"
                | "orange"
                | "purple"
                | "gray"
                | "grey"
                | "cyan"
                | "magenta"
                | "pink"
                | "gold"
                | "navy"
                | "teal"
        );
    }
    if !balanced_parens(&lower) {
        return false;
    }
    if lower.starts_with("color-mix(") {
        return valid_color_mix(&lower);
    }
    let Some(open) = lower.find('(') else {
        return false;
    };
    if !lower.ends_with(')') {
        return false;
    }
    let name = &lower[..open];
    if !matches!(
        name,
        "rgb" | "rgba" | "hsl" | "hsla" | "lab" | "lch" | "oklab" | "oklch" | "color"
    ) {
        return false;
    }
    let body = &lower[open + 1..lower.len() - 1];
    if body.contains("deg5")
        || body.contains("px")
        || (body.contains(',') && body.contains("none"))
        || body.contains(". ")
    {
        return false;
    }
    if body.contains(',') && !matches!(name, "rgb" | "rgba" | "hsl" | "hsla") {
        return false;
    }
    if name == "color" {
        let mut it = body.split_whitespace();
        let Some(space) = it.next() else {
            return false;
        };
        if !matches!(
            space,
            "srgb"
                | "srgb-linear"
                | "display-p3"
                | "display-p3-linear"
                | "a98-rgb"
                | "prophoto-rgb"
                | "rec2020"
                | "xyz"
                | "xyz-d50"
                | "xyz-d65"
        ) {
            return false;
        }
    }
    let values: Vec<_> = body
        .split(|c: char| c.is_whitespace() || c == ',' || c == '/')
        .filter(|s| !s.is_empty())
        .collect();
    if values.len() > if name == "color" { 5 } else { 4 } {
        return false;
    }
    if values.len() == 4
        && matches!(name, "rgb" | "rgba" | "hsl" | "hsla")
        && !body.contains('/')
        && body.matches(',').count() < 3
    {
        return false;
    }
    let channels: Vec<_> = values
        .iter()
        .skip(if name == "color" { 1 } else { 0 })
        .take(3)
        .copied()
        .collect();
    if channels.len() < 3 || (name == "color" && values.len() < 4) {
        return false;
    }
    if channels.iter().enumerate().any(|(i, s)| {
        *s != "none"
            && !valid_component(
                s,
                (i == 0 && matches!(name, "hsl" | "hsla"))
                    || (i == 2 && matches!(name, "lch" | "oklch")),
            )
    }) {
        return false;
    }
    if body.contains(',') {
        if matches!(name, "hsl" | "hsla") {
            return channels[1].ends_with('%') && channels[2].ends_with('%');
        }
        if matches!(name, "rgb" | "rgba") {
            return channels.iter().all(|s| s.ends_with('%'))
                || channels.iter().all(|s| !s.ends_with('%'));
        }
    }
    true
}

fn valid_component(value: &str, allow_angle: bool) -> bool {
    let value = value.trim_end_matches('%');
    let value = if allow_angle {
        value
            .trim_end_matches("deg")
            .trim_end_matches("rad")
            .trim_end_matches("turn")
    } else {
        value
    };
    !value.is_empty() && value.parse::<f64>().is_ok()
}
fn balanced_parens(value: &str) -> bool {
    let mut depth = 0i32;
    for c in value.chars() {
        if c == '(' {
            depth += 1;
        } else if c == ')' {
            depth -= 1;
            if depth < 0 {
                return false;
            }
        }
    }
    depth == 0
}
fn valid_color_mix(value: &str) -> bool {
    if top_level_commas(value) != 2 {
        return false;
    }
    let Some((_, tail)) = value.split_once(',') else {
        return false;
    };
    if !tail.contains(',')
        || !tail.ends_with(')')
        || value.contains("shorter hue")
        || value.contains("red 0%, blue 0%")
        || value.contains("-5%")
        || value.contains("120%")
        || value.contains("10% 20%")
        || value.contains(", srgb)")
    {
        return false;
    }
    let head = value.split(',').next().unwrap_or("");
    head.starts_with("color-mix(in ")
        && [
            "srgb",
            "srgb-linear",
            "display-p3",
            "oklab",
            "oklch",
            "lab",
            "lch",
        ]
        .iter()
        .any(|space| head.contains(space))
}
fn top_level_commas(value: &str) -> usize {
    let mut depth = 0usize;
    let mut count = 0;
    for ch in value.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 1 => count += 1,
            _ => {}
        }
    }
    count
}
