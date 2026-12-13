//! `cargo xtask commit-lint`: checks a commit message against Conventional Commits.
//!
//! release-plz builds the version bump and CHANGELOG.md from these messages, so a message it
//! cannot parse is lost from the release notes. The `commit-msg` hook runs this on every commit;
//! `.github/workflows/pr-title.yml` checks PR titles (the squash-merge message) with the same
//! [`TYPES`].

use std::path::Path;

/// Allowed commit types. `.github/workflows/pr-title.yml` must list the same ones
/// (checked by `cargo xtask release-check --config`).
pub(crate) const TYPES: [&str; 11] = [
    "feat", "fix", "perf", "refactor", "revert", "docs", "style", "test", "build", "ci", "chore",
];

/// Longest allowed header line, in characters.
pub(crate) const MAX_HEADER: usize = 100;

/// Messages git writes itself; they are accepted as they are.
const GIT_GENERATED: [&str; 5] = ["Merge ", "Revert \"", "fixup! ", "squash! ", "amend! "];

/// The scissors line `git commit -v` adds: everything below it is dropped.
const SCISSORS: &str = "# ------------------------ >8 ------------------------";

const USAGE: &str = "usage: cargo xtask commit-lint <message-file> | --message <text>";

/// `cargo xtask commit-lint <file>` (commit-msg hook) or `--message <text>` (PR titles).
pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let message = match args {
        [flag, text] if flag == "--message" => text.clone(),
        [file] if !file.starts_with('-') => std::fs::read_to_string(Path::new(file))
            .map_err(|e| format!("cannot read {file}: {e}"))?,
        _ => return Err(USAGE.to_string()),
    };
    lint(&message).map_err(|problems| {
        format!(
            "commit message is not a Conventional Commit:\n  - {}\n\
             expected `<type>(<scope>)!: <subject>` with type one of: {}",
            problems.join("\n  - "),
            TYPES.join(", ")
        )
    })
}

/// A parsed commit header: `type(scope)!: subject`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Header<'a> {
    pub kind: &'a str,
    pub scope: Option<&'a str>,
    pub breaking: bool,
    pub subject: &'a str,
}

