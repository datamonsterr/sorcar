//! Ripgrep argument construction and in-process file search.
use super::listing::{FileModelError, SearchOptions};
use regex::RegexBuilder;
use std::fs;
use std::io::Read;
use std::path::Path;

/// One text-search match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMatch {
    /// 1-based line.
    pub line: usize,
    /// Full matching line.
    pub content: String,
}
/// File and matches in search results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchFile {
    /// Relative file path.
    pub path: String,
    /// Matches.
    pub matches: Vec<SearchMatch>,
}
/// Search results with truncation indicator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResults {
    /// Sorted files.
    pub files: Vec<SearchFile>,
    /// Whether more results were available.
    pub truncated: bool,
}
/// Search workspace files in-process, skipping `.git`/`.jj`, with plain or regex matching.
pub fn search_in_files(
    root: impl AsRef<Path>,
    query: &str,
    opts: &SearchOptions,
    max_results: usize,
) -> Result<SearchResults, FileModelError> {
    let pattern = if opts.use_regex {
        query.to_owned()
    } else {
        regex::escape(query)
    };
    let pattern = if opts.whole_word {
        format!("\\b(?:{pattern})\\b")
    } else {
        pattern
    };
    let re = RegexBuilder::new(&pattern)
        .case_insensitive(!opts.case_sensitive)
        .build()?;
    let mut paths = Vec::new();
    let mut todo = vec![root.as_ref().to_path_buf()];
    while let Some(dir) = todo.pop() {
        for e in fs::read_dir(dir)? {
            let e = e?;
            let p = e.path();
            let n = e.file_name().to_string_lossy().to_string();
            if n == ".git" || n == ".jj" {
                continue;
            }
            if e.file_type()?.is_dir() {
                todo.push(p);
            } else {
                paths.push(p);
            }
        }
    }
    paths.sort();
    let mut files = Vec::new();
    let mut count = 0;
    let mut truncated = false;
    for path in paths {
        if let Ok(mut f) = fs::File::open(&path) {
            let mut bytes = Vec::new();
            f.read_to_end(&mut bytes)?;
            if bytes.len() > 5 * 1024 * 1024 || bytes.contains(&0) {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            let mut matches = Vec::new();
            for (i, line) in text.lines().enumerate() {
                if re.is_match(line) {
                    if count >= max_results {
                        truncated = true;
                        break;
                    }
                    matches.push(SearchMatch {
                        line: i + 1,
                        content: line.to_owned(),
                    });
                    count += 1;
                }
            }
            if !matches.is_empty() {
                files.push(SearchFile {
                    path: path
                        .strip_prefix(root.as_ref())
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .replace('\\', "/"),
                    matches,
                });
            }
        }
        if truncated {
            break;
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(SearchResults { files, truncated })
}
