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
      - uses: actions/checkout@{SHA}
        with:
          fetch-depth: 2
      - uses: Swatinem/rust-cache@{SHA}
        with:
          cache-on-failure: true
      - run: cargo xtask ci --only build-env,ci-policy,fmt,lint-size,layering,theme,components,ui-blocking,runtime-builder,errors,struct-size,clippy,clippy-windows,deny,dup-types,typed-ids,spawn,sql,allow-attrs,manifest,doc-refs,rules
        if: needs.changes.outputs.draft != 'true'
      - run: cargo xtask ci --only fmt,clippy --draft
        if: needs.changes.outputs.draft == 'true'
      - if: always()
        run: sccache --show-stats
  test-linux:
    needs: changes
    if: needs.changes.outputs.code == 'true'
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@{SHA}
        with:
          fetch-depth: 2
      - run: cargo xtask ci --only test-layout,flaky,test,doctest,features,test-report
        if: needs.changes.outputs.draft != 'true'
      - run: cargo xtask ci --only test --draft
        if: needs.changes.outputs.draft == 'true'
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
  parity:
    needs: changes
    if: needs.changes.outputs.code == 'true' && needs.changes.outputs.parity == 'true' && (github.event_name != 'pull_request' || !github.event.pull_request.draft)
    uses: ./.github/workflows/parity.yml
  ci-ok:
    if: always()
    needs: [changes, lint, test-linux, test-os, parity]
    runs-on: ubuntu-latest
    steps:
      - env:
          NEEDS_JSON: ${{{{ toJSON(needs) }}}}
        run: |
          printf '| Job | Result |\n| --- | --- |\n' >> "$GITHUB_STEP_SUMMARY"
          jq -r 'to_entries[] | "| \(.key) | \(.value.result) |"' <<< "$NEEDS_JSON" >> "$GITHUB_STEP_SUMMARY"
          failed=$(jq -r '[to_entries[] | select(.value.result == "failure" or .value.result == "cancelled") | .key] | join(", ")' <<< "$NEEDS_JSON")
          if [ -n "$failed" ]; then echo "Failed or cancelled jobs: $failed" >> "$GITHUB_STEP_SUMMARY"; exit 1; fi
  changes:
    runs-on: ubuntu-latest
    outputs:
      code: ${{{{ steps.filter.outputs.code }}}}
      parity: ${{{{ steps.filter.outputs.parity }}}}
      draft: ${{{{ steps.filter.outputs.draft }}}}
    steps:
      - id: filter
        run: |
          git diff --name-only HEAD^1 HEAD | grep -Evq '{DOCS_ONLY_PATTERN}' && echo code=true >> "$GITHUB_OUTPUT"
          changed="$(git diff --name-only HEAD^1 HEAD)"
          grep -Eq '^(parity/|crates/)' <<< "$changed" && echo parity=true >> "$GITHUB_OUTPUT"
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
    let text = good().replace(
        "test-layout,flaky,test,doctest,features,test-report",
        "test,doctest",
    );
    let violations = rules(&text);
    assert!(violations.iter().any(|v| v == "ci.yml:8: step-coverage: no job runs gate steps: test-layout, flaky, features, test-report"), "{violations:?}");
    assert!(
        violations.iter().any(|v| v.contains("full-gate")),
        "{violations:?}"
    );
}

#[test]
fn qual_053_parity_is_reusable_and_required_by_ci_ok() {
    let doc = parse("ci.yml", &good()).unwrap();
    let all = jobs(&doc);
    let parity = all.iter().find(|(name, _)| name == "parity").unwrap().1;
    assert_eq!(
        parity.get("uses").and_then(Value::as_str),
        Some("./.github/workflows/parity.yml")
    );
    let ok = all.iter().find(|(name, _)| name == CI_OK).unwrap().1;
    assert!(strings(ok.get("needs")).iter().any(|name| name == "parity"));
}

#[test]
fn qual_046_parity_job_uses_locked_setup_and_checks_recordings() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let workflow = std::fs::read_to_string(root.join(".github/workflows/parity.yml")).unwrap();
    let lock = std::fs::read_to_string(root.join("parity/orca.lock")).unwrap();

    for key in ["orca_repo", "orca_commit", "node", "pnpm", "rust_anything"] {
        assert!(
            lock.lines()
                .any(|line| line.starts_with(&format!("{key}="))),
            "missing {key} pin"
        );
    }
    assert!(workflow.contains("for k in orca_repo orca_commit node pnpm rust_anything"));
    assert!(workflow.contains("node-version: ${{ steps.lock.outputs.node }}"));
    assert!(
        workflow
            .contains("git -C \"$RUNNER_TEMP/orca\" fetch --quiet --depth 1 origin \"$COMMIT\"")
    );
    assert!(workflow.contains("checkout --quiet FETCH_HEAD"));
    assert!(workflow.contains("npm install --global \"rust-anything@$VERSION\" \"pnpm@$PNPM\""));
    assert!(workflow.contains("pnpm install --frozen-lockfile --ignore-scripts"));
    assert!(workflow.contains("pnpm --filter @orca/process-host build"));
    assert!(workflow.contains("parity/record.sh --check"));
}

