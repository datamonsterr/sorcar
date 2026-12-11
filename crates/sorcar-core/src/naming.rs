//! Workspace display-name sanitising and branch/folder name derivation.

use std::collections::HashSet;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;
use unicode_segmentation::UnicodeSegmentation;

use crate::{CoreError, ErrorCode, error::Result};

/// Maximum length (in Unicode scalar values / chars, cut on grapheme boundaries) for a display name.
pub const DISPLAY_NAME_MAX_CHARS: usize = 120;

// NFC reorders a mark run in quadratic time; real text stays within Unicode's 30-mark stream-safe limit.
const MAX_COMPOSED_MARK_RUN_LENGTH: usize = 64;

/// Target filesystem/git platform for worktree and branch name sanitisation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetPlatform {
    /// POSIX platforms (Linux, macOS, WSL).
    Unix,
    /// Windows (reserves device names like `CON`, `PRN`, `AUX`, `NUL`, `COM1`..`COM9`, `LPT1`..`LPT9`).
    Windows,
}

impl TargetPlatform {
    /// The current compile-time host platform.
    pub fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else {
            Self::Unix
        }
    }
}

/// Sanitises an arbitrary workspace display name before storage.
///
/// - Replaces C0/C1 control characters with spaces
/// - Strips bidirectional override/isolate controls (`U+202A..=U+202E`, `U+2066..=U+2069`)
/// - Normalises to Unicode NFC and collapses whitespace
/// - Caps at [`DISPLAY_NAME_MAX_CHARS`] chars on extended grapheme cluster boundaries
///
/// Returns `None` if the resulting string is empty.
pub fn sanitize_display_name(input: &str) -> Option<String> {
    let without_controls: String = input
        .chars()
        .filter(|&c| !is_bidi_control(c))
        .map(|c| {
            let code = c as u32;
            if code <= 0x1f || (0x7f..=0x9f).contains(&code) {
                ' '
            } else {
                c
            }
        })
        .collect();

    let collapsed = without_controls
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.is_empty() {
        return None;
    }

    let normalized: String = collapsed.nfc().collect();
    let capped = slice_at_grapheme_char_limit(&normalized, DISPLAY_NAME_MAX_CHARS);
    let trimmed = capped.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// Sanitises a workspace name into a valid flat worktree folder name for the current platform.
pub fn sanitize_worktree_name(input: &str) -> Result<String> {
    sanitize_worktree_name_for_platform(input, TargetPlatform::current())
}

/// Sanitises a workspace name into a valid flat worktree folder name for `platform`.
pub fn sanitize_worktree_name_for_platform(
    input: &str,
    platform: TargetPlatform,
) -> Result<String> {
    let segment = sanitize_name_segment(input);
    let finished = finish_worktree_name_segment(&segment, platform);

    if finished.is_empty() && contains_emoji(input) {
        return Ok("workspace".to_owned());
    }
    if finished.is_empty() || finished == "." || finished == ".." {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            "Invalid worktree name",
        ));
    }
    Ok(finished)
}

/// Sanitises a branch name (preserving `/` segment separators) for the current platform.
pub fn sanitize_branch_name(input: &str) -> Result<String> {
    sanitize_branch_name_for_platform(input, TargetPlatform::current())
}

/// Sanitises a branch name (preserving `/` segment separators) for `platform`.
pub fn sanitize_branch_name_for_platform(input: &str, platform: TargetPlatform) -> Result<String> {
    let segments: Vec<String> = input
        .split('/')
        .map(|seg| finish_worktree_name_segment(&sanitize_name_segment(seg), platform))
        .filter(|seg| !seg.is_empty())
        .collect();
    if segments.is_empty() {
        sanitize_worktree_name_for_platform(input, platform)
    } else {
        Ok(segments.join("/"))
    }
}

/// Generates a non-empty, valid, unique workspace/branch name given `existing` names (WS-004).
pub fn generate_workspace_name<I>(existing: I) -> String
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    let used: HashSet<String> = existing
        .into_iter()
        .map(|s| s.as_ref().trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    for tier in 1u32.. {
        for base in MARINE_CREATURES {
            let candidate = if tier == 1 {
                (*base).to_owned()
            } else {
                format!("{base}-{tier}")
            };
            if !used.contains(&candidate) {
                return candidate;
            }
        }
    }

    unreachable!("unbounded tier iterator always yields an unused name")
}

