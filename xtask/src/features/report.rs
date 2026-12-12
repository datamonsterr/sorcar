//! The printed coverage report: done features with their tests, and done/planned counts.

use std::collections::BTreeMap;
use std::fmt::Write;

use super::check::Outcome;
use super::schema::{Feature, Priority, Status};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Counts {
    done: usize,
    planned: usize,
}

impl Counts {
    fn add(&mut self, status: Status) {
        match status {
            Status::Done => self.done += 1,
            Status::Planned => self.planned += 1,
        }
    }
}

/// Counts for done `parity = "oracle"` features.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct OracleSummary {
    /// Done features with `parity = "oracle"`.
    pub done: usize,
    /// Done oracle features with a non-empty `parity/<ID>/cases.jsonl`.
    pub with_recordings: usize,
    /// Entries in `xtask/allow/oracle-parity.txt`.
    pub allowlisted: usize,
}

/// Renders the report. Planned features appear only in the counts.
pub(super) fn render(features: &[Feature], outcome: &Outcome, oracle: OracleSummary) -> String {
    let mut out = String::new();
    let tests: BTreeMap<&str, usize> = outcome
        .tests
        .iter()
        .map(|(id, t)| (id.as_str(), t.len()))
        .collect();
    let done: Vec<&Feature> = features
        .iter()
        .filter(|f| f.status == Status::Done)
        .collect();
    let id_w = done.iter().map(|f| f.id.len()).max().unwrap_or(2).max(2);
    let _ = writeln!(out, "done features:");
    let _ = writeln!(
        out,
        "  {:<id_w$}  {:>5}  {:<7}  title",
        "id", "tests", "status"
    );
    for f in &done {
        let n = tests.get(f.id.as_str()).copied().unwrap_or(0);
        let status = if n == 0 { "MISSING" } else { "ok" };
        let _ = writeln!(out, "  {:<id_w$}  {n:>5}  {status:<7}  {}", f.id, f.title);
    }

    let mut by_area: BTreeMap<&str, Counts> = BTreeMap::new();
    let mut by_priority: BTreeMap<Priority, Counts> = BTreeMap::new();
    let mut total = Counts::default();
    for f in features {
        by_area.entry(f.area()).or_default().add(f.status);
        by_priority.entry(f.priority).or_default().add(f.status);
        total.add(f.status);
    }
    let area_w = by_area.keys().map(|a| a.len()).max().unwrap_or(4).max(8);
    let _ = writeln!(
        out,
        "\n  {:<area_w$}  {:>4}  {:>7}",
        "area", "done", "planned"
    );
    for (area, c) in &by_area {
        let _ = writeln!(out, "  {area:<area_w$}  {:>4}  {:>7}", c.done, c.planned);
    }
    let _ = writeln!(
        out,
        "\n  {:<area_w$}  {:>4}  {:>7}",
        "priority", "done", "planned"
    );
    for p in Priority::ALL {
        let c = by_priority.get(&p).copied().unwrap_or_default();
        let _ = writeln!(
            out,
            "  {:<area_w$}  {:>4}  {:>7}",
            p.as_str(),
            c.done,
            c.planned
        );
    }
    let _ = write!(
        out,
        "\n{} features: {} done ({} covered), {} planned\n\
         oracle parity: {} done ({} with recordings, {} allowlisted)",
        features.len(),
        total.done,
        total.done - outcome.missing.len(),
        total.planned,
        oracle.done,
        oracle.with_recordings,
        oracle.allowlisted
    );
    out
}

#[cfg(test)]
mod tests {
    use super::super::check::evaluate;
    use super::super::schema::parse_all;
    use super::super::schema::tests::SAMPLE;
    use super::*;

    #[test]
    fn counts_done_and_planned_per_area_and_priority() {
        let second = SAMPLE
            .replace("WS-001", "UI-002")
            .replace("\"p0\"", "\"p2\"");
        let sources = vec![
            ("a.toml".to_string(), format!("{SAMPLE}status = \"done\"\n")),
            ("b.toml".to_string(), second),
        ];
        let features = parse_all(&sources).unwrap();
        let outcome = evaluate(&features, &["t::ws_001_x".to_string()], &[]);
        let oracle = OracleSummary {
            done: 3,
            with_recordings: 1,
            allowlisted: 2,
        };
        let text = render(&features, &outcome, oracle);
        assert!(text.contains("WS-001      1  ok"), "{text}");
        assert!(
            !text.contains("UI-002      "),
            "planned features are not listed: {text}"
        );
        assert!(text.contains("  UI           0        1"), "{text}");
        assert!(text.contains("  WS           1        0"), "{text}");
        assert!(text.contains("  p0           1        0"), "{text}");
        assert!(text.contains("  p1           0        0"), "{text}");
        assert!(text.contains("  p2           0        1"), "{text}");
        assert!(
            text.contains("2 features: 1 done (1 covered), 1 planned"),
            "{text}"
        );
        assert!(
            text.ends_with("oracle parity: 3 done (1 with recordings, 2 allowlisted)"),
            "{text}"
        );
    }
}