/// Checks `message` (as git passes it to the commit-msg hook) and lists every problem found.
pub(crate) fn lint(message: &str) -> Result<(), Vec<String>> {
    let lines = message_lines(message);
    let Some(header) = lines.first() else {
        return Err(vec!["the message is empty".to_string()]);
    };
    if GIT_GENERATED.iter().any(|p| header.starts_with(p)) {
        return Ok(());
    }
    let mut problems = Vec::new();
    if let Err(problem) = parse_header(header) {
        problems.push(problem);
    }
    if header.chars().count() > MAX_HEADER {
        problems.push(format!(
            "the header has {} characters; the limit is {MAX_HEADER}",
            header.chars().count()
        ));
    }
    if lines.len() > 1 && !lines[1].trim().is_empty() {
        problems.push("the header must be followed by a blank line before the body".to_string());
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

/// Parses a header line such as `feat(ui)!: add tabs`.
pub(crate) fn parse_header(header: &str) -> Result<Header<'_>, String> {
    let Some((prefix, subject)) = header.split_once(':') else {
        return Err(format!("`{header}` has no `<type>: ` prefix"));
    };
    let Some(subject) = subject.strip_prefix(' ') else {
        return Err("the colon must be followed by one space".to_string());
    };
    if subject.trim().is_empty() || subject.starts_with(' ') {
        return Err("the subject after `: ` is empty or starts with a space".to_string());
    }
    if subject.ends_with('.') {
        return Err("the subject must not end with a period".to_string());
    }
    let (prefix, breaking) = match prefix.strip_suffix('!') {
        Some(rest) => (rest, true),
        None => (prefix, false),
    };
    let (kind, scope) = match prefix.split_once('(') {
        Some((kind, rest)) => {
            let Some(scope) = rest.strip_suffix(')') else {
                return Err(format!("the scope in `{prefix}` is not closed with `)`"));
            };
            if scope.is_empty() || !scope.chars().all(is_scope_char) {
                return Err(format!(
                    "the scope `{scope}` must be non-empty lowercase letters, digits or `-_,./`"
                ));
            }
            (kind, Some(scope))
        }
        None => (prefix, None),
    };
    if !TYPES.contains(&kind) {
        return Err(format!(
            "`{kind}` is not an allowed type ({})",
            TYPES.join(", ")
        ));
    }
    Ok(Header {
        kind,
        scope,
        breaking,
        subject,
    })
}

fn is_scope_char(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || "-_,./".contains(c)
}

/// The message as git will store it: comment lines and everything below the scissors removed,
/// leading blank lines skipped, trailing whitespace trimmed.
fn message_lines(message: &str) -> Vec<&str> {
    message
        .lines()
        .take_while(|line| *line != SCISSORS)
        .filter(|line| !line.starts_with('#'))
        .map(str::trim_end)
        .skip_while(|line| line.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qual_060_accepts_conventional_headers() {
        for ok in [
            "feat: add tabs",
            "fix(hooks): clear git env in pre-push",
            "feat(runtime,cli)!: drop the v0 socket",
            "docs(m0): record M0 decisions",
            "chore: release v0.2.0",
            "ci(release/dist): pin actions",
        ] {
            assert_eq!(lint(ok), Ok(()), "{ok}");
        }
    }

    #[test]
    fn qual_060_parses_type_scope_breaking_and_subject() {
        let header = parse_header("feat(ui)!: add tabs").unwrap();
        assert_eq!(
            header,
            Header {
                kind: "feat",
                scope: Some("ui"),
                breaking: true,
                subject: "add tabs",
            }
        );
        assert_eq!(parse_header("fix: x").unwrap().scope, None);
    }

    #[test]
    fn qual_060_rejects_non_conventional_headers() {
        for bad in [
            "Move selector resolution to core",
            "feature: add tabs",
            "Feat: add tabs",
            "feat:add tabs",
            "feat: ",
            "feat(): add tabs",
            "feat(UI): add tabs",
            "feat(ui: add tabs",
            "fix: trailing period.",
            "merge: datamonsterr/initialize-project",
        ] {
            assert!(lint(bad).is_err(), "{bad} should fail");
        }
    }

    #[test]
    fn qual_060_rejects_long_headers_and_missing_blank_line() {
        let long = format!("feat: {}", "x".repeat(MAX_HEADER));
        assert!(lint(&long).unwrap_err()[0].contains("characters"));
        let problems = lint("feat: add tabs\nbody right away").unwrap_err();
        assert!(problems[0].contains("blank line"));
        assert_eq!(lint("feat: add tabs\n\nbody\n\nBREAKING CHANGE: x"), Ok(()));
    }

    #[test]
    fn qual_060_ignores_comments_scissors_and_git_generated_messages() {
        let edited = "\n# Please enter the commit message\nfix: x\n\n# comment\nbody\n\
                      # ------------------------ >8 ------------------------\nnot a: header\n";
        assert_eq!(lint(edited), Ok(()));
        for generated in [
            "Merge branch 'main' into feature",
            "Revert \"feat: add tabs\"",
            "fixup! feat: add tabs",
            "squash! fix: x",
        ] {
            assert_eq!(lint(generated), Ok(()), "{generated}");
        }
        assert!(lint("# only comments\n\n").is_err());
    }

    #[test]
    fn qual_060_cli_reads_a_file_or_a_message() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("COMMIT_EDITMSG");
        std::fs::write(&file, "fix: x\n").unwrap();
        assert!(run(&[file.display().to_string()]).is_ok());
        std::fs::write(&file, "wip\n").unwrap();
        assert!(run(&[file.display().to_string()]).is_err());
        assert!(run(&["--message".into(), "feat: y".into()]).is_ok());
        assert!(run(&["--message".into(), "y".into()]).is_err());
        assert!(run(&[]).is_err());
    }
}