fn sanitize_name_segment(input: &str) -> String {
    let composed = compose_safe_mark_runs(input);
    let trimmed = composed.trim();

    let mut replaced = String::with_capacity(trimmed.len());
    let mut prev_was_dash = false;
    for c in trimmed.chars() {
        if is_allowed_segment_char(c) && !is_default_ignorable_mark(c) {
            if c == '-' {
                if !prev_was_dash {
                    replaced.push('-');
                    prev_was_dash = true;
                }
            } else {
                replaced.push(c);
                prev_was_dash = false;
            }
        } else if !prev_was_dash {
            replaced.push('-');
            prev_was_dash = true;
        }
    }

    // Strip combining marks at start or immediately following `.`, `_`, or `-`, then collapse `-`.
    let mut stripped = String::with_capacity(replaced.len());
    let mut at_boundary = true;
    let mut last_dash = false;
    for c in replaced.chars() {
        if is_combining_mark(c) && at_boundary {
            continue;
        }
        if c == '-' {
            if !last_dash {
                stripped.push('-');
                last_dash = true;
            }
            at_boundary = true;
        } else {
            stripped.push(c);
            last_dash = false;
            at_boundary = matches!(c, '.' | '_');
        }
    }
    stripped
}

fn compose_safe_mark_runs(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let base = chars[i];
        if !is_combining_mark(base) && i + 1 < chars.len() && is_combining_mark(chars[i + 1]) {
            let start = i;
            i += 1;
            while i < chars.len() && is_combining_mark(chars[i]) {
                i += 1;
            }
            let run_utf16_len: usize = chars[start..i].iter().map(|c| c.len_utf16()).sum();
            if run_utf16_len > MAX_COMPOSED_MARK_RUN_LENGTH {
                out.push(base);
                out.push('-');
            } else {
                out.extend(chars[start..i].iter().copied().nfc());
            }
        } else {
            out.push(base);
            i += 1;
        }
    }
    out
}

fn finish_worktree_name_segment(segment: &str, platform: TargetPlatform) -> String {
    let mut collapsed = String::with_capacity(segment.len());
    let mut prev_dot = false;
    for c in segment.chars() {
        if c == '.' {
            if !prev_dot {
                collapsed.push('.');
                prev_dot = true;
            }
        } else {
            collapsed.push(c);
            prev_dot = false;
        }
    }
    let trimmed = collapsed.trim_matches(|c| c == '.' || c == '-');
    escape_windows_device_name(trimmed, platform)
}

fn escape_windows_device_name(segment: &str, platform: TargetPlatform) -> String {
    if platform != TargetPlatform::Windows || segment.is_empty() {
        return segment.to_owned();
    }
    let stem = segment.split('.').next().unwrap_or("").trim_end();
    if is_windows_reserved_device(stem) {
        format!("_{segment}")
    } else {
        segment.to_owned()
    }
}

fn is_windows_reserved_device(stem: &str) -> bool {
    let lower = stem.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "con" | "prn" | "aux" | "nul" | "clock$" | "conin$" | "conout$"
    ) {
        return true;
    }
    if let Some(rest) = lower
        .strip_prefix("com")
        .or_else(|| lower.strip_prefix("lpt"))
    {
        return matches!(
            rest,
            "1" | "2"
                | "3"
                | "4"
                | "5"
                | "6"
                | "7"
                | "8"
                | "9"
                | "\u{00b9}"
                | "\u{00b2}"
                | "\u{00b3}"
        );
    }
    false
}

fn is_allowed_segment_char(c: char) -> bool {
    c.is_alphabetic() || c.is_numeric() || is_combining_mark(c) || matches!(c, '.' | '_' | '-')
}

fn is_default_ignorable_mark(c: char) -> bool {
    matches!(
        c,
        '\u{034f}'
            | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180d}'
            | '\u{180f}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{e0100}'..='\u{e01ef}'
    )
}

fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn slice_at_grapheme_char_limit(value: &str, max_chars: usize) -> &str {
    if max_chars == 0 {
        return "";
    }
    if value.chars().count() <= max_chars {
        return value;
    }
    let mut char_count = 0;
    let mut byte_end = 0;
    for grapheme in value.graphemes(true) {
        let g_chars = grapheme.chars().count();
        if char_count + g_chars > max_chars {
            break;
        }
        char_count += g_chars;
        byte_end += grapheme.len();
    }
    if byte_end == 0 {
        // Fallback when a single grapheme cluster exceeds `max_chars` (e.g. stacked marks).
        let mut fallback_end = 0;
        for (idx, c) in value.char_indices().take(max_chars) {
            fallback_end = idx + c.len_utf8();
        }
        return &value[..fallback_end];
    }
    &value[..byte_end]
}

fn contains_emoji(input: &str) -> bool {
    input.chars().any(|c| {
        matches!(
            c,
            '\u{203c}'
                | '\u{2049}'
                | '\u{20e3}'
                | '\u{2300}'..='\u{23ff}'
                | '\u{2600}'..='\u{27bf}'
                | '\u{2b50}'
                | '\u{2b55}'
                | '\u{3030}'
                | '\u{303d}'
                | '\u{3297}'
                | '\u{3299}'
                | '\u{1f1e6}'..='\u{1f1ff}'
                | '\u{1f300}'..='\u{1faff}'
        )
    })
}

