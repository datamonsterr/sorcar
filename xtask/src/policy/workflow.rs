//! Rules for every workflow file (QUAL-050).

use serde_norway::Value;

use super::{Report, Violation};

/// Pull-request workflows that run without `paths-ignore`, with the reason.
pub(super) const PR_PATHS_ALLOWLIST: [(&str, &str); 3] = [
    (
        ".github/workflows/ci.yml",
        "its required `ci-ok` check must report on every PR; a `changes` job skips the build \
         jobs for docs-only PRs instead (ci_workflow.rs, QUAL-056)",
    ),
    (
        ".github/workflows/pr-title.yml",
        "checks the PR title, which every PR has whatever files it touches",
    ),
    (
        ".github/workflows/release-dry-run.yml",
        "already limited by `paths` to the release configuration",
    ),
];

/// Prose-only paths a `pull_request` trigger must ignore.
pub(super) const PR_PATHS_IGNORE: [&str; 3] = ["docs/adr/**", "features/*.md", "*.md"];

/// Parses a workflow file.
pub(super) fn parse(file: &str, text: &str) -> Result<Value, String> {
    serde_norway::from_str(text).map_err(|e| format!("{file}: invalid YAML: {e}"))
}

/// The `on:` mapping (YAML 1.1 readers turn a bare `on` into `true`).
pub(super) fn triggers(doc: &Value) -> Option<&Value> {
    doc.get("on").or_else(|| {
        doc.as_mapping()?
            .iter()
            .find_map(|(k, v)| (k.as_bool() == Some(true)).then_some(v))
    })
}

/// True when the workflow is triggered by `event`.
pub(super) fn has_trigger(doc: &Value, event: &str) -> bool {
    match triggers(doc) {
        Some(Value::Mapping(m)) => m.contains_key(event),
        Some(Value::Sequence(s)) => s.iter().any(|v| v.as_str() == Some(event)),
        Some(Value::String(s)) => s == event,
        _ => false,
    }
}

/// The jobs, in file order.
pub(super) fn jobs(doc: &Value) -> Vec<(String, &Value)> {
    doc.get("jobs")
        .and_then(Value::as_mapping)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| Some((k.as_str()?.to_string(), v)))
                .collect()
        })
        .unwrap_or_default()
}

/// The job's steps.
pub(super) fn steps(job: &Value) -> Vec<&Value> {
    job.get("steps")
        .and_then(Value::as_sequence)
        .map(|s| s.iter().collect())
        .unwrap_or_default()
}

/// Strings in a sequence value.
pub(super) fn strings(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Sequence(s)) => s
            .iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    }
}

