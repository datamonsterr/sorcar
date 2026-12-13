use super::*;

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn names(steps: &[Step]) -> Vec<&'static str> {
    steps.iter().map(|s| s.name()).collect()
}

#[test]
fn steps_run_in_the_documented_order() {
    assert_eq!(
        names(&STEPS),
        [
            "build-env",
            "ci-policy",
            "fmt",
            "lint-size",
            "layering",
            "theme",
            "components",
            "ui-blocking",
            "runtime-builder",
            "errors",
            "struct-size",
            "dup-types",
            "typed-ids",
            "spawn",
            "sql",
            "allow-attrs",
            "manifest",
            "doc-refs",
            "rules",
            "test-layout",
            "flaky",
            "clippy",
            "clippy-windows",
            "deny",
            "test",
            "doctest",
            "features",
            "test-report",
        ]
    );
}

#[test]
fn qual_042_linux_nextest_wall_time_must_stay_under_120_seconds() {
    assert!(!linux_wall_time_exceeded(Duration::from_secs(119)));
    assert!(linux_wall_time_exceeded(Duration::from_secs(120)));
}

#[test]
fn qual_042_uses_junit_root_time_not_summed_testcase_times() {
    let xml = r#"<testsuites name="nextest-run" tests="2" time="0.636">
      <testsuite name="one" tests="2">
        <testcase name="a" time="80.0"/>
        <testcase name="b" time="70.0"/>
      </testsuite>
    </testsuites>"#;
    assert_eq!(
        junit_wall_time_from_xml(xml),
        Some(Duration::from_millis(636))
    );
    assert_eq!(junit_wall_time_from_xml("<testsuites tests=\"1\"/>"), None);
}

#[test]
fn qual_032_readme_lists_gate_steps() {
    let readme_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("README.md");
    let text = std::fs::read_to_string(&readme_path).unwrap();
    let (_, rest) = text.split_once("<!-- gate-steps -->").unwrap();
    let (block, _) = rest.split_once("<!-- /gate-steps -->").unwrap();
    let listed: Vec<&str> = block
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(listed, names(&STEPS));
}

#[test]
fn qual_043_doctests_run_after_the_tests() {
    let pos = |s| STEPS.iter().position(|x| *x == s).unwrap();
    assert_eq!(pos(Step::Doctest), pos(Step::Test) + 1);
}

#[test]
fn qual_051_only_and_skip_select_steps_in_gate_order() {
    let opts = Options::parse(&args(&["--only", "test,fmt", "--only", "deny"])).unwrap();
    assert_eq!(names(&opts.selected()), ["fmt", "deny", "test"]);
    let opts = Options::parse(&args(&["--skip", "test,doctest,features"])).unwrap();
    assert_eq!(opts.selected().len(), STEPS.len() - 3);
    assert!(Options::parse(&args(&["--only", "nope"])).is_err());
    assert!(Options::parse(&args(&["--only"])).is_err());
    assert!(Options::parse(&args(&["--bogus"])).is_err());
}

#[test]
fn qual_051_fast_is_the_pre_push_subset() {
    let opts = Options::parse(&args(&["--fast", "--list"])).unwrap();
    assert!(opts.list);
    assert_eq!(
        names(&opts.selected()),
        [
            "build-env",
            "ci-policy",
            "fmt",
            "lint-size",
            "layering",
            "theme",
            "components",
            "ui-blocking",
            "runtime-builder",
            "errors",
            "struct-size",
            "dup-types",
            "typed-ids",
            "spawn",
            "sql",
            "allow-attrs",
            "manifest",
            "doc-refs",
            "rules",
            "test-layout",
            "flaky",
            "clippy",
            "test",
            "test-report",
        ]
    );
}

#[test]
fn qual_051_deny_hides_the_inclusion_graph() {
    assert_eq!(DENY_ARGS, ["deny", "check", "--hide-inclusion-graph"]);
}

#[test]
fn qual_054_windows_clippy_covers_the_headless_crates() {
    let a = clippy_args(Some(WINDOWS_TARGET));
    let joined = a.join(" ");
    assert!(
        joined.starts_with(
            "clippy --workspace --keep-going --exclude sorcar-ui --exclude sorcar-ui-kit --exclude sorcar-app"
        )
    );
    assert!(joined.contains("--target x86_64-pc-windows-gnu"));
    assert!(joined.ends_with("-- -D warnings"));
    assert!(!clippy_args(None).contains(&"--target"));
}

