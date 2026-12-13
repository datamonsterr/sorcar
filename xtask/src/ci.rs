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
    policy, rules, spawn, sql, test_discipline, typed_ids, ui, util,
};

/// One gate step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    BuildEnv,
    CiPolicy,
    Fmt,
    LintSize,
    Layering,
    Theme,
    Components,
    UiBlocking,
    RuntimeBuilder,
    Errors,
    StructSize,
    DupTypes,
    TypedIds,
    Spawn,
    Sql,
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
    TestLayout,
    Flaky,
    TestReport,
}

/// The gate, in execution order. Cheap static checks run first; the steps that build the
/// tests (`test`, `doctest`, `features`) run last.
pub(crate) const STEPS: [Step; 28] = [
    Step::BuildEnv,
    Step::CiPolicy,
    Step::Fmt,
    Step::LintSize,
    Step::Layering,
    Step::Theme,
    Step::Components,
    Step::UiBlocking,
    Step::RuntimeBuilder,
    Step::Errors,
    Step::StructSize,
    Step::DupTypes,
    Step::TypedIds,
    Step::Spawn,
    Step::Sql,
    Step::AllowAttrs,
    Step::Manifest,
    Step::DocRefs,
    Step::Rules,
    Step::TestLayout,
    Step::Flaky,
    Step::Clippy,
    Step::ClippyWindows,
    Step::Deny,
    Step::Test,
    Step::Doctest,
    Step::Features,
    Step::TestReport,
];

/// The steps of `--fast` (pre-push). `test` is limited to the changed crates.
pub(crate) const FAST_STEPS: [Step; 24] = [
    Step::BuildEnv,
    Step::CiPolicy,
    Step::Fmt,
    Step::LintSize,
    Step::Layering,
    Step::Theme,
    Step::Components,
    Step::UiBlocking,
    Step::RuntimeBuilder,
    Step::Errors,
    Step::StructSize,
    Step::DupTypes,
    Step::TypedIds,
    Step::Spawn,
    Step::Sql,
    Step::AllowAttrs,
    Step::Manifest,
    Step::DocRefs,
    Step::Rules,
    Step::TestLayout,
    Step::Flaky,
    Step::Clippy,
    Step::Test,
    Step::TestReport,
];

/// Target of the `clippy-windows` step: Windows-only code checked from a Linux host.
pub(crate) const WINDOWS_TARGET: &str = "x86_64-pc-windows-gnu";

/// Crates `clippy-windows` leaves to the Windows job: gpui's Windows backend does not
/// cross-check from Linux.
pub(crate) const WINDOWS_CROSS_EXCLUDED: [&str; 3] = ["sorcar-ui", "sorcar-ui-kit", "sorcar-app"];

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
            Step::Theme => "theme",
            Step::Components => "components",
            Step::UiBlocking => "ui-blocking",
            Step::RuntimeBuilder => "runtime-builder",
            Step::Errors => "errors",
            Step::StructSize => "struct-size",
            Step::DupTypes => "dup-types",
            Step::TypedIds => "typed-ids",
            Step::Spawn => "spawn",
            Step::Sql => "sql",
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
            Step::TestLayout => "test-layout",
            Step::Flaky => "flaky",
            Step::TestReport => "test-report",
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
    /// Draft PR gate: test only crates changed from the first parent of GitHub's merge ref.
    pub draft: bool,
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
                "--draft" => opts.draft = true,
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
                         [--draft] [--only a,b] [--skip a,b]"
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
    let outcomes = run_all(&steps, |step| run_step(root, step, opts.fast, opts.draft));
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

/// QUAL-042's Linux wall-time budget for the complete nextest suite.
const LINUX_NEXTEST_WALL_BUDGET: Duration = Duration::from_secs(120);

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

fn run_step(root: &Path, step: Step, fast: bool, draft: bool) -> Result<(), String> {
    match step {
        Step::BuildEnv => build_env::run(root),
        Step::CiPolicy => policy::run(root),
        Step::Fmt => util::cargo(root, &["fmt", "--all", "--check"]),
        Step::LintSize => lint_size::run(root),
        Step::Layering => layering::run(root),
        Step::Theme => ui::theme(root),
        Step::Components => ui::components(root),
        Step::UiBlocking => crate::ui_runtime::ui_blocking(root),
        Step::RuntimeBuilder => crate::ui_runtime::runtime_builder(root),
        Step::Errors => crate::ui_runtime::errors(root),
        Step::StructSize => crate::ui_runtime::struct_size(root),
        Step::DupTypes => dup_types::run(root),
        Step::TypedIds => typed_ids::run(root),
        Step::Spawn => spawn::run(root),
        Step::Sql => sql::run(root),
        Step::AllowAttrs => allow_attrs::run(root),
        Step::Manifest => manifest::run(root),
        Step::DocRefs => doc_refs::run(root),
        Step::Rules => rules::run(root),
        Step::Clippy => {
            if draft {
                match changed::crates_since_first_parent(root)? {
                    Some(packages) if packages.is_empty() => Ok(()),
                    Some(packages) => {
                        let mut args = vec!["clippy", "--keep-going", "--all-targets", "--locked"];
                        for package in &packages {
                            args.extend(["-p", package]);
                        }
                        args.extend(["--", "-D", "warnings"]);
                        util::cargo(root, &args)
                    }
                    None => util::cargo(root, &clippy_args(None)),
                }
            } else {
                util::cargo(root, &clippy_args(None))
            }
        }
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
            let packages = if draft {
                match changed::crates_since_first_parent(root)? {
                    Some(p) if p.is_empty() => {
                        eprintln!("test: no crate changed from the PR base; skipping");
                        return Ok(());
                    }
                    other => other,
                }
            } else if fast {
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
            let args = test_args(nextest, ci, packages.as_deref(), draft);
            let started = Instant::now();
            let result = util::cargo_test_hermetic(
                root,
                &args.iter().map(String::as_str).collect::<Vec<_>>(),
                !draft,
            );
            if nextest && ci {
                let process_wall_time = started.elapsed();
                report_failed_tests(root);
                match junit_wall_time(root) {
                    Some(junit_wall_time) => {
                        report_test_wall_time(junit_wall_time, process_wall_time);
                        if is_linux_ci()
                            && linux_wall_time_exceeded(junit_wall_time)
                            && result.is_ok()
                        {
                            return Err(format!(
                                "QUAL-042: Linux nextest JUnit wall time {:.1}s exceeded the 120s budget",
                                junit_wall_time.as_secs_f64()
                            ));
                        }
                    }
                    None if result.is_ok() => {
                        return Err(
                            "QUAL-042: nextest JUnit report has no root testsuites time".into()
                        );
                    }
                    None => {
                        append_step_summary(
                            "### Nextest wall time\n\nJUnit root `testsuites@time` was unavailable.\n\n",
                        );
                    }
                }
            }
            result
        }
        Step::Doctest => util::cargo(root, &DOCTEST_ARGS),
        Step::Features => features::run(root),
        Step::TestLayout => test_discipline::layout(root),
        Step::Flaky => test_discipline::flaky(root),
        Step::TestReport => test_discipline::report(root),
    }
}