const MARINE_CREATURES: &[&str] = &[
    "nautilus",
    "seahorse",
    "starfish",
    "coral",
    "narwhal",
    "jellyfish",
    "octopus",
    "manta",
    "dolphin",
    "manatee",
    "cuttlefish",
    "anemone",
    "urchin",
    "triton",
    "nudibranch",
    "coelacanth",
    "oarfish",
    "beluga",
    "dugong",
    "porpoise",
    "stingray",
    "hammerhead",
    "wobbegong",
    "sawfish",
    "chimaera",
    "anglerfish",
    "viperfish",
    "dragonfish",
    "axolotl",
    "otter",
    "seadragon",
    "seahare",
    "squid",
    "argonaut",
    "sponge",
    "barnacle",
    "cowrie",
    "guitarfish",
    "lamprey",
    "isopod",
    "lionfish",
    "clownfish",
    "angelfish",
    "butterflyfish",
    "parrotfish",
    "pufferfish",
    "moonfish",
    "firefish",
    "unicornfish",
    "rainbowfish",
    "betta",
    "discus",
    "arowana",
    "koi",
    "piranha",
    "barracuda",
    "moray",
    "sunfish",
    "lanternfish",
];

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn ws_003_preserves_non_ascii_letters_and_numbers() {
        assert_eq!(sanitize_worktree_name("中文").unwrap(), "中文");
        assert_eq!(
            sanitize_worktree_name("日本語 テスト").unwrap(),
            "日本語-テスト"
        );
        assert_eq!(sanitize_worktree_name("café-déjà").unwrap(), "café-déjà");
        assert_eq!(sanitize_worktree_name("Привет мир").unwrap(), "Привет-мир");
    }

    #[test]
    fn ws_003_keeps_vowel_signs_and_viramas_with_their_letters() {
        assert_eq!(
            sanitize_worktree_name("हिन्दी परीक्षण").unwrap(),
            "हिन्दी-परीक्षण"
        );
        assert_eq!(sanitize_worktree_name("ที่นี่ ทดสอบ").unwrap(), "ที่นี่-ทดสอบ");
    }

    #[test]
    fn ws_003_composes_decomposed_accents_and_split_vowels_to_nfc() {
        assert_eq!(sanitize_worktree_name("Rene\u{0301}e").unwrap(), "Renée");
        assert_eq!(
            sanitize_worktree_name("Tie\u{0302}\u{0301}ng Vie\u{0323}\u{0302}t").unwrap(),
            "Ti\u{1ebf}ng-Vi\u{1ec7}t"
        );
        assert_eq!(
            sanitize_worktree_name("\u{0995}\u{09c7}\u{09be}\u{09a8}").unwrap(),
            "\u{0995}\u{09cb}\u{09a8}"
        );
    }

    #[test]
    fn ws_003_turns_overlong_mark_run_into_dash() {
        let input = format!("a{}b", "\u{0301}".repeat(100));
        assert_eq!(sanitize_worktree_name(&input).unwrap(), "a-b");
    }

    #[test]
    fn ws_003_escapes_windows_device_names_only_on_windows() {
        assert_eq!(
            sanitize_worktree_name_for_platform("con", TargetPlatform::Windows).unwrap(),
            "_con"
        );
        assert_eq!(
            sanitize_worktree_name_for_platform("AUX", TargetPlatform::Windows).unwrap(),
            "_AUX"
        );
        assert_eq!(
            sanitize_worktree_name_for_platform("nul.txt", TargetPlatform::Windows).unwrap(),
            "_nul.txt"
        );
        assert_eq!(
            sanitize_worktree_name_for_platform("com0", TargetPlatform::Windows).unwrap(),
            "com0"
        );
        assert_eq!(
            sanitize_worktree_name_for_platform("console", TargetPlatform::Windows).unwrap(),
            "console"
        );
        assert_eq!(
            sanitize_worktree_name_for_platform("COM10", TargetPlatform::Windows).unwrap(),
            "COM10"
        );
        assert_eq!(
            sanitize_branch_name_for_platform("con", TargetPlatform::Windows).unwrap(),
            "_con"
        );
        assert_eq!(
            sanitize_branch_name_for_platform("aux/nul.txt", TargetPlatform::Windows).unwrap(),
            "_aux/_nul.txt"
        );
        assert_eq!(
            sanitize_branch_name_for_platform("fix/console", TargetPlatform::Windows).unwrap(),
            "fix/console"
        );

        assert_eq!(
            sanitize_worktree_name_for_platform("con", TargetPlatform::Unix).unwrap(),
            "con"
        );
        assert_eq!(
            sanitize_branch_name_for_platform("aux/nul.txt", TargetPlatform::Unix).unwrap(),
            "aux/nul.txt"
        );
    }

    #[test]
    fn ws_003_turns_invisible_marks_into_dashes() {
        assert_eq!(
            sanitize_worktree_name("Fix\u{fe0f} login").unwrap(),
            "Fix-login"
        );
        assert_eq!(sanitize_worktree_name("a\u{034f}b").unwrap(), "a-b");
    }

    #[test]
    fn ws_003_strips_bidi_overrides_from_display_name() {
        assert_eq!(
            sanitize_display_name("Review \u{202e}exe.txt").as_deref(),
            Some("Review exe.txt")
        );
    }

    #[test]
    fn ws_003_caps_display_name_at_120_chars_on_grapheme_boundaries() {
        // Multi-codepoint ZWJ emoji straddling the 120-char boundary must not be split.
        let zwj_tail = format!("{}👨‍👩‍👧‍👦 tail", "a".repeat(119));
        let capped = sanitize_display_name(&zwj_tail).unwrap();
        assert_eq!(capped, "a".repeat(119));
        assert!(capped.chars().count() <= DISPLAY_NAME_MAX_CHARS);

        // Single-codepoint emoji right after 120 chars is excluded cleanly.
        let over_120 = format!("{}😀", "a".repeat(120));
        assert_eq!(sanitize_display_name(&over_120).unwrap(), "a".repeat(120));

        // Exactly 120 chars ending in an emoji fits completely.
        let exact_120 = format!("{}😀 tail", "a".repeat(119));
        assert_eq!(
            sanitize_display_name(&exact_120).unwrap(),
            format!("{}😀", "a".repeat(119))
        );
    }

    #[test]
    fn ws_004_generates_non_empty_valid_unique_names() {
        let mut existing = BTreeSet::new();
        for _ in 0..(MARINE_CREATURES.len() + 5) {
            let name = generate_workspace_name(&existing);
            assert!(!name.is_empty());
            assert_eq!(sanitize_branch_name(&name).unwrap(), name);
            assert!(
                existing.insert(name.clone()),
                "duplicate generated name: {name}"
            );
        }
    }
}