#[test]
fn qual_040_ci_uses_the_ci_nextest_profile() {
    assert_eq!(
        test_args(true, true, None, false).join(" "),
        "nextest run --workspace --locked --no-fail-fast --profile ci"
    );
    assert_eq!(
        test_args(true, false, Some(&["xtask".to_string()]), false).join(" "),
        "nextest run -p xtask --locked --no-fail-fast"
    );
    assert_eq!(
        test_args(false, true, None, false).join(" "),
        "test --workspace --locked --no-fail-fast"
    );
}

fn step_result(fail: &[Step]) -> impl FnMut(Step) -> Result<(), String> {
    let fail = fail.to_vec();
    move |s| {
        if fail.contains(&s) {
            Err(format!("{} broke", s.name()))
        } else {
            Ok(())
        }
    }
}

#[test]
fn qual_055_every_step_runs_after_a_failure() {
    let mut ran = Vec::new();
    let mut fail = step_result(&[Step::Fmt, Step::Test]);
    let outcomes = run_all(&STEPS, |s| {
        ran.push(s);
        fail(s)
    });
    assert_eq!(ran, STEPS);
    assert_eq!(failed_steps(&outcomes), ["fmt", "test"]);
}

#[test]
fn qual_055_fast_also_runs_every_step() {
    let steps = Options::parse(&args(&["--fast"])).unwrap().selected();
    let outcomes = run_all(&steps, step_result(&[Step::BuildEnv]));
    assert_eq!(outcomes.len(), FAST_STEPS.len());
    assert_eq!(failed_steps(&outcomes), ["build-env"]);
}

#[test]
fn qual_055_summary_lists_every_failed_step() {
    let outcomes = run_all(
        &[Step::Fmt, Step::Clippy, Step::Deny],
        step_result(&[Step::Fmt, Step::Deny]),
    );
    let text = summary(&outcomes);
    assert!(text.contains("FAIL  fmt"), "{text}");
    assert!(text.contains("fmt broke"), "{text}");
    assert!(text.contains("ok    clippy"), "{text}");
    assert!(
        text.ends_with("gate failed: 2 of 3 steps failed: fmt, deny\n"),
        "{text}"
    );
    let passed = summary(&run_all(&[Step::Fmt], step_result(&[])));
    assert!(passed.ends_with("gate passed\n"), "{passed}");
}

#[test]
fn qual_055_tests_and_doctests_do_not_fail_fast() {
    assert!(test_args(true, false, None, false).contains(&"--no-fail-fast".to_string()));
    assert!(test_args(false, false, None, false).contains(&"--no-fail-fast".to_string()));
    assert!(DOCTEST_ARGS.contains(&"--no-fail-fast"));
    assert!(clippy_args(None).contains(&"--keep-going"));
}

#[test]
fn qual_055_junit_failures_lists_failed_and_errored_tests_only() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="nextest-run" tests="5" failures="1" errors="1">
  <testsuite name="sorcar-core" tests="2">
<testcase name="store::tests::ok" classname="sorcar-core" time="0.01"/>
<testcase name="store::tests::ws_&lt;010&gt;" classname="sorcar-core" time="0.01">
  <failure type="test failure">assertion failed</failure>
  <system-out>out</system-out>
</testcase>
  </testsuite>
  <testsuite name="sorcar-cli::terminal_e2e" tests="3">
<testcase name="cli_012" classname="sorcar-cli::terminal_e2e" time="15.6">
  <error type="timeout"/>
</testcase>
<testcase name="flaky_passed" classname="sorcar-cli::terminal_e2e" time="1.0">
  <flakyFailure type="test failure">first try</flakyFailure>
</testcase>
<testcase name="plain" classname="sorcar-cli::terminal_e2e" time="1.0">
  <system-out>failure text in output</system-out>
</testcase>
  </testsuite>
</testsuites>"#;
    assert_eq!(
        junit_failures(xml),
        [
            "sorcar-core store::tests::ws_<010>",
            "sorcar-cli::terminal_e2e cli_012"
        ]
    );
    assert!(junit_failures("").is_empty());
}

#[test]
fn installed_tool_is_used() {
    assert_eq!(tool_policy("cargo-deny", true, false), Ok(true));
    assert_eq!(tool_policy("cargo-deny", true, true), Ok(true));
}

#[test]
fn missing_tool_is_skipped_locally() {
    assert_eq!(tool_policy("cargo-deny", false, false), Ok(false));
}

#[test]
fn missing_tool_fails_in_ci() {
    assert!(tool_policy("cargo-nextest", false, true).is_err());
}
