//! Rules for the gate workflow `ci.yml` (QUAL-040, 051, 052, 053, 054, 055, 056).

use std::collections::BTreeSet;

use serde_norway::Value;

use super::workflow::{has_trigger, jobs, parse, steps, strings, triggers};
use super::{Report, Violation};
use crate::ci::{Options, STEPS, Step};

/// Steps the `lint` job must run: fmt, clippy (host and Windows), deny and the static checks.
pub(super) const LINT_STEPS: [Step; 14] = [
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
];

/// The aggregate job branch protection requires.
pub(super) const CI_OK: &str = "ci-ok";

/// The job that decides whether a pull request touches more than prose (output `code`).
pub(super) const CHANGES: &str = "changes";

/// Files of a docs-only pull request, as the `grep -E` pattern of the `changes` job: the paths
/// the other pull-request workflows ignore (`workflow::PR_PATHS_IGNORE`).
pub(super) const DOCS_ONLY_PATTERN: &str = r"^(docs/adr/.*|features/[^/]*\.md|[^/]*\.md)$";

/// The condition a build job needs so a docs-only pull request skips it.
pub(super) const CODE_CHANGED: &str = "needs.changes.outputs.code == 'true'";

/// Every OS a job runs on (`runs-on`, expanded through `matrix.os`).
fn oses(job: &Value) -> Vec<String> {
    let runs_on = job.get("runs-on").and_then(Value::as_str).unwrap_or("");
    if !runs_on.contains("matrix.") {
        return vec![runs_on.to_string()];
    }
    let matrix = job.get("strategy").and_then(|s| s.get("matrix"));
    let mut out = strings(matrix.and_then(|m| m.get("os")));
    if let Some(Value::Sequence(include)) = matrix.and_then(|m| m.get("include")) {
        out.extend(
            include
                .iter()
                .filter_map(|i| i.get("os")?.as_str().map(str::to_string)),
        );
    }
    out
}

fn run_text(job: &Value) -> String {
    steps(job)
        .into_iter()
        .filter_map(|s| s.get("run").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Gate steps a job runs through `cargo xtask ci ...`.
fn gate_steps(job: &Value) -> Result<Vec<Step>, String> {
    let mut out = Vec::new();
    for line in run_text(job).lines() {
        let Some((_, rest)) = line.split_once("cargo xtask ci") else {
            continue;
        };
        if rest.starts_with(|c: char| !c.is_whitespace()) {
            continue; // `cargo xtask ci-policy` and the like
        }
        let args: Vec<String> = rest
            .split_whitespace()
            .map(|a| a.trim_matches(|c| c == '"' || c == '\'').to_string())
            .collect();
        out.extend(Options::parse(&args)?.selected());
    }
    Ok(out)
}

fn with<'a>(step: &'a Value, key: &str) -> Option<&'a Value> {
    step.get("with").and_then(|w| w.get(key))
}

fn uses(step: &Value) -> &str {
    step.get("uses").and_then(Value::as_str).unwrap_or("")
}

fn truthy(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Bool(true))) || v.and_then(Value::as_str) == Some("true")
}

