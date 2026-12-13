//! TERM-002 oracle replay: Unix shell paths recorded from Orca.

use serde_json::Value;
use sorcar_terminal::shell::{ShellEnvironment, ShellPlatform, resolve_shell};
use std::path::Path;

const CASES: &str = include_str!("../../../../parity/TERM-002/cases.jsonl");

#[test]
fn term_002_oracle_replay_resolves_unix_shell_paths() {
    let mut mismatches = Vec::new();
    let mut count = 0;
    for line in CASES.lines().filter(|line| !line.trim().is_empty()) {
        let case: Value = serde_json::from_str(line).unwrap();
        let input = &case["args"][0];
        let env = input["env"].as_object().unwrap();
        let process_shell = input.get("processShell").and_then(Value::as_str);
        let lookup = |key: &str| {
            env.get(key)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| {
                    (key == "SHELL")
                        .then_some(process_shell)
                        .flatten()
                        .map(str::to_owned)
                })
        };
        let exists = |path: &Path| path == Path::new("/bin/zsh");
        let setting = input
            .get("shellOverride")
            .and_then(Value::as_str)
            .or_else(|| input.get("defaultShell").and_then(Value::as_str));
        let rust = resolve_shell(&ShellEnvironment {
            platform: ShellPlatform::Posix,
            env_var: &lookup,
            file_exists: &exists,
            settings_shell_path: setting,
            settings_args: None,
        });
        let got = rust.program.to_string_lossy().into_owned();
        let want = case["ok"].as_str().unwrap();
        if count == 0 {
            if want == got {
                mismatches.push(format!(
                    "known diff case {} now matches: {want:?}",
                    count + 1
                ));
            }
        } else if got != want {
            mismatches.push(format!(
                "case {} input={input}: orca={want:?} rust={got:?}",
                count + 1
            ));
        }
        count += 1;
    }
    assert_eq!(count, 12, "all recording cases must be replayed");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}
