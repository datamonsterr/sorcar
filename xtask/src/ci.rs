//! `cargo xtask ci`: every repository rule, in order. Every step runs even after one fails,
//! and the gate ends with a summary of all failed steps (ADR-0004 item 5: one round reports
//! every failure). In GitHub Actions the summary and the failing tests also go to the job
//! summary (`$GITHUB_STEP_SUMMARY`).
//!
//! Options (also used by the CI jobs, see `.github/workflows/ci.yml`):
//! - `--only a,b` runs only the named steps, `--skip a,b` drops them; both may repeat.
//! - `--list` prints the selected steps and runs nothing.
//! - `--fast` is the pre-push gate: the cheap static steps, clippy, and the tests of the crates
//!   changed since the merge base with `origin/main`. CI runs the full gate.

use std::io::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::{
    allow_attrs, build_env, changed, doc_refs, dup_types, features, layering, lint_size, manifest,
    policy, rules, spawn, util,
};

/// One gate step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    BuildEnv,
    CiPolicy,
    Fmt,
    LintSize,
    Layering,
    DupTypes,
    Spawn,
    AllowAttrs,
    Manifest,
    DocRefs,
    Rules,
    Clippy,
    ClippyWindows,
    Deny,
    Test,
    Doctest,
    Features,
}

/// The gate, in execution order. Cheap static checks run first; the steps that build the
/// tests (`test`, `doctest`, `features`) run last.
pub(crate) const STEPS: [Step; 17] = [
    Step::BuildEnv,
    Step::CiPolicy,
    Step::Fmt,
    Step::LintSize,
    Step::Layering,
    Step::DupTypes,
    Step::Spawn,
    Step::AllowAttrs,
    Step::Manifest,
    Step::DocRefs,
    Step::Rules,
    Step::Clippy,
    Step::ClippyWindows,
    Step::Deny,
    Step::Test,
    Step::Doctest,
    Step::Features,
];

/// The steps of `--fast` (pre-push). `test` is limited to the changed crates.
pub(crate) const FAST_STEPS: [Step; 13] = [
    Step::BuildEnv,
    Step::CiPolicy,
    Step::Fmt,
    Step::LintSize,
    Step::Layering,
    Step::DupTypes,
    Step::Spawn,
    Step::AllowAttrs,
    Step::Manifest,
    Step::DocRefs,
    Step::Rules,
    Step::Clippy,
    Step::Test,
];

/// Target of the `clippy-windows` step: Windows-only code checked from a Linux host.
pub(crate) const WINDOWS_TARGET: &str = "x86_64-pc-windows-gnu";

/// Crates `clippy-windows` leaves to the Windows job: gpui's Windows backend does not
/// cross-check from Linux.
pub(crate) const WINDOWS_CROSS_EXCLUDED: [&str; 2] = ["sorcar-ui", "sorcar-app"];

/// `cargo deny` arguments. The inclusion graph of every duplicate is thousands of log lines.
pub(crate) const DENY_ARGS: [&str; 3] = ["deny", "check", "--hide-inclusion-graph"];

impl Step {
    /// Short name, as printed and as accepted by `--only` and `--skip`.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Step::BuildEnv => "build-env",
            Step::CiPolicy => "ci-policy",
            Step::Fmt => "fmt",
            Step::LintSize => "lint-size",
            Step::Layering => "layering",
            Step::DupTypes => "dup-types",
            Step::Spawn => "spawn",
            Step::AllowAttrs => "allow-attrs",
            Step::Manifest => "manifest",
            Step::DocRefs => "doc-refs",
            Step::Rules => "rules",
            Step::Clippy => "clippy",
            Step::ClippyWindows => "clippy-windows",
            Step::Deny => "deny",
            Step::Test => "test",
            Step::Doctest => "doctest",
            Step::Features => "features",
        }
    }

    /// The step called `name`.
    pub(crate) fn parse(name: &str) -> Result<Step, String> {
        STEPS.into_iter().find(|s| s.name() == name).ok_or_else(|| {
            let all: Vec<&str> = STEPS.iter().map(|s| s.name()).collect();
            format!("unknown step `{name}`; steps: {}", all.join(", "))
        })
    }
}

