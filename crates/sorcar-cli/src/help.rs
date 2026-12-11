//! Help text formatting for root, group, and command help.

use crate::args::{find_command_spec, is_command_group};
use crate::spec::CommandSpec;
use crate::suggest::unknown_command_data;

/// Formatted help output along with whether the requested help target exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpOutput {
    /// Rendered help text.
    pub text: String,
    /// `false` when a non-empty help target path is neither a command nor a group.
    pub found: bool,
}

/// Formats help for root (`[]`), a command group (`["workspace"]`), a specific command
/// (`["terminal", "send"]`), or an unknown path (`found: false`).
pub fn format_help(specs: &[CommandSpec], command_path: &[String]) -> HelpOutput {
    if let Some(spec) = find_command_spec(specs, command_path) {
        return HelpOutput {
            text: format_command_help(spec),
            found: true,
        };
    }

    if is_command_group(specs, command_path) {
        return HelpOutput {
            text: format_group_help(specs, command_path),
            found: true,
        };
    }

    if !command_path.is_empty() {
        let data = unknown_command_data(specs, command_path);
        let mut out = format!("Unknown command: {}", command_path.join(" "));
        for step in &data.next_steps {
            out.push_str(&format!("\nNext step: {step}"));
        }
        out.push_str("\n\n");
        out.push_str(&format_root_help());
        return HelpOutput {
            text: out,
            found: false,
        };
    }

    HelpOutput {
        text: format_root_help(),
        found: true,
    }
}

/// Formats the root `sorcar --help` text listing all command groups and global flags.
pub fn format_root_help() -> String {
    [
        "sorcar",
        "",
        "Usage: sorcar <command> [options]",
        "",
        "Commands:",
        "  status         Show app, runtime, and SO daemon readiness",
        "  serve          Start a headless sorcar runtime server",
        "  workspace      Manage sorcar-managed workspaces",
        "  terminal       Create, inspect, and control managed terminals",
        "  chat           Start and interact with agent chat sessions",
        "  orchestration  Coordinate runs, task DAGs, workers, and reviews",
        "  account        Manage SO provider accounts",
        "  git            Inspect workspace git status and diffs",
        "",
        "Global Flags:",
        "  --json         Emit machine-readable JSON",
        "  --help         Show this help message",
        "  --version, -v  Print the sorcar version",
        "",
        "Run `sorcar <group> --help` or `sorcar help <command>` for command-specific usage.",
    ]
    .join("\n")
}

/// Formats group help listing subcommands under `group_path`.
pub fn format_group_help(specs: &[CommandSpec], group_path: &[String]) -> String {
    let group = group_path.join(" ");
    let mut lines = vec![
        format!("sorcar {group}"),
        String::new(),
        format!("Usage: sorcar {group} <command> [options]"),
        String::new(),
        "Commands:".to_string(),
    ];

    let members: Vec<&CommandSpec> = specs
        .iter()
        .filter(|spec| {
            spec.path.len() > group_path.len()
                && spec
                    .path
                    .iter()
                    .zip(group_path.iter())
                    .all(|(a, b)| *a == b.as_str())
        })
        .collect();
    let visible: Vec<&CommandSpec> = members
        .iter()
        .copied()
        .filter(|spec| !spec.hidden)
        .collect();
    let displayed = if visible.is_empty() { members } else { visible };

    for spec in displayed {
        let sub = spec.path[group_path.len()..].join(" ");
        lines.push(format!("  {sub:<18} {}", spec.summary));
    }

    lines.push(String::new());
    lines.push(format!(
        "Run `sorcar {group} <command> --help` for command-specific usage."
    ));
    lines.join("\n")
}

/// Formats detailed help for a single command specification.
pub fn format_command_help(spec: &CommandSpec) -> String {
    let mut lines = vec![
        format!("sorcar {}", spec.path.join(" ")),
        String::new(),
        format!("Usage: {}", spec.usage),
        String::new(),
        spec.summary.to_string(),
    ];

    lines.push(String::new());
    lines.push("Options:".to_string());
    for &flag in spec.allowed_flags {
        lines.push(format!("  {}", flag_help_line(flag)));
    }
    lines.push(format!("  {}", flag_help_line("json")));
    lines.push(format!("  {}", flag_help_line("help")));

    if !spec.notes.is_empty() {
        lines.push(String::new());
        lines.push("Notes:".to_string());
        for &note in spec.notes {
            lines.push(format!("  {note}"));
        }
    }

    if !spec.examples.is_empty() {
        lines.push(String::new());
        lines.push("Examples:".to_string());
        for &example in spec.examples {
            lines.push(format!("  $ {example}"));
        }
    }

    lines.join("\n")
}