/// Checks `ci.yml`.
#[expect(
    clippy::too_many_lines,
    reason = "QUAL-010: existing long function; split it when it next changes"
)]
pub(super) fn check(file: &str, text: &str) -> Result<Vec<Violation>, String> {
    let doc = parse(file, text)?;
    let mut r = Report::new(file, text);
    let all = jobs(&doc);
    let mut covered: BTreeSet<&'static str> = BTreeSet::new();
    let mut tested_oses: Vec<String> = Vec::new();
    let workflow_sccache = doc.get("env").and_then(|e| e.get("SCCACHE_GHA_ENABLED"));

    for (name, job) in &all {
        let gate = gate_steps(job).map_err(|e| format!("{file}: job `{name}`: {e}"))?;
        covered.extend(gate.iter().map(|s| s.name()));
        let anchor = format!("  {name}:");
        if gate.contains(&Step::Test) {
            let job_oses = oses(job);
            tested_oses.extend(job_oses.iter().cloned());
            let non_linux = job_oses
                .iter()
                .any(|o| o.contains("macos") || o.contains("windows"));
            if non_linux {
                let cond = job.get("if").and_then(Value::as_str).unwrap_or("");
                if !cond.contains("github.event.pull_request.draft") {
                    r.at(
                        &anchor,
                        "os-gate",
                        format!("job `{name}` must be skipped on draft pull requests"),
                    );
                }
            }
            let junit = steps(job).into_iter().any(|s| {
                uses(s).starts_with("actions/upload-artifact@")
                    && with(s, "path")
                        .and_then(Value::as_str)
                        .is_some_and(|p| p.contains("junit"))
            });
            if !junit {
                r.at(
                    &anchor,
                    "junit-upload",
                    format!("job `{name}` runs tests but does not upload the JUnit report"),
                );
            }
        }
        if !gate.is_empty() {
            let job_sccache = job.get("env").and_then(|e| e.get("SCCACHE_GHA_ENABLED"));
            if !truthy(job_sccache.or(workflow_sccache)) {
                r.at(
                    &anchor,
                    "sccache-gha",
                    format!("job `{name}` builds without SCCACHE_GHA_ENABLED=true"),
                );
            }
            let stats = steps(job).into_iter().any(|s| {
                s.get("run")
                    .and_then(Value::as_str)
                    .is_some_and(|run| run.contains("sccache --show-stats"))
                    && s.get("if")
                        .and_then(Value::as_str)
                        .is_some_and(|c| c.contains("always()"))
            });
            if !stats {
                r.at(
                    &anchor,
                    "sccache-stats",
                    format!(
                        "job `{name}` must end with `sccache --show-stats` under `if: always()`"
                    ),
                );
            }
        }
        // One round reports every failure: jobs start together and none waits on another
        // build job; they wait only for the few-second `changes` job.
        let needs = strings(job.get("needs"));
        if name != CI_OK && needs.iter().any(|n| n != CHANGES) {
            r.at(
                &anchor,
                "parallel",
                format!(
                    "job `{name}` may only need `{CHANGES}`; only `ci-ok` aggregates other jobs"
                ),
            );
        }
        // Docs-only pull requests skip the build jobs; ci-ok still reports.
        if name != CI_OK && name != CHANGES {
            let cond = job.get("if").and_then(Value::as_str).unwrap_or("");
            if !needs.iter().any(|n| n == CHANGES) || !cond.contains(CODE_CHANGED) {
                r.at(
                    &anchor,
                    "changes-job",
                    format!("job `{name}` must need `{CHANGES}` and run `if: {CODE_CHANGED}`"),
                );
            }
        }
        if let Some(strategy) = job.get("strategy")
            && strategy.get("matrix").is_some()
            && strategy.get("fail-fast").and_then(Value::as_bool) != Some(false)
        {
            r.at(
                &anchor,
                "fail-fast",
                format!("job `{name}`: a matrix must set `fail-fast: false`"),
            );
        }
        for step in steps(job) {
            if !uses(step).starts_with("Swatinem/rust-cache@") {
                continue;
            }
            if !truthy(with(step, "cache-on-failure")) {
                r.at(
                    "Swatinem/rust-cache@",
                    "rust-cache",
                    format!("job `{name}`: rust-cache needs `cache-on-failure: true`"),
                );
            }
            // Pull requests save too: with main-only saving, a PR whose cache main lacks
            // rebuilds from scratch on every push (PR #1 run 49009899084: 12 min on Windows).
            if with(step, "save-if").is_some() {
                r.at(
                    "Swatinem/rust-cache@",
                    "rust-cache",
                    format!("job `{name}`: rust-cache must not restrict saving with `save-if`"),
                );
            }
        }
    }

    match all.iter().find(|(n, _)| n == "lint") {
        None => r.at(
            "jobs:",
            "lint-job",
            "a `lint` job must run fmt, clippy, deny and the static checks",
        ),
        Some((_, lint)) => {
            let runs_on = lint.get("runs-on").and_then(Value::as_str).unwrap_or("");
            if !runs_on.contains("ubuntu") {
                r.at("  lint:", "lint-job", "the `lint` job must run on ubuntu");
            }
            let gate = gate_steps(lint)?;
            for step in LINT_STEPS.iter().filter(|s| !gate.contains(s)) {
                r.at(
                    "  lint:",
                    "lint-job",
                    format!("the `lint` job must run step `{}`", step.name()),
                );
            }
        }
    }
    for os in ["ubuntu", "macos", "windows"] {
        if !tested_oses.iter().any(|o| o.contains(os)) {
            r.at(
                "jobs:",
                "os-matrix",
                format!("no job runs the tests on {os}"),
            );
        }
    }
    let missing: Vec<&str> = STEPS
        .iter()
        .map(|s| s.name())
        .filter(|s| !covered.contains(s))
        .collect();
    if !missing.is_empty() {
        r.at(
            "jobs:",
            "step-coverage",
            format!("no job runs gate steps: {}", missing.join(", ")),
        );
    }

    let pr = triggers(&doc).and_then(|t| t.get("pull_request"));
    if pr.is_some_and(|p| p.get("paths").is_some() || p.get("paths-ignore").is_some()) {
        r.at(
            "pull_request",
            "changes-job",
            "pull_request must not filter paths: a skipped workflow never reports `ci-ok`; \
             the `changes` job skips the build jobs instead",
        );
    }
    match all.iter().find(|(n, _)| n == CHANGES) {
        None => r.at(
            "jobs:",
            "changes-job",
            "a `changes` job must output `code` (false for docs-only pull requests)",
        ),
        Some((_, changes)) => {
            let run = run_text(changes);
            let output = changes
                .get("outputs")
                .and_then(|o| o.get("code"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if !output.contains("steps.")
                || !run.contains(DOCS_ONLY_PATTERN)
                || !run.contains("GITHUB_OUTPUT")
            {
                r.at(
                    "  changes:",
                    "changes-job",
                    format!("the `changes` job must output `code` from a step that matches changed files against `{DOCS_ONLY_PATTERN}`"),
                );
            }
        }
    }
    if !strings(pr.and_then(|p| p.get("types")))
        .iter()
        .any(|t| t == "ready_for_review")
    {
        r.at(
            "pull_request",
            "pr-types",
            "pull_request types must include ready_for_review",
        );
    }
    if !has_trigger(&doc, "merge_group") {
        r.at(
            "on:",
            "merge-trigger",
            "the workflow must run on merge_group",
        );
    }

    match all.iter().find(|(n, _)| n == CI_OK) {
        None => r.at(
            "jobs:",
            "ci-ok",
            "a `ci-ok` job must aggregate every other job",
        ),
        Some((_, ok)) => {
            let needs = strings(ok.get("needs"));
            for (name, _) in all.iter().filter(|(n, _)| n != CI_OK) {
                if !needs.contains(name) {
                    r.at("  ci-ok:", "ci-ok", format!("`ci-ok` must need `{name}`"));
                }
            }
            let cond = ok.get("if").and_then(Value::as_str).unwrap_or("");
            let run = run_text(ok);
            if !cond.contains("always()") || !run.contains("failure") || !run.contains("cancelled")
            {
                r.at("  ci-ok:", "ci-ok", "`ci-ok` must run `if: always()` and fail when a needed job failed or was cancelled");
            }
        }
    }
    Ok(r.found)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "3d3c42e5aac5ba805825da76410c181273ba90b1";

    fn good() -> String {
        format!(
            r#"name: CI
on:
  pull_request:
    types: [opened, synchronize, reopened, ready_for_review]
  merge_group:
env:
  SCCACHE_GHA_ENABLED: "true"
jobs:
  lint:
    needs: changes
    if: needs.changes.outputs.code == 'true'
    runs-on: ubuntu-latest
    steps:
      - uses: Swatinem/rust-cache@{SHA}
        with:
          cache-on-failure: true
      - run: cargo xtask ci --only build-env,ci-policy,fmt,lint-size,layering,clippy,clippy-windows,deny,dup-types,spawn,allow-attrs,manifest,doc-refs,rules
      - if: always()
        run: sccache --show-stats
  test-linux:
    needs: changes
    if: needs.changes.outputs.code == 'true'
    runs-on: ubuntu-latest
    steps:
      - run: cargo xtask ci --only test,doctest,features
      - uses: actions/upload-artifact@{SHA}
        with:
          path: target/nextest/ci/junit.xml
      - if: always()
        run: sccache --show-stats
  test-os:
    needs: changes
    if: needs.changes.outputs.code == 'true' && (github.event_name != 'pull_request' || !github.event.pull_request.draft)
    runs-on: ${{{{ matrix.os }}}}
    strategy:
      fail-fast: false
      matrix:
        os: [macos-latest, windows-latest]
    steps:
      - run: cargo xtask ci --only clippy,test,doctest
      - uses: actions/upload-artifact@{SHA}
        with:
          path: target/nextest/ci/junit.xml
      - if: always()
        run: sccache --show-stats
  ci-ok:
    if: always()
    needs: [changes, lint, test-linux, test-os]
    runs-on: ubuntu-latest
    steps:
      - run: test "${{{{ contains(needs.*.result, 'failure') || contains(needs.*.result, 'cancelled') }}}}" != true
  changes:
    runs-on: ubuntu-latest
    outputs:
      code: ${{{{ steps.filter.outputs.code }}}}
    steps:
      - id: filter
        run: |
          git diff --name-only HEAD^1 HEAD | grep -Evq '{DOCS_ONLY_PATTERN}' && echo code=true >> "$GITHUB_OUTPUT"
"#
        )
    }

    fn rules(text: &str) -> Vec<String> {
        check("ci.yml", text)
            .unwrap()
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    fn one(text: &str) -> String {
        let got = rules(text);
        assert_eq!(got.len(), 1, "{got:?}");
        got[0].clone()
    }

    #[test]
    fn qual_051_a_compliant_ci_workflow_passes() {
        assert!(rules(&good()).is_empty(), "{:?}", rules(&good()));
    }

    #[test]
    fn qual_051_lint_job_must_run_the_static_steps() {
        let text = good().replace(",clippy-windows,deny", ",deny");
        assert_eq!(
            rules(&text),
            [
                "ci.yml:9: lint-job: the `lint` job must run step `clippy-windows`",
                "ci.yml:8: step-coverage: no job runs gate steps: clippy-windows"
            ]
        );
    }

    #[test]
    fn qual_051_jobs_together_run_every_step() {
        let text = good().replace("test,doctest,features", "test,doctest");
        assert_eq!(
            one(&text),
            "ci.yml:8: step-coverage: no job runs gate steps: features"
        );
    }

    #[test]
    fn qual_055_jobs_start_in_parallel() {
        let text = good().replace(
            "  test-os:\n    needs: changes\n",
            "  test-os:\n    needs: [changes, lint]\n",
        );
        assert_eq!(
            one(&text),
            "ci.yml:31: parallel: job `test-os` may only need `changes`; only `ci-ok` aggregates other jobs"
        );
    }

    #[test]
    fn qual_056_pull_requests_are_not_path_filtered() {
        let text = good().replace(
            "  merge_group:\n",
            "    paths-ignore: [\"*.md\"]\n  merge_group:\n",
        );
        assert!(one(&text).starts_with(
            "ci.yml:3: changes-job: pull_request must not filter paths: a skipped workflow never reports `ci-ok`"
        ));
    }

    #[test]
    fn qual_056_build_jobs_skip_when_only_docs_changed() {
        let text = good().replacen("    needs: changes\n", "", 1);
        assert_eq!(
            one(&text),
            "ci.yml:9: changes-job: job `lint` must need `changes` and run `if: needs.changes.outputs.code == 'true'`"
        );
        let text = good().replace(
            "    if: needs.changes.outputs.code == 'true'\n    runs-on: ubuntu-latest\n    steps:\n      - run: cargo xtask ci --only test",
            "    runs-on: ubuntu-latest\n    steps:\n      - run: cargo xtask ci --only test",
        );
        assert_eq!(
            one(&text),
            "ci.yml:20: changes-job: job `test-linux` must need `changes` and run `if: needs.changes.outputs.code == 'true'`"
        );
    }

    #[test]
    fn qual_056_changes_job_classifies_docs_only_files() {
        let text = good().replace(DOCS_ONLY_PATTERN, "^docs/");
        assert!(
            one(&text).starts_with("ci.yml:52: changes-job: the `changes` job must output `code`")
        );
        let text = good().replace(
            "    outputs:\n      code: ${{ steps.filter.outputs.code }}\n",
            "",
        );
        assert!(one(&text).contains("must output `code`"));
        let text = good().replace("  changes:\n", "  changed:\n");
        assert!(
            rules(&text)
                .iter()
                .any(|r| r.contains("a `changes` job must output `code`"))
        );
        assert_eq!(
            DOCS_ONLY_PATTERN,
            r"^(docs/adr/.*|features/[^/]*\.md|[^/]*\.md)$"
        );
    }

    #[test]
    fn qual_055_matrices_do_not_fail_fast() {
        let text = good().replace("      fail-fast: false\n", "");
        assert_eq!(
            one(&text),
            "ci.yml:31: fail-fast: job `test-os`: a matrix must set `fail-fast: false`"
        );
        let text = good().replace("fail-fast: false", "fail-fast: true");
        assert!(one(&text).contains("fail-fast"));
    }

    #[test]
    fn qual_053_os_jobs_skip_drafts() {
        let text = good().replace(" || !github.event.pull_request.draft", "");
        assert_eq!(
            one(&text),
            "ci.yml:31: os-gate: job `test-os` must be skipped on draft pull requests"
        );
    }

    #[test]
    fn qual_053_ready_for_review_and_merge_group_trigger_the_gate() {
        let text = good().replace(", ready_for_review]", "]");
        assert_eq!(
            one(&text),
            "ci.yml:3: pr-types: pull_request types must include ready_for_review"
        );
        let text = good().replace("  merge_group:\n", "");
        assert_eq!(
            one(&text),
            "ci.yml:2: merge-trigger: the workflow must run on merge_group"
        );
    }

    #[test]
    fn qual_053_ci_ok_needs_every_job_and_fails_on_failure() {
        let text = good().replace(
            "[changes, lint, test-linux, test-os]",
            "[changes, lint, test-linux]",
        );
        assert_eq!(one(&text), "ci.yml:46: ci-ok: `ci-ok` must need `test-os`");
        let text = good().replace(" || contains(needs.*.result, 'cancelled')", "");
        assert!(one(&text).starts_with("ci.yml:46: ci-ok: `ci-ok` must run `if: always()`"));
    }

    #[test]
    fn qual_040_test_jobs_upload_junit() {
        let text = good().replacen("path: target/nextest/ci/junit.xml", "path: other", 1);
        assert_eq!(
            one(&text),
            "ci.yml:20: junit-upload: job `test-linux` runs tests but does not upload the JUnit report"
        );
    }

    #[test]
    fn qual_052_rust_cache_saves_on_failure_and_on_every_branch() {
        let text = good().replace("cache-on-failure: true", "cache-on-failure: false");
        assert_eq!(
            one(&text),
            "ci.yml:14: rust-cache: job `lint`: rust-cache needs `cache-on-failure: true`"
        );
        let text = good().replace(
            "cache-on-failure: true\n",
            "cache-on-failure: true\n          save-if: ${{ github.ref == 'refs/heads/main' }}\n",
        );
        assert!(one(&text).contains("rust-cache must not restrict saving with `save-if`"));
    }

    #[test]
    fn qual_052_sccache_uses_gha_and_prints_stats() {
        let text = good().replace("  SCCACHE_GHA_ENABLED: \"true\"\n", "  X: y\n");
        assert_eq!(rules(&text).len(), 3, "{:?}", rules(&text));
        assert!(rules(&text)[0].contains("sccache-gha"));
        let text = good().replacen(
            "      - if: always()\n        run: sccache --show-stats\n",
            "",
            1,
        );
        assert_eq!(
            one(&text),
            "ci.yml:9: sccache-stats: job `lint` must end with `sccache --show-stats` under `if: always()`"
        );
    }

    #[test]
    fn qual_054_lint_runs_windows_clippy_and_the_windows_job_runs_clippy() {
        assert!(LINT_STEPS.contains(&Step::ClippyWindows));
        let doc = parse("ci.yml", &good()).unwrap();
        let os_job = jobs(&doc)
            .into_iter()
            .find(|(n, _)| n == "test-os")
            .unwrap()
            .1;
        assert!(gate_steps(os_job).unwrap().contains(&Step::Clippy));
    }

    #[test]
    fn qual_031_gate_matrix_needs_all_three_oses() {
        let no_ubuntu = good().replace(
            "    runs-on: ubuntu-latest\n    steps:\n      - run: cargo xtask ci --only test,",
            "    runs-on: freebsd-latest\n    steps:\n      - run: cargo xtask ci --only test,",
        );
        assert_eq!(
            one(&no_ubuntu),
            "ci.yml:8: os-matrix: no job runs the tests on ubuntu"
        );
        let no_macos = good().replace("macos-latest, ", "");
        assert_eq!(
            one(&no_macos),
            "ci.yml:8: os-matrix: no job runs the tests on macos"
        );
        let no_windows = good().replace(", windows-latest", "");
        assert_eq!(
            one(&no_windows),
            "ci.yml:8: os-matrix: no job runs the tests on windows"
        );
    }
}