/// Parsed `cargo xtask ci` options.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Options {
    /// `--only`: when set, only these steps run.
    pub only: Option<Vec<Step>>,
    /// `--skip`: these steps never run.
    pub skip: Vec<Step>,
    /// `--list`: print the selection and run nothing.
    pub list: bool,
    /// `--fast`: the pre-push subset.
    pub fast: bool,
}

impl Options {
    /// Parses the arguments after `ci`.
    pub(crate) fn parse(args: &[String]) -> Result<Options, String> {
        let mut opts = Options::default();
        let mut it = args.iter();
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--list" => opts.list = true,
                "--fast" => opts.fast = true,
                "--only" | "--skip" => {
                    let value = it
                        .next()
                        .ok_or_else(|| format!("{arg} needs a comma-separated step list"))?;
                    let steps = parse_steps(value)?;
                    if arg == "--only" {
                        opts.only.get_or_insert_with(Vec::new).extend(steps);
                    } else {
                        opts.skip.extend(steps);
                    }
                }
                other => {
                    return Err(format!(
                        "unknown option `{other}`; usage: cargo xtask ci [--fast] [--list] \
                         [--only a,b] [--skip a,b]"
                    ));
                }
            }
        }
        Ok(opts)
    }

    /// The steps to run, in gate order.
    pub(crate) fn selected(&self) -> Vec<Step> {
        let base: &[Step] = if self.fast { &FAST_STEPS } else { &STEPS };
        base.iter()
            .copied()
            .filter(|s| self.only.as_ref().is_none_or(|only| only.contains(s)))
            .filter(|s| !self.skip.contains(s))
            .collect()
    }
}

/// Parses `a,b,c` into steps.
pub(crate) fn parse_steps(list: &str) -> Result<Vec<Step>, String> {
    list.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(Step::parse)
        .collect()
}

/// What one step did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// The step.
    pub step: Step,
    /// `Err` with the reason when the step failed.
    pub result: Result<(), String>,
    /// Wall time of the step.
    pub duration: Duration,
}

/// Runs every step with `run_one`, including those after a failure.
pub(crate) fn run_all(
    steps: &[Step],
    mut run_one: impl FnMut(Step) -> Result<(), String>,
) -> Vec<Outcome> {
    steps
        .iter()
        .enumerate()
        .map(|(i, &step)| {
            eprintln!("==> [{}/{}] {}", i + 1, steps.len(), step.name());
            let start = Instant::now();
            let result = run_one(step);
            if let Err(e) = &result {
                eprintln!("==> step `{}` failed: {e}", step.name());
            }
            Outcome {
                step,
                result,
                duration: start.elapsed(),
            }
        })
        .collect()
}

/// The end-of-gate summary: one line per step, then the verdict.
pub(crate) fn summary(outcomes: &[Outcome]) -> String {
    let mut out = String::from("gate summary:\n");
    for o in outcomes {
        let secs = o.duration.as_secs_f64();
        match &o.result {
            Ok(()) => out.push_str(&format!("  ok    {:<15}{secs:>8.1}s\n", o.step.name())),
            Err(e) => out.push_str(&format!("  FAIL  {:<15}{secs:>8.1}s  {e}\n", o.step.name())),
        }
    }
    let failed = failed_steps(outcomes);
    if failed.is_empty() {
        out.push_str("gate passed\n");
    } else {
        out.push_str(&format!(
            "gate failed: {} of {} steps failed: {}\n",
            failed.len(),
            outcomes.len(),
            failed.join(", ")
        ));
    }
    out
}

fn failed_steps(outcomes: &[Outcome]) -> Vec<&'static str> {
    outcomes
        .iter()
        .filter(|o| o.result.is_err())
        .map(|o| o.step.name())
        .collect()
}

/// Runs the selected steps, all of them, and fails at the end if any failed.
pub(crate) fn run(root: &Path, args: &[String]) -> Result<(), String> {
    let opts = Options::parse(args)?;
    let steps = opts.selected();
    if opts.list {
        for step in &steps {
            println!("{}", step.name());
        }
        return Ok(());
    }
    let outcomes = run_all(&steps, |step| run_step(root, step, opts.fast));
    let text = summary(&outcomes);
    eprint!("{text}");
    append_step_summary(&format!("### cargo xtask ci\n\n```\n{text}```\n"));
    let failed = failed_steps(&outcomes);
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("gate steps failed: {}", failed.join(", ")))
    }
}

