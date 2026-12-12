//! The `sorcar` command-line interface.
#![allow(clippy::print_stdout, reason = "command-line output goes to stdout")]

use sorcar_cli::output;
use sorcar_cli::run::run;
use sorcar_cli::runtime_exec::RuntimeExecutor;

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let json = argv.iter().any(|a| a == "--json");
    let rendered = match RuntimeExecutor::new() {
        Ok(executor) => run(argv, &executor),
        Err(err) => output::render(Err(err), json),
    };
    if !rendered.stdout.is_empty() {
        print!("{}", rendered.stdout);
    }
    if !rendered.stderr.is_empty() {
        eprint!("{}", rendered.stderr);
    }
    std::process::exit(rendered.exit_code);
}