#[test]
fn qual_055_jobs_start_in_parallel() {
    let text = good().replace(
        "  test-os:\n    needs: changes\n",
        "  test-os:\n    needs: [changes, lint]\n",
    );
    assert_eq!(
        one(&text),
        "ci.yml:43: parallel: job `test-os` may only need `changes`; only `ci-ok` aggregates other jobs"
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
        "  test-linux:\n    needs: changes\n    if: needs.changes.outputs.code == 'true'",
        "  test-linux:\n    needs: changes",
    );
    assert_eq!(
        one(&text),
        "ci.yml:26: changes-job: job `test-linux` must need `changes` and run `if: needs.changes.outputs.code == 'true'`"
    );
}

#[test]
fn qual_056_changes_job_classifies_docs_only_files() {
    assert!(good().contains(DOCS_ONLY_PATTERN));
    let text = good().replace("      code: ${{ steps.filter.outputs.code }}\n", "");
    assert!(
        rules(&text)
            .iter()
            .any(|r| r.contains("must output `code`"))
    );
    let text = good().replace("  changes:\n", "  changed:\n");
    let violations = rules(&text);
    assert!(
        violations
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
        "ci.yml:43: fail-fast: job `test-os`: a matrix must set `fail-fast: false`"
    );
    let text = good().replace("fail-fast: false", "fail-fast: true");
    assert!(one(&text).contains("fail-fast"));
}

#[test]
fn qual_053_os_jobs_skip_drafts() {
    let text = good().replace(" || !github.event.pull_request.draft", "");
    let violations = rules(&text);
    assert!(
        violations
            .iter()
            .any(|v| v.contains("os-gate: job `test-os` must be skipped on draft pull requests"))
    );
    assert!(violations.iter().any(|v| v.contains("parity-job: the parity job must use the relevant-change output and skip draft pull requests")));
}

#[test]
fn qual_053_draft_gate_selects_lint_and_changed_crate_tests() {
    assert!(rules(&good()).is_empty(), "{:?}", rules(&good()));
    let missing_lint = good().replace(
        "cargo xtask ci --only fmt,clippy --draft",
        "cargo xtask ci --only fmt --draft",
    );
    assert!(
        rules(&missing_lint)
            .iter()
            .any(|v| v.contains("draft pull requests must run fmt and changed-crate clippy"))
    );
    let missing_test = good().replace(
        "cargo xtask ci --only test --draft",
        "cargo xtask ci --only test",
    );
    assert!(
        rules(&missing_test)
            .iter()
            .any(|v| v.contains("draft pull requests must run changed-crate unit tests"))
    );
    let missing_full = good().replace(
        "test-layout,flaky,test,doctest,features,test-report",
        "test",
    );
    assert!(
        rules(&missing_full)
            .iter()
            .any(|v| v.contains("must retain the full Linux test gate"))
    );
}

#[test]
fn qual_053_draft_jobs_fetch_the_merge_ref_first_parent() {
    assert!(rules(&good()).is_empty(), "{:?}", rules(&good()));
    let missing_lint_depth = good().replacen("          fetch-depth: 2\n", "", 1);
    assert!(
        rules(&missing_lint_depth)
            .iter()
            .any(|v| v.contains("job `lint` must fetch depth 2"))
    );
    let missing_test_depth = good().replacen("          fetch-depth: 2\n", "", 2);
    assert!(
        rules(&missing_test_depth)
            .iter()
            .any(|v| v.contains("job `test-linux` must fetch depth 2"))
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
        "[changes, lint, test-linux, test-os, parity]",
        "[changes, lint, test-linux, test-os]",
    );
    assert!(one(&text).ends_with("ci-ok: `ci-ok` must need `parity`"));
    let text = good().replace("cancelled", "other");
    assert!(one(&text).contains("ci-ok: `ci-ok` must run `if: always()`"));
    let text = good().replace("GITHUB_STEP_SUMMARY", "OTHER_FILE");
    assert!(one(&text).contains("list every job result in `$GITHUB_STEP_SUMMARY`"));
}

#[test]
fn qual_040_test_jobs_upload_junit() {
    let text = good().replacen("path: target/nextest/ci/junit.xml", "path: other", 1);
    assert_eq!(
        one(&text),
        "ci.yml:26: junit-upload: job `test-linux` runs tests but does not upload the JUnit report"
    );
}

#[test]
fn qual_052_rust_cache_saves_on_failure_and_on_every_branch() {
    let text = good().replace("cache-on-failure: true", "cache-on-failure: false");
    assert_eq!(
        one(&text),
        "ci.yml:17: rust-cache: job `lint`: rust-cache needs `cache-on-failure: true`"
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
        "  test-linux:\n    needs: changes\n    if: needs.changes.outputs.code == 'true'\n    runs-on: ubuntu-latest",
        "  test-linux:\n    needs: changes\n    if: needs.changes.outputs.code == 'true'\n    runs-on: freebsd-latest",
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
