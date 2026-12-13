//! Rules for the gate workflow `ci.yml` (QUAL-040, 051, 052, 053, 054, 055, 056).

use std::collections::BTreeSet;

use serde_norway::Value;

use super::workflow::{has_trigger, jobs, parse, steps, strings, triggers};
use super::{Report, Violation};
use crate::ci::{Options, STEPS, Step};

/// Steps the `lint` job must run: fmt, clippy (host and Windows), deny and the static checks.
pub(super) const LINT_STEPS: [Step; 22] = [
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
    Step::Clippy,
    Step::ClippyWindows,
    Step::Deny,
];

/// The aggregate job branch protection requires.
pub(super) const CI_OK: &str = "ci-ok";

/// The job that decides whether a pull request touches more than prose (output `code`).
pub(super) const CHANGES: &str = "changes";
pub(super) const PARITY: &str = "parity";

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
        if name == PARITY {
            if job.get("uses").and_then(Value::as_str) != Some("./.github/workflows/parity.yml") {
                r.at(
                    &anchor,
                    "parity-job",
                    "the `parity` job must call `.github/workflows/parity.yml`",
                );
            }
            let cond = job.get("if").and_then(Value::as_str).unwrap_or("");
            if !cond.contains("needs.changes.outputs.parity")
                || !cond.contains("pull_request.draft")
            {
                r.at(&anchor, "parity-job", "the parity job must use the relevant-change output and skip draft pull requests");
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
            let draft = run_text(lint);
            if !draft.contains("--draft") || !draft.contains("--only fmt,clippy") {
                r.at(
                    "  lint:",
                    "draft-gate",
                    "draft pull requests must run fmt and changed-crate clippy on Linux",
                );
            }
        }
    }
    if let Some((_, test)) = all.iter().find(|(n, _)| n == "test-linux") {
        let run = run_text(test);
        if !run.contains("--only test --draft") {
            r.at(
                "  test-linux:",
                "draft-gate",
                "draft pull requests must run changed-crate unit tests on Linux",
            );
        }
        if !run.contains("test-layout,flaky,test,doctest,features,test-report") {
            r.at(
                "  test-linux:",
                "full-gate",
                "ready PRs and merge/main runs must retain the full Linux test gate",
            );
        }
    }
    for name in ["lint", "test-linux"] {
        if let Some((_, job)) = all.iter().find(|(n, _)| n == name) {
            let shallow_checkout = steps(job).into_iter().any(|step| {
                uses(step).starts_with("actions/checkout@")
                    && with(step, "fetch-depth").and_then(Value::as_i64) == Some(2)
            });
            if !shallow_checkout {
                r.at(
                    &format!("  {name}:"),
                    "draft-base-checkout",
                    format!("job `{name}` must fetch depth 2 for the draft PR first-parent diff"),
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
            let parity_output = changes
                .get("outputs")
                .and_then(|o| o.get("parity"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if !parity_output.contains("steps.")
                || !run.contains("parity/")
                || !run.contains("crates/")
            {
                r.at(
                    "  changes:",
                    "parity-filter",
                    "the `changes` job must expose a `parity` output for parity and crate changes",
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
            if !cond.contains("always()")
                || !run.contains("failure")
                || !run.contains("cancelled")
                || !run.contains("GITHUB_STEP_SUMMARY")
            {
                r.at("  ci-ok:", "ci-ok", "`ci-ok` must run `if: always()`, fail on failed/cancelled jobs, and list every job result in `$GITHUB_STEP_SUMMARY`");
            }
        }
    }
    Ok(r.found)
}

#[cfg(test)]
mod tests;