/// Reads nextest's root suite wall time. Per-testcase `time` values are parallel elapsed times
/// and must not be summed to measure suite wall time.
pub(crate) fn junit_wall_time(root: &Path) -> Option<Duration> {
    let xml = std::fs::read_to_string(root.join(JUNIT_PATH)).ok()?;
    junit_wall_time_from_xml(&xml)
}

fn junit_wall_time_from_xml(xml: &str) -> Option<Duration> {
    let header = xml.split_once("<testsuites")?.1.split_once('>')?.0;
    let value = header.split(" time=\"").nth(1)?.split_once('"')?.0;
    let seconds = value.parse::<f64>().ok()?;
    seconds.is_finite().then_some(())?;
    Duration::try_from_secs_f64(seconds).ok()
}

/// Reports nextest's root JUnit wall time and the outer process timer for comparison.
fn report_test_wall_time(junit_wall_time: Duration, process_wall_time: Duration) {
    let seconds = junit_wall_time.as_secs_f64();
    let budget = if is_linux_ci() {
        format!(
            " (QUAL-042 budget: <120s; {})",
            if junit_wall_time < LINUX_NEXTEST_WALL_BUDGET {
                "pass"
            } else {
                "over budget"
            }
        )
    } else {
        String::new()
    };
    let process_seconds = process_wall_time.as_secs_f64();
    let md = format!(
        "### Nextest wall time\n\nJUnit root `testsuites@time`: **{seconds:.3}s**{budget}.\nMeasured outer process time: {process_seconds:.3}s. Testcase durations are not summed.\n\n"
    );
    append_step_summary(&md);
    eprintln!(
        "nextest JUnit wall time: {seconds:.3}s{budget}; outer process: {process_seconds:.3}s"
    );
}

fn is_linux_ci() -> bool {
    util::in_ci() && std::env::var("RUNNER_OS").is_ok_and(|os| os == "Linux")
}

fn linux_wall_time_exceeded(wall_time: Duration) -> bool {
    wall_time >= LINUX_NEXTEST_WALL_BUDGET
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
pub(crate) fn test_args(
    nextest: bool,
    ci: bool,
    packages: Option<&[String]>,
    unit_only: bool,
) -> Vec<String> {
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
    if unit_only {
        if nextest {
            args.extend(["--filter-expr".into(), "kind(lib) | kind(bin)".into()]);
        } else {
            args.extend(["--lib".into(), "--bins".into()]);
        }
    }
    args.extend(["--locked".into(), "--no-fail-fast".into()]);
    if nextest && ci {
        args.extend(["--profile".into(), "ci".into()]);
    }
    args
}

#[cfg(test)]
mod draft_test_args_tests {
    use super::test_args;

    #[test]
    fn qual_053_draft_nextest_selects_only_unit_test_kinds() {
        let packages = ["example".to_string()];
        let args = test_args(true, true, Some(&packages), true);
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--filter-expr", "kind(lib) | kind(bin)"])
        );
        assert!(args.contains(&"-p".into()));
        assert!(args.contains(&"example".into()));
        assert!(args.contains(&"--no-fail-fast".into()));
    }

    #[test]
    fn qual_053_draft_cargo_fallback_selects_only_unit_targets() {
        let packages = ["example".to_string()];
        let args = test_args(false, false, Some(&packages), true);
        assert!(args.contains(&"--lib".into()));
        assert!(args.contains(&"--bins".into()));
        assert!(!args.contains(&"--test".into()));
    }

    #[test]
    fn qual_053_regular_and_pre_push_tests_keep_full_target_selection() {
        let packages = ["example".to_string()];
        let nextest = test_args(true, true, Some(&packages), false);
        assert!(!nextest.iter().any(|arg| arg == "--filter-expr"));
        let cargo = test_args(false, false, Some(&packages), false);
        assert!(!cargo.iter().any(|arg| arg == "--lib" || arg == "--bins"));
    }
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
mod tests;
