//! Task and worker list formatting and validation (ORCH-026).

use crate::error::{OrchError, Result};
use crate::model::Task;

/// Maximum UTF-16 code units for a task title in list rows.
pub const TASK_ROW_TITLE_MAX_CODE_UNITS: usize = 60;

/// Maximum `--limit` accepted by `worker-list`.
pub const WORKER_LIST_MAX_LIMIT: usize = 100;

/// Formats a task list row as `<id> [<status>] <title>`, cutting `title` at 60 UTF-16 code units
/// without splitting a surrogate pair / emoji (ORCH-026).
pub fn format_task_row(task: &Task) -> String {
    let label = if task.title.is_empty() {
        task.spec.lines().next().unwrap_or("")
    } else {
        task.title.as_str()
    };
    let clipped = slice_at_utf16_limit(label, TASK_ROW_TITLE_MAX_CODE_UNITS);
    format!("{} [{}] {}", task.id, task.status.as_str(), clipped)
}

/// Validates `--limit` for `worker-list` (1..=100) (ORCH-026).
pub fn validate_limit(limit: usize) -> Result<usize> {
    if !(1..=WORKER_LIST_MAX_LIMIT).contains(&limit) {
        return Err(OrchError::invalid(format!(
            "Invalid --limit {limit}: must be between 1 and {WORKER_LIST_MAX_LIMIT}"
        )));
    }
    Ok(limit)
}

/// Slices `value` to at most `limit` UTF-16 code units without splitting a surrogate pair.
pub fn slice_at_utf16_limit(value: &str, limit: usize) -> &str {
    let mut utf16_len = 0usize;
    let mut byte_end = 0usize;
    for ch in value.chars() {
        let width = ch.len_utf16();
        if utf16_len + width > limit {
            break;
        }
        utf16_len += width;
        byte_end += ch.len_utf8();
    }
    &value[..byte_end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::codes;
    use crate::model::TaskStatus;

    fn sample_task(id: &str, status: TaskStatus, title: &str) -> Task {
        Task {
            id: id.to_string(),
            run_id: "run_1".to_string(),
            title: title.to_string(),
            spec: title.to_string(),
            display_name: None,
            status,
            deps: Vec::new(),
            parent: None,
            result: None,
            note: None,
            attempt_series: 0,
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn orch_026_formats_task_row_without_splitting_emoji() {
        let a59 = "a".repeat(59);
        let task = sample_task("task_1", TaskStatus::Pending, &format!("{a59}😀tail"));
        assert_eq!(format_task_row(&task), format!("task_1 [pending] {a59}"));

        let a58 = "a".repeat(58);
        let fits = sample_task("task_2", TaskStatus::Ready, &format!("{a58}😀tail"));
        assert_eq!(format_task_row(&fits), format!("task_2 [ready] {a58}😀"));

        let done = sample_task("task_3", TaskStatus::Completed, "Audit");
        assert_eq!(format_task_row(&done), "task_3 [completed] Audit");
    }

    #[test]
    fn orch_026_validates_worker_list_limit() {
        assert_eq!(validate_limit(1).unwrap(), 1);
        assert_eq!(validate_limit(100).unwrap(), 100);

        let err_zero = validate_limit(0).unwrap_err();
        assert_eq!(err_zero.code, codes::INVALID_ARGUMENT);

        let err_over = validate_limit(101).unwrap_err();
        assert_eq!(err_over.code, codes::INVALID_ARGUMENT);
    }
}
