//! The `sorcar` command-line interface.
#![allow(clippy::print_stdout)]

use serde_json::Value;
use sorcar_cli::args::{CliError, ParsedArgs};
use sorcar_cli::run::{Executor, run};
use sorcar_cli::spec::CommandSpec;

struct StubExecutor;

impl Executor for StubExecutor {
    fn execute(&self, _spec: &CommandSpec, _parsed: &ParsedArgs) -> Result<Value, CliError> {
        Err(CliError::new("not_running", "sorcar is not running"))
    }
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let rendered = run(argv, &StubExecutor);
    if !rendered.stdout.is_empty() {
        print!("{}", rendered.stdout);
    }
    if !rendered.stderr.is_empty() {
        eprint!("{}", rendered.stderr);
    }
    std::process::exit(rendered.exit_code);
}