/// Appends markdown to the GitHub Actions job summary, when there is one.
fn append_step_summary(markdown: &str) {
    let Some(path) = std::env::var_os("GITHUB_STEP_SUMMARY") else {
        return;
    };
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| f.write_all(markdown.as_bytes()));
    if let Err(e) = written {
        eprintln!("warning: cannot write the job summary: {e}");
    }
}

/// Where the `ci` nextest profile writes its JUnit report.
pub(crate) const JUNIT_PATH: &str = "target/nextest/ci/junit.xml";

/// The failed test cases of a nextest JUnit report, as `binary test`. Flaky tests that passed
/// on a retry (`<flakyFailure>`) are not failures.
pub(crate) fn junit_failures(xml: &str) -> Vec<String> {
    let mut failures = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<testcase") {
        rest = &rest[start..];
        let head_end = rest.find('>').unwrap_or(rest.len());
        let head = &rest[..head_end];
        let (body, next) = if head.ends_with('/') {
            ("", head_end)
        } else {
            let end = rest.find("</testcase>").unwrap_or(rest.len());
            (&rest[head_end..end], end)
        };
        let failed = ["<failure", "<error"].iter().any(|tag| {
            body.match_indices(tag)
                .any(|(i, _)| matches!(body[i + tag.len()..].chars().next(), Some(' ' | '>' | '/')))
        });
        if failed {
            let attr = |name: &str| {
                let key = format!(" {name}=\"");
                head.find(&key)
                    .map(|i| &head[i + key.len()..])
                    .and_then(|v| v.find('"').map(|j| unescape(&v[..j])))
                    .unwrap_or_default()
            };
            failures.push(
                format!("{} {}", attr("classname"), attr("name"))
                    .trim()
                    .to_string(),
            );
        }
        rest = &rest[next.max(1)..];
    }
    failures
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Lists the failing tests of the CI JUnit report in the job summary.
fn report_failed_tests(root: &Path) {
    let Ok(xml) = std::fs::read_to_string(root.join(JUNIT_PATH)) else {
        return;
    };
    let failures = junit_failures(&xml);
    if failures.is_empty() {
        return;
    }
    let mut md = format!("### {} failing tests\n\n", failures.len());
    for f in &failures {
        md.push_str(&format!("- `{f}`\n"));
    }
    append_step_summary(&md);
}

fn run_step(root: &Path, step: Step, fast: bool) -> Result<(), String> {
    match step {
        Step::BuildEnv => build_env::run(root),
        Step::CiPolicy => policy::run(root),
        Step::Fmt => util::cargo(root, &["fmt", "--all", "--check"]),
        Step::LintSize => lint_size::run(root),
        Step::Layering => layering::run(root),
        Step::DupTypes => dup_types::run(root),
        Step::Spawn => spawn::run(root),
        Step::AllowAttrs => allow_attrs::run(root),
        Step::Manifest => manifest::run(root),
        Step::DocRefs => doc_refs::run(root),
        Step::Rules => rules::run(root),
        Step::Clippy => util::cargo(root, &clippy_args(None)),
        Step::ClippyWindows => {
            let available = util::rust_target_installed(WINDOWS_TARGET)
                && (cfg!(windows) || util::on_path("x86_64-w64-mingw32-gcc"));
            match tool_policy(
                &format!("{WINDOWS_TARGET} target"),
                available,
                util::in_ci(),
            )? {
                true => util::cargo(root, &clippy_args(Some(WINDOWS_TARGET))),
                false => Ok(()),
            }
        }
        Step::Deny => match tool_policy("cargo-deny", util::cargo_has("deny"), util::in_ci())? {
            true => util::cargo(root, &DENY_ARGS),
            false => Ok(()),
        },
        Step::Test => {
            let packages = if fast {
                match changed::crates(root)? {
                    Some(p) if p.is_empty() => {
                        eprintln!("test: no crate changed since the merge base; skipping");
                        return Ok(());
                    }
                    other => other,
                }
            } else {
                None
            };
            let nextest = tool_policy("cargo-nextest", util::cargo_has("nextest"), util::in_ci())?;
            let ci = util::in_ci();
            let args = test_args(nextest, ci, packages.as_deref());
            let result = util::cargo(root, &args.iter().map(String::as_str).collect::<Vec<_>>());
            if nextest && ci {
                report_failed_tests(root);
            }
            result
        }
        Step::Doctest => util::cargo(root, &DOCTEST_ARGS),
        Step::Features => features::run(root),
    }
}

