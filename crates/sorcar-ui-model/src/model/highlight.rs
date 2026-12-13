//! Small window-free syntax tokenizer for common source and document files.
use std::ops::Range;
use std::path::Path;

/// Supported tokenizer language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    /// Rust source.
    Rust,
    /// TypeScript source.
    TypeScript,
    /// Python source.
    Python,
    /// Markdown.
    Markdown,
    /// TOML.
    Toml,
    /// JSON.
    Json,
}
impl Language {
    /// Infer a supported language from a file extension.
    pub fn from_path(path: impl AsRef<Path>) -> Option<Self> {
        match path
            .as_ref()
            .extension()?
            .to_str()?
            .to_ascii_lowercase()
            .as_str()
        {
            "rs" => Some(Self::Rust),
            "ts" | "tsx" => Some(Self::TypeScript),
            "py" => Some(Self::Python),
            "md" | "markdown" => Some(Self::Markdown),
            "toml" => Some(Self::Toml),
            "json" => Some(Self::Json),
            _ => None,
        }
    }
}
/// Token category emitted by the line tokenizer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    /// Language keyword.
    Keyword,
    /// Quoted string.
    String,
    /// Comment.
    Comment,
    /// Numeric literal.
    Number,
    /// Type-like identifier.
    Type,
    /// Punctuation.
    Punctuation,
    /// Markdown heading marker.
    Heading,
    /// Unclassified text.
    Text,
}
/// Highlight span with UTF-8 byte offsets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    /// Byte range in the input line.
    pub range: Range<usize>,
    /// Token category.
    pub kind: TokenKind,
}
/// Persistent lexical state across lines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HighlightState {
    /// Active multiline block comment.
    pub block_comment: bool,
    /// Active quote delimiter, if a string continues across lines.
    pub string_quote: Option<char>,
}
/// Tokenize one line and return spans and updated multiline state.
#[expect(
    clippy::too_many_lines,
    reason = "QUAL-010: existing long function; split it when it next changes"
)]
pub fn highlight_line(
    lang: Language,
    mut state: HighlightState,
    line: &str,
) -> (Vec<Span>, HighlightState) {
    let mut spans = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    if lang == Language::Markdown {
        let n = line.chars().take_while(|c| *c == '#').count();
        if n > 0 && line[n..].starts_with(' ') {
            spans.push(Span {
                range: 0..n,
                kind: TokenKind::Heading,
            });
            i = n;
        }
    }
    while i < bytes.len() {
        if state.block_comment {
            let start = i;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            if i + 1 < bytes.len() {
                i += 2;
                state.block_comment = false;
            } else {
                i = bytes.len();
            }
            spans.push(Span {
                range: start..i,
                kind: TokenKind::Comment,
            });
            continue;
        }
        if let Some(q) = state.string_quote {
            let start = i;
            let mut closed = false;
            while i < bytes.len() {
                if bytes[i] == q as u8 && (i == 0 || bytes[i - 1] != b'\\') {
                    i += 1;
                    closed = true;
                    break;
                }
                i += 1;
            }
            spans.push(Span {
                range: start..i,
                kind: TokenKind::String,
            });
            if closed {
                state.string_quote = None;
            }
            continue;
        }
        let c = bytes[i];
        if (c == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/')
            || ((lang == Language::Python || lang == Language::Toml) && c == b'#')
        {
            spans.push(Span {
                range: i..bytes.len(),
                kind: TokenKind::Comment,
            });
            break;
        }
        if c == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            let start = i;
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            if i + 1 < bytes.len() {
                i += 2;
            } else {
                i = bytes.len();
                state.block_comment = true;
            }
            spans.push(Span {
                range: start..i,
                kind: TokenKind::Comment,
            });
            continue;
        }
        if c == b'\'' || c == b'"' {
            let q = c as char;
            let start = i;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == c && (i == 0 || bytes[i - 1] != b'\\') {
                    i += 1;
                    break;
                }
                i += 1;
            }
            let closed = i > start + 1 && bytes[i - 1] == c;
            if !closed {
                state.string_quote = Some(q);
            }
            spans.push(Span {
                range: start..i,
                kind: TokenKind::String,
            });
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_')
            {
                i += 1;
            }
            spans.push(Span {
                range: start..i,
                kind: TokenKind::Number,
            });
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &line[start..i];
            let kind = if is_keyword(lang, word) {
                TokenKind::Keyword
            } else if word.chars().next().is_some_and(char::is_uppercase) {
                TokenKind::Type
            } else {
                TokenKind::Text
            };
            spans.push(Span {
                range: start..i,
                kind,
            });
            continue;
        }
        if !c.is_ascii_whitespace() {
            spans.push(Span {
                range: i..i + 1,
                kind: TokenKind::Punctuation,
            });
        }
        i += 1;
    }
    (spans, state)
}
fn is_keyword(lang: Language, w: &str) -> bool {
    let words = match lang {
        Language::Rust => {
            "as async await break const continue crate else enum extern false fn for if impl in let loop match mod move mut pub ref return self static struct trait true type unsafe use where while"
        }
        Language::TypeScript => {
            "async await break case catch class const continue default delete do else export extends false finally for from function if import in instanceof interface let new null return static super switch this throw true try type typeof undefined var void while"
        }
        Language::Python => {
            "and as assert async await break class continue def del elif else except False finally for from global if import in is lambda None nonlocal not or pass raise return True try while with yield"
        }
        Language::Toml => "true false",
        Language::Json => "true false null",
        Language::Markdown => "",
    };
    words.split_whitespace().any(|x| x == w)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edit_012_all_supported_languages_match_recorded_fixtures() {
        let paths = [
            ("rs", Language::Rust),
            ("ts", Language::TypeScript),
            ("py", Language::Python),
            ("md", Language::Markdown),
            ("toml", Language::Toml),
            ("json", Language::Json),
        ];
        for (ext, lang) in paths {
            let source = fixture_source(ext);
            let expected = fixture_tokens(ext);
            let mut state = HighlightState::default();
            let mut actual = String::new();
            for (i, line) in source.lines().enumerate() {
                let (spans, next) = highlight_line(lang, state, line);
                state = next;
                for s in spans {
                    use std::fmt::Write;
                    let _ = writeln!(
                        actual,
                        "{}:{}:{}:{:?}",
                        i + 1,
                        s.range.start,
                        s.range.end,
                        s.kind
                    );
                }
            }
            assert_eq!(actual, expected, "{ext}");
        }
    }
    fn fixture_source(ext: &str) -> &'static str {
        match ext {
            "rs" => include_str!("../../tests/fixtures/highlight/sample.rs"),
            "ts" => include_str!("../../tests/fixtures/highlight/sample.ts"),
            "py" => include_str!("../../tests/fixtures/highlight/sample.py"),
            "md" => include_str!("../../tests/fixtures/highlight/sample.md"),
            "toml" => include_str!("../../tests/fixtures/highlight/sample.toml"),
            _ => include_str!("../../tests/fixtures/highlight/sample.json"),
        }
    }
    fn fixture_tokens(ext: &str) -> &'static str {
        match ext {
            "rs" => include_str!("../../tests/fixtures/highlight/sample.rs.tokens"),
            "ts" => include_str!("../../tests/fixtures/highlight/sample.ts.tokens"),
            "py" => include_str!("../../tests/fixtures/highlight/sample.py.tokens"),
            "md" => include_str!("../../tests/fixtures/highlight/sample.md.tokens"),
            "toml" => include_str!("../../tests/fixtures/highlight/sample.toml.tokens"),
            _ => include_str!("../../tests/fixtures/highlight/sample.json.tokens"),
        }
    }
}
