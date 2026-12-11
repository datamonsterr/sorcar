//! `sorcar-ptyd`: the detached PTY host (ADR-0002). Owns PTYs and serves clients over a local socket.

fn main() -> std::process::ExitCode {
    sorcar_terminal::daemon::main_entry()
}
