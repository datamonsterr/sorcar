//! The `sorcar` command-line interface.
#![allow(clippy::print_stdout)]

fn main() {
    println!("sorcar {}", env!("CARGO_PKG_VERSION"));
}
