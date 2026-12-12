//! Terminal-hosted agent catalog, process recognition, command assembly, and status tracking.

mod catalog;
mod entrypoint;
mod headless;
mod recognition;
pub mod status;

pub use catalog::{AgentKind, agent_cli_name, agent_display_name};
pub use entrypoint::tokenize_command_line;
pub use recognition::{
    is_agent_foreground_wrapper_process, recognize_agent_process,
    recognize_agent_process_from_command_line, recognize_agent_process_with_options,
};

/// Launch specification used to build an agent terminal command line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentLaunch {
    /// Target agent to launch.
    pub agent: AgentKind,
    /// Optional SO account name; when set, wraps execution via `so exec <account> --`.
    pub account: Option<String>,
    /// Extra CLI arguments appended after the agent executable.
    pub extra_args: Vec<String>,
    /// Optional executable or command name replacing [`agent_cli_name`].
    pub command_override: Option<String>,
}

/// Builds the argv vector for launching an agent terminal, prefixed with `so exec <account> --`
/// when an SO account is configured (see SO SPEC.md §5.3).
pub fn agent_command_line(launch: &AgentLaunch) -> Vec<String> {
    let mut argv = Vec::new();
    if let Some(account) = launch
        .account
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        argv.push("so".to_owned());
        argv.push("exec".to_owned());
        argv.push(account.to_owned());
        argv.push("--".to_owned());
    }

    let command = launch
        .command_override
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| agent_cli_name(launch.agent));
    argv.push(command.to_owned());
    argv.extend(launch.extra_args.iter().cloned());
    argv
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn term_014_command_runs_via_so_exec() {
        let cmd = agent_command_line(&AgentLaunch {
            agent: AgentKind::Codex,
            account: Some("codex-acc2".to_owned()),
            extra_args: vec!["--model".to_owned(), "gpt-5".to_owned()],
            command_override: None,
        });
        assert_eq!(
            cmd,
            vec![
                "so",
                "exec",
                "codex-acc2",
                "--",
                "codex",
                "--model",
                "gpt-5"
            ]
        );

        let without_account = agent_command_line(&AgentLaunch {
            agent: AgentKind::Claude,
            account: None,
            extra_args: Vec::new(),
            command_override: Some("/tmp/stub-claude".to_owned()),
        });
        assert_eq!(without_account, vec!["/tmp/stub-claude"]);
    }

    #[test]
    fn term_013_display_name_matches_codex() {
        assert_eq!(agent_display_name(AgentKind::Codex), "Codex");
        assert_eq!(agent_display_name(AgentKind::Claude), "Claude");
        assert_eq!(agent_display_name(AgentKind::Opencode), "OpenCode");
        assert_eq!(agent_display_name(AgentKind::Antigravity), "Antigravity");

        let overridden = agent_command_line(&AgentLaunch {
            agent: AgentKind::Codex,
            account: None,
            extra_args: Vec::new(),
            command_override: Some("stub-agent".to_owned()),
        });
        assert_eq!(overridden, vec!["stub-agent"]);
    }
}
