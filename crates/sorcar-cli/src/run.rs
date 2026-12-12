//! Pure CLI entry point orchestrating parsing, help, validation, and execution.

use serde_json::Value;

use crate::args::{
    CliError, ParsedArgs, find_command_spec, is_command_group, normalize_command_positionals,
    parse_args, resolve_help_path, validate_command_and_flags,
};
use crate::exit;
use crate::help;
use crate::output::{self, Rendered};
use crate::spec::{COMMAND_SPECS, CommandSpec};

/// Executes a validated CLI command against a runtime or mock backend.
pub trait Executor {
    /// Runs `spec` with parsed arguments and returns a JSON result or [`CliError`].
    fn execute(&self, spec: &CommandSpec, parsed: &ParsedArgs) -> Result<Value, CliError>;
}

fn ensure_trailing_newline(mut text: String) -> String {
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// Parses `argv` (without program name), handles `--version`/`help`, validates commands and flags,
/// and invokes `executor` only when validation succeeds.
pub fn run(argv: Vec<String>, executor: &dyn Executor) -> Rendered {
    if argv.len() == 1 && (argv[0] == "--version" || argv[0] == "-v") {
        return Rendered {
            stdout: format!("{}\n", env!("CARGO_PKG_VERSION")),
            stderr: String::new(),
            exit_code: 0,
        };
    }

    let specs = COMMAND_SPECS;
    let parsed = normalize_command_positionals(specs, parse_args(&argv, specs));

    if let Some(help_path) = resolve_help_path(&parsed) {
        let out = help::format_help(specs, &help_path);
        return Rendered {
            stdout: ensure_trailing_newline(out.text),
            stderr: String::new(),
            exit_code: if out.found { 0 } else { 1 },
        };
    }

    if parsed.command_path.is_empty() {
        let out = help::format_help(specs, &[]);
        return Rendered {
            stdout: ensure_trailing_newline(out.text),
            stderr: String::new(),
            exit_code: 0,
        };
    }

    if parsed.flags.is_empty()
        && find_command_spec(specs, &parsed.command_path).is_none()
        && is_command_group(specs, &parsed.command_path)
    {
        let out = help::format_help(specs, &parsed.command_path);
        return Rendered {
            stdout: ensure_trailing_newline(out.text),
            stderr: String::new(),
            exit_code: 0,
        };
    }

    let json = parsed.flags.contains_key("json");
    if let Err(err) = validate_command_and_flags(specs, &parsed) {
        return output::render(Err(err), json);
    }

    let Some(spec) = find_command_spec(specs, &parsed.command_path) else {
        return output::render(
            Err(CliError::new(
                "invalid_argument",
                format!("Unknown command: {}", parsed.command_path.join(" ")),
            )),
            json,
        );
    };

    let outcome = executor.execute(spec, &parsed);
    let code = exit::exit_code(&parsed.command_path, &outcome);
    let mut rendered = output::render_command(&parsed.command_path, outcome, json);
    rendered.exit_code = code;
    rendered
}
