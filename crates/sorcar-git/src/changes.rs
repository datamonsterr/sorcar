//! Parsing Git's NUL-separated changed-file lists (GIT-012).
use serde::Serialize;
use thiserror::Error;

/// A file changed between two Git revisions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitChange {
    /// New/current path.
    pub path: String,
    /// Change kind.
    pub status: ChangeStatus,
    /// Previous path for renames and copies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
}

/// Supported diff change kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeStatus {
    /// File content modified.
    Modified,
    /// File added.
    Added,
    /// File deleted.
    Deleted,
    /// File renamed.
    Renamed,
    /// File copied.
    Copied,
}

/// Parsing error for malformed name-status output.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ChangeListError {
    /// A required NUL-delimited field was truncated.
    #[error("Incomplete Git change record")]
    Incomplete,
    /// A status field did not follow Git's format.
    #[error("Invalid Git change record")]
    Invalid,
    /// A record had an empty path.
    #[error("Missing Git change path")]
    Missing,
}

/// Parse `git diff --name-status -z` output. Invalid UTF-8 path bytes are converted lossily;
/// valid UTF-8 paths (including tabs/newlines) are preserved exactly.
pub fn parse_change_list(bytes: &[u8]) -> Result<Vec<GitChange>, ChangeListError> {
    let mut fields = bytes.split(|b| *b == 0);
    let mut result = Vec::new();
    while let Some(header) = fields.next() {
        if header.is_empty() {
            break;
        }
        let h = std::str::from_utf8(header).map_err(|_| ChangeListError::Invalid)?;
        let code = h
            .as_bytes()
            .first()
            .copied()
            .ok_or(ChangeListError::Invalid)?;
        let suffix = &h[1..];
        if !suffix.bytes().all(|b| b.is_ascii_digit())
            || !matches!(code, b'M' | b'A' | b'D' | b'R' | b'C' | b'T')
        {
            return Err(ChangeListError::Invalid);
        }
        let first = fields.next().ok_or(ChangeListError::Incomplete)?;
        if first.is_empty() && matches!(code, b'R' | b'C') {
            return Err(ChangeListError::Incomplete);
        }
        if first.is_empty() {
            return Err(ChangeListError::Missing);
        }
        let (old_path, path) = if matches!(code, b'R' | b'C') {
            let new = fields
                .next()
                .filter(|p| !p.is_empty())
                .ok_or(ChangeListError::Incomplete)?;
            (Some(path_string(first)), path_string(new))
        } else {
            (None, path_string(first))
        };
        let status = match code {
            b'A' => ChangeStatus::Added,
            b'D' => ChangeStatus::Deleted,
            b'R' => ChangeStatus::Renamed,
            b'C' => ChangeStatus::Copied,
            _ => ChangeStatus::Modified,
        };
        result.push(GitChange {
            path,
            status,
            old_path,
        });
    }
    if !bytes.is_empty() && !bytes.ends_with(&[0]) {
        return Err(ChangeListError::Incomplete);
    }
    Ok(result)
}

fn path_string(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_012_parses_name_status_and_preserves_utf8_paths() {
        let bytes = b"M\0tab\tline\n\xe6\x97\xa5\0R100\0old\0new\0C080\0src\0copy\0T\0type\0";
        let result = parse_change_list(bytes).expect("valid records");
        assert_eq!(result.len(), 4);
        assert_eq!(result[0].path, "tab\tline\n日");
        assert_eq!(result[1].old_path.as_deref(), Some("old"));
        assert_eq!(result[1].status, ChangeStatus::Renamed);
        assert_eq!(result[2].status, ChangeStatus::Copied);
        assert_eq!(result[3].status, ChangeStatus::Modified);
    }

    #[test]
    fn git_012_rejects_truncated_and_unknown_records() {
        assert_eq!(
            parse_change_list(b"R100\0old\0"),
            Err(ChangeListError::Incomplete)
        );
        assert_eq!(
            parse_change_list(b"Q\0file\0"),
            Err(ChangeListError::Invalid)
        );
    }
    #[test]
    fn git_012_preserves_path_bytes_and_reports_orca_errors() {
        let name = "tab\tnewline\nquote\" unicode-日本語";
        let mut records = b"M\0".to_vec();
        records.extend_from_slice(name.as_bytes());
        records.push(0);
        let parsed = parse_change_list(&records).expect("name status");
        assert_eq!(parsed[0].path.as_bytes(), name.as_bytes());
        assert_eq!(
            parse_change_list(b"M\0path"),
            Err(ChangeListError::Incomplete)
        );
        assert_eq!(
            parse_change_list(b"Z\0path\0"),
            Err(ChangeListError::Invalid)
        );
    }
}
