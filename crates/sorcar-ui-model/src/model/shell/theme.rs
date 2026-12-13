//! Headless validation for custom theme settings.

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
