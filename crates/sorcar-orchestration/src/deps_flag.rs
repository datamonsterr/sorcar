//! `--deps` CLI flag parser (ORCH-004).

use sorcar_core::TaskId;

use crate::error::{OrchError, Result};

const INVALID_DEPS_ERROR: &str = "Invalid --deps: must be a JSON array of task IDs";

/// Parses a `--deps` flag value into task ids (ORCH-004).
///
/// Accepts a JSON array of strings, and also recovers unquoted `[task_a,task_b]` arrays produced
/// when shells strip quotes at the argv boundary, provided every element looks like a generated
/// task id (`task_<id>`).
pub fn parse_deps_flag(raw: &str) -> Result<Vec<TaskId>> {
    if let Ok(deps) = serde_json::from_str::<Vec<TaskId>>(raw) {
        return Ok(deps);
    }
    if let Some(recovered) = recover_argv_stripped_task_deps(raw) {
        return Ok(recovered);
    }
    Err(OrchError::invalid(INVALID_DEPS_ERROR))
}

fn recover_argv_stripped_task_deps(raw: &str) -> Option<Vec<TaskId>> {
    let trimmed = raw.trim();
    let body = trimmed.strip_prefix('[')?.strip_suffix(']')?.trim();
    if body.is_empty() {
        return Some(Vec::new());
    }
    let ids: Vec<TaskId> = body.split(',').map(|s| TaskId::from(s.trim())).collect();
    if ids.iter().all(|id| is_generated_task_id(id)) {
        Some(ids)
    } else {
        None
    }
}

fn is_generated_task_id(value: &str) -> bool {
    let Some(suffix) = value.strip_prefix("task_") else {
        return false;
    };
    !suffix.is_empty()
        && suffix
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::codes;

    #[test]
    fn orch_004_parses_json_array_of_task_ids() {
        let deps = parse_deps_flag(r#"["task_a","task_b"]"#).unwrap();
        assert_eq!(deps, vec!["task_a", "task_b"]);
    }

    #[test]
    fn orch_004_recovers_unquoted_generated_task_ids() {
        let deps = parse_deps_flag("[task_a,task_b]").unwrap();
        assert_eq!(deps, vec!["task_a", "task_b"]);

        let empty = parse_deps_flag("[]").unwrap();
        assert!(empty.is_empty());
    }

    #[test]
    fn orch_004_rejects_non_array_or_invalid_ids() {
        let err = parse_deps_flag("task_a").unwrap_err();
        assert_eq!(err.code, codes::INVALID_ARGUMENT);
        assert_eq!(
            err.message,
            "Invalid --deps: must be a JSON array of task IDs"
        );

        let err_unquoted_non_task = parse_deps_flag("[foo,bar]").unwrap_err();
        assert_eq!(err_unquoted_non_task.code, codes::INVALID_ARGUMENT);
        assert_eq!(
            err_unquoted_non_task.message,
            "Invalid --deps: must be a JSON array of task IDs"
        );
    }
}
