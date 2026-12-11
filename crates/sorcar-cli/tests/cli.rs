//! Integration tests for the pure `sorcar` CLI layer.

use std::cell::RefCell;

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::{Value, json};
use sorcar_cli::args::{
    CliError, FlagValue, ParsedArgs, normalize_command_positionals, parse_args,
    validate_command_and_flags,
};
use sorcar_cli::run::{Executor, run};
use sorcar_cli::spec::{COMMAND_SPECS, CommandSpec};

struct RecordingMockExecutor {
    calls: RefCell<Vec<(String, Option<String>, ParsedArgs)>>,
    outcome: Result<Value, CliError>,
}

impl RecordingMockExecutor {
    fn ok(value: Value) -> Self {
        Self {
            calls: RefCell::new(Vec::new()),
            outcome: Ok(value),
        }
    }

    fn err(error: CliError) -> Self {
        Self {
            calls: RefCell::new(Vec::new()),
            outcome: Err(error),
        }
    }

    fn call_count(&self) -> usize {
        self.calls.borrow().len()
    }
}

impl Executor for RecordingMockExecutor {
    fn execute(&self, spec: &CommandSpec, parsed: &ParsedArgs) -> Result<Value, CliError> {
        self.calls.borrow_mut().push((
            spec.path.join("."),
            spec.method.map(str::to_string),
            parsed.clone(),
        ));
        self.outcome.clone()
    }
}