fn flag_help_line(flag: &str) -> String {
    let description = match flag {
        "account" => "--account <name>       SO account name",
        "ack" => "--ack <delivery_id>    Acknowledge a received delivery batch",
        "all" => "--all                  Include all matching items",
        "base" => "--base <ref>           Base branch or ref for the new workspace",
        "body" => "--body <text>          Message body text",
        "body-file" => "--body-file <path|->   Read message body from file or stdin",
        "branch" => "--branch <name>        Git branch name for the workspace",
        "brief" => "--brief                Collapse whitespace and truncate spec previews",
        "chat" => "--chat <id>            Chat session id",
        "command" => "--command <text>       Command to run in the terminal on startup",
        "cursor" => "--cursor <cursor>      Opaque cursor from a previous page",
        "delete-branch" => "--delete-branch        Delete local branch if safely merged",
        "delivery" => "--delivery <mode>      Delivery mode: queue or immediate",
        "deps" => "--deps <json_array>    Dependency task ids as a JSON array",
        "dispatch" => "--dispatch <id>        Dispatch id",
        "dispatch-id" => "--dispatch-id <id>     Dispatch id to include in message payload",
        "display-name" => "--display-name <text>  Display label for the task or worker",
        "effort" => "--effort <level>       Reasoning effort level for the model",
        "enter" => "--enter                Append Enter after sending text",
        "feedback" => "--feedback <text>      Review rejection feedback",
        "files-modified" => "--files-modified <csv> Comma-separated modified file paths",
        "for-exit" => "--for-exit             Wait until the terminal process exits",
        "for-text" => "--for-text <text>      Wait until this text appears in output",
        "force" => "--force                Force operation without safety checks",
        "from" => "--from <handle>        Caller handle",
        "full" => "--full                 Print full records instead of concise summaries",
        "harness" => "--harness <id>         SO harness id (e.g. claude, codex, agy)",
        "help" => "--help                 Show this help message",
        "id" => "--id <id>              Target item identifier",
        "interrupt" => "--interrupt            Send as an interrupt-style input",
        "json" => "--json                 Emit machine-readable JSON",
        "keep-open" => "--keep-open            Keep the terminal or worker open after exit",
        "limit" => "--limit <n>            Maximum number of rows to return",
        "lines" => "--lines <n>            Maximum number of output lines to read",
        "merge" => "--merge                Merge the worker branch into its base on accept",
        "model" => "--model <id>           Provider model id",
        "name" => "--name <name>          Name for the workspace or worker",
        "note" => "--note <text>          Passive progress note",
        "note-file" => "--note-file <path|->   Read passive note from file or stdin",
        "objective" => "--objective <text>     High-level objective for the orchestration Run",
        "options" => "--options <csv>        Comma-separated answer choices",
        "outcome" => "--outcome <result>     Outcome for worker_done: succeeded or failed",
        "parent" => "--parent <task_id>     Parent task id",
        "path" => "--path <path>          File path within the workspace",
        "payload" => "--payload <json>       Raw structured payload JSON",
        "peek" => "--peek                 Read unread messages without marking handled",
        "phase" => "--phase <text>         Worker phase label",
        "priority" => "--priority <level>     Message priority: normal, high, or urgent",
        "project" => "--project <selector>   Registered project selector",
        "prompt" => "--prompt <text>        Initial prompt text",
        "question" => "--question <text>      Question text for the coordinator",
        "ready" => "--ready                Show only tasks ready to dispatch",
        "report-path" => "--report-path <path>   Report file path for payload metadata",
        "result" => "--result <text>        Task completion or failure summary",
        "resume" => "--resume <message_id>  Resume waiting on a previously asked question",
        "retry-of" => "--retry-of <id>        Retry a failed dispatch id",
        "retry-request" => "--retry-request <id>   Idempotent mutation request id",
        "run" => "--run <run_id>         Orchestration Run id",
        "spec" => "--spec <text>          Task specification text",
        "spec-file" => "--spec-file <path|->   Read task specification from file or stdin",
        "status" => "--status <status>      Target or filter status",
        "subject" => "--subject <text>       Message subject",
        "task" => "--task <task_id>       Orchestration task id",
        "task-id" => "--task-id <id>         Task id to include in message payload",
        "task-title" => "--task-title <text>    Concise title for the orchestration task",
        "terminal" => "--terminal <handle>    Runtime-issued terminal handle",
        "text" => "--text <text>          Text payload to send",
        "thread-id" => "--thread-id <id>       Thread or parent message id",
        "timeout-ms" => "--timeout-ms <ms>      Maximum wait time in milliseconds",
        "title" => "--title <text>         Custom terminal title",
        "to" => "--to <address>         Recipient address",
        "type" => "--type <type>          Message type",
        "types" => "--types <type,...>     Comma-separated message type filter",
        "unread" => "--unread               Return only unread messages",
        "wait" => "--wait                 Block until an event or reply arrives",
        "workspace" => {
            "--workspace <selector> Workspace selector (id:, path:, name:, branch:, active, current)"
        }
        "worktree" => "--worktree <mode>      Worker worktree mode or selector",
        _ => return format!("--{flag}"),
    };
    description.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::COMMAND_SPECS;

    #[test]
    fn root_help_lists_all_groups_and_global_flags() {
        let out = format_help(COMMAND_SPECS, &[]);
        assert!(out.found);
        for token in [
            "Usage:",
            "workspace",
            "terminal",
            "chat",
            "orchestration",
            "account",
            "git",
            "status",
            "serve",
            "--json",
            "--help",
            "--version",
        ] {
            assert!(out.text.contains(token), "missing {token} in root help");
        }
    }

    #[test]
    fn unknown_help_path_sets_found_false() {
        let out = format_help(COMMAND_SPECS, &["nope".to_string()]);
        assert!(!out.found);
        assert!(out.text.contains("Unknown command: nope"));
    }
}
