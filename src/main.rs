//! `kref`: stable references to files and fragments of files.
//!
//! No commands are implemented yet. See `docs/plan/mvp.md`.

use std::process::ExitCode;

fn main() -> ExitCode {
    if let Some("--version" | "-V") = std::env::args().nth(1).as_deref() {
        println!("kref {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    eprintln!("usage: kref --version\n(no commands implemented yet; see docs/plan/mvp.md)");
    ExitCode::from(2)
}