/// `cargo test --doc` arguments; every doctest runs even after one fails.
pub(crate) const DOCTEST_ARGS: [&str; 5] =
    ["test", "--doc", "--workspace", "--locked", "--no-fail-fast"];

/// `cargo clippy` arguments, for the host or for a cross `target`. `--keep-going` checks
/// every crate it can even after one has errors.
pub(crate) fn clippy_args(target: Option<&str>) -> Vec<&str> {
    let mut args = vec!["clippy", "--workspace", "--keep-going"];
    if let Some(target) = target {
        for krate in WINDOWS_CROSS_EXCLUDED {
            args.extend(["--exclude", krate]);
        }
        args.extend(["--target", target]);
    }
    args.extend(["--all-targets", "--locked", "--", "-D", "warnings"]);
    args
}

/// The test command, which runs every test even after one fails (`--no-fail-fast`).
/// `packages` limits it to those crates (`--fast`); CI uses the `ci` nextest profile
/// (JUnit report).
pub(crate) fn test_args(nextest: bool, ci: bool, packages: Option<&[String]>) -> Vec<String> {
    let mut args: Vec<String> = if nextest {
        vec!["nextest".into(), "run".into()]
    } else {
        vec!["test".into()]
    };
    match packages {
        Some(packages) => {
            for p in packages {
                args.extend(["-p".into(), p.clone()]);
            }
        }
        None => args.push("--workspace".into()),
    }
    args.extend(["--locked".into(), "--no-fail-fast".into()]);
    if nextest && ci {
        args.extend(["--profile".into(), "ci".into()]);
    }
    args
}

/// Decides whether to use an optional tool. Missing locally: warn and fall back.
/// Missing in CI: fail, because CI must run the full gate.
fn tool_policy(tool: &str, installed: bool, ci: bool) -> Result<bool, String> {
    match (installed, ci) {
        (true, _) => Ok(true),
        (false, true) => Err(format!("{tool} is required in CI but is not installed")),
        (false, false) => {
            eprintln!(
                "warning: {tool} is not installed; {}. Install it to run the full gate.",
                if tool == "cargo-nextest" {
                    "falling back to `cargo test`"
                } else {
                    "skipping"
                }
            );
            Ok(false)
        }
    }
}

#[cfg(test)]
mod tests {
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
                "dup-types",
                "spawn",
                "allow-attrs",
                "manifest",
                "doc-refs",
                "rules",
                "clippy",
                "clippy-windows",
                "deny",
                "test",
                "doctest",
                "features",
            ]
        );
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
                "dup-types",
                "spawn",
                "allow-attrs",
                "manifest",
                "doc-refs",
                "rules",
                "clippy",
                "test"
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
        assert!(joined.starts_with(
            "clippy --workspace --keep-going --exclude sorcar-ui --exclude sorcar-app"
        ));
        assert!(joined.contains("--target x86_64-pc-windows-gnu"));
        assert!(joined.ends_with("-- -D warnings"));
        assert!(!clippy_args(None).contains(&"--target"));
    }

    #[test]
    fn qual_040_ci_uses_the_ci_nextest_profile() {
        assert_eq!(
            test_args(true, true, None).join(" "),
            "nextest run --workspace --locked --no-fail-fast --profile ci"
        );
        assert_eq!(
            test_args(true, false, Some(&["xtask".to_string()])).join(" "),
            "nextest run -p xtask --locked --no-fail-fast"
        );
        assert_eq!(
            test_args(false, true, None).join(" "),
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
        assert!(test_args(true, false, None).contains(&"--no-fail-fast".to_string()));
        assert!(test_args(false, false, None).contains(&"--no-fail-fast".to_string()));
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
}
