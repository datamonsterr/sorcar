//! Extraction of comment lines and reference tokens for `cargo xtask doc-refs` (QUAL-013).

/// A candidate reference extracted from a scanned file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RefKind {
    /// A repository or crate-relative path, optionally with cited line numbers.
    Path {
        /// Path portion before any `:LINE` suffix.
        path: String,
        /// Line numbers cited in `:LINE`, `:LINE-LINE`, or `:LINE,LINE`.
        lines: Vec<usize>,
    },
    /// A feature ID like `CHAT-006`.
    FeatureId(String),
    /// An ADR reference like `ADR-0004`.
    Adr(String),
}

/// One extracted reference with its source line number and exact written form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ExtractedRef {
    /// 1-based line number in the citing file.
    pub line: usize,
    /// Reference as written (used in allowlist keys and error messages).
    pub raw: String,
    /// Parsed reference kind.
    pub kind: RefKind,
}

const PATH_PREFIXES: [&str; 7] = [
    "crates/",
    "docs/",
    "xtask/",
    "features/",
    ".github/",
    ".config/",
    "parity/",
];

/// Extracts all candidate references from `text` (`.rs` scans comment text only; `.md` and `.toml`
/// scan the whole text).
pub(super) fn extract_refs(
    file_path: &str,
    text: &str,
    feature_areas: &std::collections::BTreeSet<String>,
) -> Vec<ExtractedRef> {
    let is_rs = file_path.ends_with(".rs");
    let mut out = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let scan_text = if is_rs {
            match extract_rs_comment(line) {
                Some(comment) => comment,
                None => continue,
            }
        } else {
            line
        };
        for segment in local_segments(scan_text) {
            extract_from_segment(idx + 1, segment, feature_areas, &mut out);
        }
    }
    out
}

/// Splits `line` into non-external slices: text after `orca: ` or `so: ` (case-insensitive,
/// word-boundary) is skipped up to `audit: ` or `sorcar: ` (or end of line).
fn local_segments(line: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let mut in_external = false;
    let mut seg_start = 0;
    let mut i = 0;

    while i < line.len() {
        if !line.is_char_boundary(i) {
            i += 1;
            continue;
        }
        let rest = &line[i..];
        let at_word_boundary = i == 0
            || line[..i]
                .chars()
                .next_back()
                .is_some_and(|c| !c.is_alphanumeric() && c != '_' && c != '-');

        if at_word_boundary {
            if !in_external && let Some(len) = match_label(rest, &["orca:", "so:"]) {
                if i > seg_start {
                    segments.push(&line[seg_start..i]);
                }
                in_external = true;
                i += len;
                continue;
            }
            if in_external && let Some(len) = match_label(rest, &["audit:", "sorcar:"]) {
                in_external = false;
                i += len;
                seg_start = i;
                continue;
            }
        }
        i += rest.chars().next().map_or(1, char::len_utf8);
    }

    if !in_external && seg_start < line.len() {
        segments.push(&line[seg_start..]);
    }
    segments
}

fn match_label(rest: &str, labels: &[&str]) -> Option<usize> {
    let bytes = rest.as_bytes();
    for label in labels {
        if bytes.len() > label.len()
            && bytes[..label.len()].eq_ignore_ascii_case(label.as_bytes())
            && bytes[label.len()] == b' '
        {
            return Some(label.len() + 1);
        }
    }
    None
}

/// Returns the `//` comment slice of a Rust source line, ignoring `//` inside string literals.
fn extract_rs_comment(line: &str) -> Option<&str> {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut in_string = false;
    while i < bytes.len() {
        if in_string {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'"' {
            in_string = true;
            i += 1;
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            return Some(&line[i..]);
        }
        i += 1;
    }
    None
}

fn is_delimiter(c: char) -> bool {
    c.is_whitespace() || matches!(c, '`' | '\'' | '"' | '(' | ')' | '[' | ']' | ',' | ';')
}

fn extract_from_segment(
    line_no: usize,
    segment: &str,
    feature_areas: &std::collections::BTreeSet<String>,
    out: &mut Vec<ExtractedRef>,
) {
    let mut pos = 0;
    for raw_tok in segment.split(is_delimiter) {
        let tok_start = pos;
        pos += raw_tok.len();
        if let Some(delim) = segment[pos..].chars().next() {
            pos += delim.len_utf8();
        }
        let tok = raw_tok.trim_end_matches(['.', ':', ')']);
        if tok.is_empty() {
            continue;
        }
        if let Some(kind) = classify_token(tok, &segment[..tok_start], feature_areas) {
            out.push(ExtractedRef {
                line: line_no,
                raw: tok.to_string(),
                kind,
            });
        }
    }
}

fn classify_token(
    tok: &str,
    before: &str,
    feature_areas: &std::collections::BTreeSet<String>,
) -> Option<RefKind> {
    if should_skip_path_token(tok) {
        return None;
    }
    if is_adr_token(tok) {
        if is_so_adr_prefix(before) {
            return None;
        }
        return Some(RefKind::Adr(tok[4..].to_string()));
    }
    if is_feature_id_token(tok, feature_areas) {
        return Some(RefKind::FeatureId(tok.to_string()));
    }
    let (path, lines) = split_line_suffix(tok);
    if is_external_so_path(path) {
        return None;
    }
    if is_repo_path_candidate(path) {
        return Some(RefKind::Path {
            path: path.to_string(),
            lines,
        });
    }
    None
}

fn is_so_adr_prefix(before: &str) -> bool {
    let trimmed = before.trim_end_matches(['`', '\'', '"', '(', '[']);
    trimmed.ends_with("SO ") || trimmed.ends_with("SO's ")
}

fn is_external_so_path(path: &str) -> bool {
    path.starts_with("crates/so-") || path.starts_with("crates/so/")
}

fn should_skip_path_token(tok: &str) -> bool {
    tok.contains('*')
        || tok.contains('<')
        || tok.contains('{')
        || tok.contains('$')
        || tok.contains("...")
        || tok.contains("://")
}

fn is_adr_token(tok: &str) -> bool {
    tok.len() == 8 && tok.starts_with("ADR-") && tok[4..].bytes().all(|b| b.is_ascii_digit())
}

fn is_feature_id_token(tok: &str, feature_areas: &std::collections::BTreeSet<String>) -> bool {
    let Some((area, num)) = tok.split_once('-') else {
        return false;
    };
    (2..=6).contains(&area.len())
        && area.bytes().all(|b| b.is_ascii_uppercase())
        && num.len() == 3
        && num.bytes().all(|b| b.is_ascii_digit())
        && feature_areas.contains(area)
}

fn split_line_suffix(tok: &str) -> (&str, Vec<usize>) {
    let Some((path, suffix)) = tok.rsplit_once(':') else {
        return (tok, Vec::new());
    };
    if let Ok(n) = suffix.parse::<usize>() {
        return (path, vec![n]);
    }
    for sep in ['-', ','] {
        if let Some((a, b)) = suffix.split_once(sep)
            && let (Ok(n1), Ok(n2)) = (a.parse::<usize>(), b.parse::<usize>())
        {
            return (path, vec![n1, n2]);
        }
    }
    (tok, Vec::new())
}

fn is_repo_path_candidate(path: &str) -> bool {
    if PATH_PREFIXES.iter().any(|p| path.starts_with(p)) {
        return true;
    }
    if path.starts_with("sorcar-") && path.contains('/') {
        return true;
    }
    path.ends_with(".md") && path.len() > 3
}
