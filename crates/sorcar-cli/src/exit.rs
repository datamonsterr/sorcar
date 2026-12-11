//! Process exit code mapping for command outcomes.

use serde_json::Value;

use crate::args::CliError;

/// Returns the exit code for a command error (`2` for `chat wait` timeout, `1` otherwise).
pub fn error_exit_code(command_path: &[String], error: &CliError) -> i32 {
    if command_path.len() == 2
        && command_path[0] == "chat"
        && command_path[1] == "wait"
        && error.code == "timeout"
    {
        2
    } else {
        1
    }
}

/// Returns the exit code for a command execution outcome.
pub fn exit_code(command_path: &[String], outcome: &Result<Value, CliError>) -> i32 {
    match outcome {
        Ok(_) => 0,
        Err(err) => error_exit_code(command_path, err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exit_codes_for_success_failure_and_chat_wait_timeout() {
        let chat_wait = vec!["chat".to_string(), "wait".to_string()];
        assert_eq!(exit_code(&chat_wait, &Ok(json!({}))), 0);
        assert_eq!(
            exit_code(&chat_wait, &Err(CliError::new("timeout", "timed out"))),
            2
        );
        assert_eq!(
            exit_code(&chat_wait, &Err(CliError::new("other", "failed"))),
            1
        );

        let term_wait = vec!["terminal".to_string(), "wait".to_string()];
        assert_eq!(
            exit_code(&term_wait, &Err(CliError::new("timeout", "timed out"))),
            1
        );
    }
}
