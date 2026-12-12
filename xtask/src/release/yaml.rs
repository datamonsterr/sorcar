//! Minimal line-based readers for the GitHub workflow YAML the release checks inspect.

/// The lines of a YAML block scalar (`key: |`), trimmed.
pub(super) fn block_scalar(yaml: &str, key: &str) -> Vec<String> {
    let mut lines = yaml.lines();
    let Some(start) = lines.by_ref().find(|l| l.trim_start().starts_with(key)) else {
        return Vec::new();
    };
    let indent = start.len() - start.trim_start().len();
    lines
        .take_while(|l| l.trim().is_empty() || l.len() - l.trim_start().len() > indent)
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// The items of a YAML block sequence under `key:` (`- item` lines), unquoted.
pub(super) fn list_items(yaml: &str, key: &str) -> Vec<String> {
    block_scalar(yaml, key)
        .into_iter()
        .filter_map(|l| {
            l.strip_prefix("- ")
                .map(|i| i.trim_matches(['"', '\'']).to_string())
        })
        .collect()
}

/// The jobs of a workflow: each name (2-space key under `jobs:`) with its body lines.
pub(super) fn jobs(yaml: &str) -> Vec<(String, Vec<&str>)> {
    let mut jobs: Vec<(String, Vec<&str>)> = Vec::new();
    let mut in_jobs = false;
    for line in yaml.lines() {
        if !line.starts_with(' ') && !line.trim().is_empty() && !line.starts_with('#') {
            in_jobs = line.trim_end() == "jobs:";
            continue;
        }
        if !in_jobs {
            continue;
        }
        let is_job_key = line.starts_with("  ")
            && !line.starts_with("   ")
            && !line.trim_start().starts_with('#')
            && line.trim_end().ends_with(':');
        if is_job_key {
            jobs.push((line.trim().trim_end_matches(':').to_string(), Vec::new()));
        } else if let Some((_, body)) = jobs.last_mut() {
            body.push(line);
        }
    }
    jobs
}