fn argv(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

fn sorcar_cmd() -> Command {
    assert_cmd::cargo::cargo_bin_cmd!("sorcar")
}

#[test]
fn cli_001_help_tree_and_command_help() {
    let assert = sorcar_cmd().arg("--help").assert().success();
    let stdout = String::from_utf8_lossy(&assert.get_output().stdout);
    for group in [
        "workspace",
        "terminal",
        "chat",
        "orchestration",
        "account",
        "git",
        "status",
        "serve",
    ] {
        assert!(
            stdout.contains(group),
            "missing group {group} in:\n{stdout}"
        );
    }
    for flag in ["--json", "--help", "--version"] {
        assert!(stdout.contains(flag), "missing {flag} in:\n{stdout}");
    }

    sorcar_cmd()
        .args(["help", "terminal", "send"])
        .assert()
        .success()
        .stdout(
            predicate::str::contains("Usage: sorcar terminal send")
                .and(predicate::str::contains("--terminal"))
                .and(predicate::str::contains("--text"))
                .and(predicate::str::contains("--enter")),
        );

    sorcar_cmd().args(["help", "nope"]).assert().code(1);

    sorcar_cmd().arg("workspace").assert().success().stdout(
        predicate::str::contains("Usage: sorcar workspace <command>")
            .and(predicate::str::contains("create"))
            .and(predicate::str::contains("list"))
            .and(predicate::str::contains("show"))
            .and(predicate::str::contains("rm")),
    );
}

#[test]
fn cli_001_orchestration_subcommands_help_and_methods() {
    let expected = [
        "run-create",
        "task-create",
        "task-list",
        "task-update",
        "worker-start",
        "worker-list",
        "send",
        "ask",
        "reply",
        "check",
        "inbox",
        "review",
        "accept",
        "reject",
    ];
    for sub in expected {
        let mock = RecordingMockExecutor::ok(json!({}));
        let out = run(argv(&["orchestration", sub, "--help"]), &mock);
        assert_eq!(out.exit_code, 0, "help failed for orchestration {sub}");
        assert!(out.stdout.contains(&format!("sorcar orchestration {sub}")));
        assert_eq!(mock.call_count(), 0);
    }

    for spec in COMMAND_SPECS {
        if spec.path == ["serve"] {
            assert_eq!(spec.method, None);
        } else if spec.path == ["status"] {
            assert_eq!(spec.method, Some("status.get"));
        } else {
            assert_eq!(spec.method, Some(spec.path.join(".").as_str()));
        }
    }
}

#[test]
fn cli_002_version_flags() {
    let expected = env!("CARGO_PKG_VERSION");
    for flag in ["--version", "-v"] {
        sorcar_cmd()
            .arg(flag)
            .assert()
            .success()
            .stdout(predicate::str::contains(expected))
            .stderr(predicate::str::is_empty());

        let mock = RecordingMockExecutor::ok(json!({}));
        let out = run(argv(&[flag]), &mock);
        assert_eq!(out.exit_code, 0);
        assert_eq!(out.stdout.trim(), expected);
        assert_eq!(mock.call_count(), 0);
    }
}

#[test]
fn cli_003_unknown_command_and_flag_suggestions_skip_executor() {
    let mock = RecordingMockExecutor::ok(json!({}));
    let bad_cmd = run(argv(&["workspce", "list"]), &mock);
    assert_eq!(bad_cmd.exit_code, 1);
    assert!(bad_cmd.stdout.is_empty());
    assert!(bad_cmd.stderr.contains("Unknown command: workspce list"));
    assert!(
        bad_cmd
            .stderr
            .contains("Next step: Did you mean: sorcar workspace list")
    );
    assert_eq!(mock.call_count(), 0);

    let bad_cmd_json = run(argv(&["workspce", "list", "--json"]), &mock);
    assert_eq!(bad_cmd_json.exit_code, 1);
    assert!(bad_cmd_json.stderr.is_empty());
    let parsed: Value = serde_json::from_str(bad_cmd_json.stdout.trim()).unwrap();
    assert_eq!(parsed["ok"], false);
    assert_eq!(parsed["error"]["code"], "invalid_argument");
    assert_eq!(parsed["error"]["message"], "Unknown command: workspce list");
    assert_eq!(
        parsed["error"]["data"]["nextSteps"],
        json!(["Did you mean: sorcar workspace list"])
    );
    assert_eq!(mock.call_count(), 0);

    let bad_flag = run(argv(&["workspace", "list", "--bogus"]), &mock);
    assert_eq!(bad_flag.exit_code, 1);
    assert!(
        bad_flag
            .stderr
            .contains("Unknown flag --bogus for command: workspace list")
    );
    assert_eq!(mock.call_count(), 0);

    let bad_flag_json = run(argv(&["workspace", "list", "--bogus", "--json"]), &mock);
    let parsed_flag: Value = serde_json::from_str(bad_flag_json.stdout.trim()).unwrap();
    assert_eq!(
        parsed_flag["error"]["message"],
        "Unknown flag --bogus for command: workspace list"
    );
    assert_eq!(
        parsed_flag["error"]["data"]["validFlags"],
        json!(["help", "json", "project"])
    );
    assert_eq!(mock.call_count(), 0);

    sorcar_cmd()
        .args(["workspce", "list"])
        .assert()
        .code(1)
        .stderr(
            predicate::str::contains("Unknown command: workspce list").and(
                predicate::str::contains("Did you mean: sorcar workspace list"),
            ),
        );
}

#[test]
fn cli_004_flag_parsing_rules() {
    // 1. Last wins for global switches: `--json --json=false`
    let mock = RecordingMockExecutor::ok(json!({ "ready": true }));
    let off = run(argv(&["status", "--json", "--json=false"]), &mock);
    assert_eq!(off.exit_code, 0);
    assert!(off.stdout.contains("{\n  \"ready\": true\n}"));
    assert_eq!(mock.call_count(), 1);
    assert!(!mock.calls.borrow()[0].2.flags.contains_key("json"));

    let on = run(argv(&["status", "--json=false", "--json"]), &mock);
    assert_eq!(on.exit_code, 0);
    assert_eq!(on.stdout.lines().count(), 1);
    assert!(on.stdout.starts_with("{\"ok\":true,"));

    // 2. `--text=--not-a-flag` keeps `--not-a-flag`
    let mock_send = RecordingMockExecutor::ok(json!({ "accepted": true }));
    let dash_val = run(
        argv(&["terminal", "send", "--text=--not-a-flag"]),
        &mock_send,
    );
    assert_eq!(dash_val.exit_code, 0);
    assert_eq!(
        mock_send.calls.borrow()[0].2.flags.get("text"),
        Some(&FlagValue::Str("--not-a-flag".to_string()))
    );
    assert_eq!(
        mock_send.calls.borrow()[0].1.as_deref(),
        Some("terminal.send")
    );

    // 3. `terminal send --enter=true` rejected
    let mock_never = RecordingMockExecutor::ok(json!({}));
    let enter_val = run(
        argv(&["terminal", "send", "--text", "hi", "--enter=true"]),
        &mock_never,
    );
    assert_eq!(enter_val.exit_code, 1);
    assert!(enter_val.stderr.contains("--enter does not take a value."));
    assert_eq!(mock_never.call_count(), 0);

    // 4. Both positional and flag rejected
    let custom = [CommandSpec {
        path: &["demo", "item"],
        aliases: &[],
        summary: "Demo",
        usage: "sorcar demo item <x>",
        allowed_flags: &["x"],
        boolean_flags: &[],
        value_flags: &[],
        repeatable_flags: &[],
        positional_args: &["x"],
        examples: &[],
        notes: &[],
        hidden: false,
        destructive: false,
        method: None,
    }];
    let parsed = normalize_command_positionals(
        &custom,
        parse_args(&argv(&["demo", "item", "first", "--x", "second"]), &custom),
    );
    let err = validate_command_and_flags(&custom, &parsed).unwrap_err();
    assert_eq!(
        err.message,
        "Pass --x either positionally or as a flag, not both."
    );
}

#[test]
fn cli_005_empty_flag_values_rejected_before_executor() {
    let mock = RecordingMockExecutor::ok(json!({}));

    let empty_text = run(argv(&["terminal", "send", "--text", ""]), &mock);
    assert_eq!(empty_text.exit_code, 1);
    assert!(empty_text.stderr.contains("Missing value for --text"));
    assert_eq!(mock.call_count(), 0);

    let empty_to = run(
        argv(&["orchestration", "send", "--subject", "hi", "--to="]),
        &mock,
    );
    assert_eq!(empty_to.exit_code, 1);
    assert!(empty_to.stderr.contains("Missing value for --to"));
    assert_eq!(mock.call_count(), 0);
}

#[test]
fn cli_006_json_output_success_and_failure() {
    let mock_ok = RecordingMockExecutor::ok(json!({ "workspaces": [] }));
    let ok_out = run(argv(&["workspace", "list", "--json"]), &mock_ok);
    assert_eq!(ok_out.exit_code, 0);
    assert!(ok_out.stderr.is_empty());
    assert_eq!(ok_out.stdout.lines().count(), 1);
    let ok_json: Value = serde_json::from_str(ok_out.stdout.trim()).unwrap();
    assert_eq!(
        ok_json,
        json!({ "ok": true, "result": { "workspaces": [] } })
    );

    let mock_err = RecordingMockExecutor::err(CliError::with_data(
        "not_running",
        "sorcar is not running",
        json!({ "nextSteps": ["run sorcar serve"] }),
    ));
    let err_out = run(argv(&["status", "--json"]), &mock_err);
    assert_eq!(err_out.exit_code, 1);
    assert!(err_out.stderr.is_empty());
    assert_eq!(err_out.stdout.lines().count(), 1);
    let err_json: Value = serde_json::from_str(err_out.stdout.trim()).unwrap();
    assert_eq!(
        err_json,
        json!({
            "ok": false,
            "error": {
                "code": "not_running",
                "message": "sorcar is not running",
                "data": { "nextSteps": ["run sorcar serve"] }
            }
        })
    );
}

#[test]
fn cli_007_text_error_with_next_steps() {
    let mock_err = RecordingMockExecutor::err(CliError::with_data(
        "not_running",
        "sorcar is not running",
        json!({ "nextSteps": ["run sorcar status"] }),
    ));
    let out = run(argv(&["workspace", "list"]), &mock_err);
    assert_eq!(out.exit_code, 1);
    assert!(out.stdout.is_empty());
    assert_eq!(
        out.stderr,
        "sorcar is not running\nNext step: run sorcar status\n"
    );
}

#[test]
fn cli_008_exit_codes_and_status_when_not_running() {
    let mock_ok = RecordingMockExecutor::ok(json!("ok"));
    assert_eq!(run(argv(&["status"]), &mock_ok).exit_code, 0);

    let mock_err = RecordingMockExecutor::err(CliError::new("failed", "boom"));
    assert_eq!(run(argv(&["status"]), &mock_err).exit_code, 1);

    let mock_timeout = RecordingMockExecutor::err(CliError::new("timeout", "chat wait timed out"));
    assert_eq!(
        run(argv(&["chat", "wait", "--chat", "c_1"]), &mock_timeout).exit_code,
        2
    );

    // Real binary: `sorcar status` against an empty profile (no runtime running).
    let home = tempfile::tempdir().unwrap();
    sorcar_cmd()
        .env("SORCAR_HOME", home.path())
        .arg("status")
        .assert()
        .code(1)
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("sorcar is not running"));
}
