//! Output rendering for text and JSON CLI modes.

use serde::Serialize;
use serde_json::Value;

use crate::args::CliError;
use crate::text;

/// Rendered standard output, standard error, and process exit code for a CLI invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    /// Text to write to standard output.
    pub stdout: String,
    /// Text to write to standard error.
    pub stderr: String,
    /// Process exit code (`0` for success, non-zero for failure).
    pub exit_code: i32,
}

#[derive(Serialize)]
struct JsonSuccess<'a> {
    ok: bool,
    result: &'a Value,
}

#[derive(Serialize)]
struct JsonFailure<'a> {
    ok: bool,
    error: &'a CliError,
}

fn ensure_trailing_newline(mut text: String) -> String {
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

fn serialize_json_line<T: Serialize>(value: &T) -> String {
    match serde_json::to_string(value) {
        Ok(mut line) => {
            line.push('\n');
            line
        }
        Err(err) => format!(
            "{{\"ok\":false,\"error\":{{\"code\":\"serialization_error\",\"message\":{},\"data\":null}}}}\n",
            serde_json::to_string(&err.to_string()).unwrap_or_else(|_| "\"error\"".to_string())
        ),
    }
}

fn next_steps_from_data(data: Option<&Value>) -> Vec<&str> {
    data.and_then(|d| d.get("nextSteps"))
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// Renders a command outcome into [`Rendered`] output streams and exit code.
pub fn render(outcome: Result<Value, CliError>, json: bool) -> Rendered {
    render_command(&[], outcome, json)
}

/// Renders a command outcome into [`Rendered`] output streams and exit code, applying
/// command-specific text formatting when `json` is `false`.
pub fn render_command(
    command_path: &[String],
    outcome: Result<Value, CliError>,
    json: bool,
) -> Rendered {
    if !json
        && command_path.len() == 2
        && command_path[0] == "git"
        && command_path[1] == "diff"
        && let Ok(Value::Object(ref map)) = outcome
        && let Some(diff) = map.get("diff").and_then(Value::as_str)
    {
        return Rendered {
            stdout: ensure_trailing_newline(diff.to_string()),
            stderr: String::new(),
            exit_code: 0,
        };
    }

    if json {
        return match outcome {
            Ok(result) => Rendered {
                stdout: serialize_json_line(&JsonSuccess {
                    ok: true,
                    result: &result,
                }),
                stderr: String::new(),
                exit_code: 0,
            },
            Err(error) => Rendered {
                stdout: serialize_json_line(&JsonFailure {
                    ok: false,
                    error: &error,
                }),
                stderr: String::new(),
                exit_code: 1,
            },
        };
    }

    match outcome {
        Ok(value) => {
            let stdout = match text::format(command_path, &value) {
                Some(text) => text,
                None => generic_text(value),
            };
            Rendered {
                stdout,
                stderr: String::new(),
                exit_code: 0,
            }
        }
        Err(error) => {
            let mut stderr = error.message;
            for step in next_steps_from_data(error.data.as_ref()) {
                stderr.push_str("\nNext step: ");
                stderr.push_str(step);
            }
            Rendered {
                stdout: String::new(),
                stderr: ensure_trailing_newline(stderr),
                exit_code: 1,
            }
        }
    }
}

fn generic_text(value: Value) -> String {
    match value {
        Value::String(s) => ensure_trailing_newline(s),
        Value::Null => String::new(),
        Value::Bool(b) => format!("{b}\n"),
        Value::Number(n) => format!("{n}\n"),
        Value::Array(_) | Value::Object(_) => {
            let pretty = serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string());
            ensure_trailing_newline(pretty)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn json_mode_emits_single_line_document_and_empty_stderr() {
        let rendered = render(Ok(json!({ "ready": true })), true);
        assert_eq!(rendered.exit_code, 0);
        assert!(rendered.stderr.is_empty());
        assert_eq!(rendered.stdout.lines().count(), 1);
        let parsed: Value = serde_json::from_str(rendered.stdout.trim()).unwrap();
        assert_eq!(parsed, json!({ "ok": true, "result": { "ready": true } }));
    }

    #[test]
    fn text_mode_renders_strings_and_pretty_objects() {
        let str_out = render(Ok(json!("hello world")), false);
        assert_eq!(str_out.stdout, "hello world\n");
        assert!(str_out.stderr.is_empty());

        let obj_out = render(Ok(json!({ "a": 1 })), false);
        assert!(obj_out.stdout.contains('\n'));
        assert_eq!(obj_out.stdout, "{\n  \"a\": 1\n}\n");
    }

    #[test]
    fn text_error_appends_next_steps_to_stderr() {
        let err = CliError::with_data(
            "not_running",
            "sorcar is not running",
            json!({ "nextSteps": ["run sorcar status"] }),
        );
        let rendered = render(Err(err), false);
        assert!(rendered.stdout.is_empty());
        assert_eq!(
            rendered.stderr,
            "sorcar is not running\nNext step: run sorcar status\n"
        );
        assert_eq!(rendered.exit_code, 1);
    }

    #[test]
    fn git_diff_text_mode_prints_raw_unified_diff() {
        let path = vec!["git".to_string(), "diff".to_string()];
        let val = json!({
            "path": "a.txt",
            "kind": "text",
            "diff": "--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-old\n+new\n",
        });

        let text_out = render_command(&path, Ok(val.clone()), false);
        assert_eq!(text_out.exit_code, 0);
        assert!(text_out.stderr.is_empty());
        assert_eq!(
            text_out.stdout,
            "--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-old\n+new\n"
        );

        let json_out = render_command(&path, Ok(val), true);
        assert_eq!(json_out.exit_code, 0);
        let parsed: Value = serde_json::from_str(json_out.stdout.trim()).unwrap();
        assert_eq!(parsed["ok"], true);
        assert_eq!(parsed["result"]["path"], "a.txt");
    }
}
