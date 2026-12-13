//! Window-free settings search scoring, adapted from Orca.
use std::collections::BTreeSet;
use unicode_normalization::UnicodeNormalization;

/// Searchable setting entry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsSearchEntry {
    /// Setting or pane title.
    pub title: String,
    /// Optional explanatory copy.
    pub description: Option<String>,
    /// Search terms associated with the setting.
    pub keywords: Vec<String>,
}

/// Folds diacritics and case, including Turkish dotless i.
pub fn fold(value: &str) -> String {
    let folded = value
        .nfd()
        .filter(|c| !('\u{0300}'..='\u{036f}').contains(c))
        .collect::<String>()
        .to_lowercase()
        .replace('ı', "i");
    folded.nfc().collect()
}

/// Returns whether the query exceeds Orca's 2 KiB UTF-8 limit.
pub fn is_query_too_large(query: &str) -> bool {
    query.len() > 2 * 1024
}

/// Scores an entry using Orca's whole-query tiers and all-word fallback.
pub fn score(query: &str, entry: &SettingsSearchEntry) -> u32 {
    if is_query_too_large(query) {
        return 0;
    }
    let q = fold(query.trim());
    if q.is_empty() {
        return 1;
    }
    let mut fields: Vec<(&str, (u32, u32, u32))> = vec![
        (entry.title.as_str(), (700, 650, 600)),
        (entry.description.as_deref().unwrap_or(""), (500, 450, 400)),
    ];
    fields.extend(entry.keywords.iter().map(|s| (s.as_str(), (300, 250, 200))));
    let mut best = 0;
    let mut words = Vec::new();
    for (raw, tier) in fields {
        let text = fold(raw);
        let score = if text == q {
            tier.0
        } else if text.starts_with(&q) {
            tier.1
        } else if text.contains(&q) {
            tier.2
        } else {
            0
        };
        best = best.max(score);
        words.extend(split_words(&text));
    }
    if best > 0 {
        return best;
    }
    let query_words = split_words(&q);
    if query_words.len() < 2 {
        return 0;
    }
    let distinct: BTreeSet<_> = query_words.iter().cloned().collect();
    if distinct.len() > 8 {
        return 0;
    }
    let all_match = distinct.iter().all(|token| {
        if is_unsegmented(token) {
            return words.iter().any(|word| word.contains(token));
        }
        words.iter().any(|word| {
            if token.chars().count() < 3 {
                word == token
            } else {
                word.starts_with(token)
            }
        })
    });
    if all_match { 100 } else { 0 }
}

/// Returns whether an entry matches the query.
pub fn matches(query: &str, entry: &SettingsSearchEntry) -> bool {
    score(query, entry) > 0
}

fn is_unsegmented(word: &str) -> bool {
    word.chars().next().is_some_and(is_cjk)
}
fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x9fff | 0xf900..=0xfaff | 0x3040..=0x30ff | 0xac00..=0xd7af)
}
fn split_words(value: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut current = String::new();
    let mut previous_cjk = None;
    for ch in value.chars() {
        if ch.is_alphanumeric() || is_mark(ch) || is_variation(ch) {
            let cjk = is_cjk(ch);
            if !current.is_empty()
                && cjk != previous_cjk.unwrap_or(cjk)
                && !is_mark(ch)
                && !is_variation(ch)
            {
                result.push(std::mem::take(&mut current));
            }
            current.push(ch);
            if !is_mark(ch) && !is_variation(ch) {
                previous_cjk = Some(cjk);
            }
        } else if !current.is_empty() {
            result.push(std::mem::take(&mut current));
            previous_cjk = None;
        }
    }
    if !current.is_empty() {
        result.push(current);
    }
    result
}
fn is_mark(c: char) -> bool {
    matches!(c as u32, 0x0300..=0x036f | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff | 0x3099..=0x309a | 0xfe20..=0xfe2f)
}
fn is_variation(c: char) -> bool {
    matches!(c as u32, 0xfe00..=0xfe0f | 0xe0100..=0xe01ef)
}
