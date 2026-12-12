//! Worker prompt preamble (ORCH-006): tells a dispatched worker who it is and how to reach the
//! coordinator, with every id already filled in.

/// Ids the preamble fills in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreambleParams<'a> {
    /// Orchestration run id.
    pub run_id: &'a str,
    /// Task id.
    pub task_id: &'a str,
    /// Dispatch id (fences completion authority across retries of one task).
    pub dispatch_id: &'a str,
}

/// Builds the preamble placed before the task spec in the worker prompt.
pub fn build_preamble(p: &PreambleParams<'_>) -> String {
    let PreambleParams {
        run_id: r,
        task_id: t,
        dispatch_id: d,
    } = *p;
    format!(
        "You are a dispatched worker in a sorcar orchestration run.
Your run ID is: {r}
Your task ID is: {t}
Your dispatch ID is: {d}

The coordinator cannot see your session. Reach it only with the commands below: ask when you
need a decision, report a blocker, and finish with exactly one worker_done. Use task-update
--note for progress; notes are recorded passively and do not wake the coordinator.
Do only this task, yourself: no helper workers unless the task asks.

=== COMMANDS ===

```sh
  # Ask the coordinator a question and wait for the answer. Prefer the SO ask_parent tool
  # when it is available; otherwise use:
  sorcar orchestration ask --run {r} --from dispatch:{d} --question \"<question>\"

  # Blocked, and the coordinator must act before you can continue:
  sorcar orchestration send --run {r} --from dispatch:{d} --type escalation --subject \"Blocked: <reason>\" --body \"<details>\" --task-id {t} --dispatch-id {d}

  # Progress note (passive, wakes no one):
  sorcar orchestration task-update --run {r} --id {t} --note \"<status>\"

  # Finish: send exactly once. --body says what you did, what you found and what is left.
  # --outcome failed means only that you could not finish the task.
  sorcar orchestration send --run {r} --from dispatch:{d} --type worker_done --outcome succeeded|failed --subject \"<summary>\" --body \"<details>\" --task-id {t} --dispatch-id {d}
```

=== TASK ===
"
    )
}

/// Full worker prompt: preamble followed by the task spec.
pub fn worker_prompt(p: &PreambleParams<'_>, spec: &str) -> String {
    let mut prompt = build_preamble(p);
    prompt.push_str(spec);
    prompt
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orch_006_preamble_fills_task_dispatch_and_commands() {
        let p = PreambleParams {
            run_id: "run_1",
            task_id: "task_7",
            dispatch_id: "ctx_9",
        };
        let prompt = worker_prompt(&p, "Do the thing");
        assert!(prompt.contains("Your task ID is: task_7"));
        assert!(prompt.contains("Your dispatch ID is: ctx_9"));
        assert!(prompt.contains(
            "sorcar orchestration ask --run run_1 --from dispatch:ctx_9 --question \"<question>\""
        ));
        assert!(prompt.contains("ask_parent"));
        assert!(prompt.contains(
            "sorcar orchestration send --run run_1 --from dispatch:ctx_9 --type escalation --subject \"Blocked: <reason>\" --body \"<details>\" --task-id task_7 --dispatch-id ctx_9"
        ));
        assert!(prompt.contains(
            "--type worker_done --outcome succeeded|failed --subject \"<summary>\" --body \"<details>\" --task-id task_7 --dispatch-id ctx_9"
        ));
        assert!(prompt.contains(
            "sorcar orchestration task-update --run run_1 --id task_7 --note \"<status>\""
        ));
        assert!(prompt.ends_with("Do the thing"));
    }
}