/// True for `owner/repo[/path]@<40 hex>`, or a local or docker action.
pub(super) fn pinned(uses: &str) -> bool {
    if uses.starts_with("./") || uses.starts_with("docker://") {
        return true;
    }
    uses.rsplit_once('@').is_some_and(|(_, rev)| {
        rev.len() == 40
            && rev
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

/// Checks the rules every workflow follows.
pub(super) fn check(file: &str, text: &str) -> Result<Vec<Violation>, String> {
    let doc = parse(file, text)?;
    let mut r = Report::new(file, text);
    for (name, job) in jobs(&doc) {
        if job.get("runs-on").is_some() && job.get("timeout-minutes").is_none() {
            r.at(
                &format!("  {name}:"),
                "job-timeout",
                format!("job `{name}` has no timeout-minutes"),
            );
        }
        let mut uses: Vec<&str> = job
            .get("uses")
            .and_then(Value::as_str)
            .into_iter()
            .collect();
        uses.extend(
            steps(job)
                .into_iter()
                .filter_map(|s| s.get("uses").and_then(Value::as_str)),
        );
        for u in uses.into_iter().filter(|u| !pinned(u)) {
            r.at(
                &format!("uses: {u}"),
                "action-pin",
                format!("`{u}` is not pinned to a 40-hex commit SHA"),
            );
        }
    }
    if has_trigger(&doc, "pull_request") {
        let cancels = doc
            .get("concurrency")
            .and_then(|c| c.get("cancel-in-progress"))
            .is_some();
        if !cancels {
            r.at(
                "pull_request",
                "pr-concurrency",
                "a pull_request workflow needs top-level concurrency with cancel-in-progress",
            );
        }
        let pr = triggers(&doc).and_then(|t| t.get("pull_request"));
        let allowlisted = PR_PATHS_ALLOWLIST.iter().any(|(f, _)| *f == file);
        let ignored = strings(pr.and_then(|p| p.get("paths-ignore")));
        for path in PR_PATHS_IGNORE.iter().filter(|_| !allowlisted) {
            if !ignored.iter().any(|p| p == path) {
                r.at(
                    "pull_request",
                    "pr-paths-ignore",
                    format!("pull_request paths-ignore must list \"{path}\""),
                );
            }
        }
    }
    Ok(r.found)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"
name: ok
on:
  pull_request:
    paths-ignore: ["docs/adr/**", "features/*.md", "*.md"]
concurrency:
  group: x
  cancel-in-progress: true
jobs:
  a:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7
      - uses: ./local-action
"#;

    fn rules(text: &str) -> Vec<String> {
        check("w.yml", text)
            .unwrap()
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn qual_050_a_compliant_workflow_passes() {
        assert!(rules(GOOD).is_empty(), "{:?}", rules(GOOD));
    }

    #[test]
    fn qual_050_job_without_timeout_is_reported_at_its_line() {
        let text = GOOD.replace("    timeout-minutes: 5\n", "");
        assert_eq!(
            rules(&text),
            ["w.yml:10: job-timeout: job `a` has no timeout-minutes"]
        );
    }

    #[test]
    fn qual_050_unpinned_action_is_reported_at_its_line() {
        let text = GOOD.replace("@3d3c42e5aac5ba805825da76410c181273ba90b1", "@v7");
        assert_eq!(
            rules(&text),
            ["w.yml:14: action-pin: `actions/checkout@v7` is not pinned to a 40-hex commit SHA"]
        );
    }

    #[test]
    fn qual_050_pr_workflow_without_cancel_in_progress_is_reported() {
        let text = GOOD.replace("  cancel-in-progress: true\n", "");
        assert_eq!(
            rules(&text),
            [
                "w.yml:4: pr-concurrency: a pull_request workflow needs top-level concurrency with cancel-in-progress"
            ]
        );
    }

    #[test]
    fn qual_050_pr_paths_ignore_must_cover_prose() {
        let text = GOOD.replace(r#""features/*.md", "#, "");
        assert_eq!(
            rules(&text),
            ["w.yml:4: pr-paths-ignore: pull_request paths-ignore must list \"features/*.md\""]
        );
    }

    #[test]
    fn qual_050_allowlisted_pr_workflows_need_no_paths_ignore() {
        let text = GOOD.replace(
            r#"    paths-ignore: ["docs/adr/**", "features/*.md", "*.md"]
"#,
            "",
        );
        assert!(
            check(".github/workflows/pr-title.yml", &text)
                .unwrap()
                .is_empty()
        );
        assert_eq!(check("other.yml", &text).unwrap().len(), 3);
    }

    #[test]
    fn qual_050_reusable_workflow_jobs_need_no_timeout() {
        let text = GOOD.replace(
            "    runs-on: ubuntu-latest\n    timeout-minutes: 5\n    steps:\n      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7\n      - uses: ./local-action\n",
            "    uses: ./.github/workflows/other.yml\n",
        );
        assert!(text.contains("uses: ./.github"));
        assert!(rules(&text).is_empty(), "{:?}", rules(&text));
    }

    #[test]
    fn pinning_accepts_only_full_shas() {
        assert!(pinned("a/b@3d3c42e5aac5ba805825da76410c181273ba90b1"));
        assert!(pinned("a/b/sub@3d3c42e5aac5ba805825da76410c181273ba90b1"));
        assert!(!pinned("a/b@3D3C42E5AAC5BA805825DA76410C181273BA90B1"));
        assert!(!pinned("a/b@main"));
        assert!(!pinned("a/b"));
    }
}
