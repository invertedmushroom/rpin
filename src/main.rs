//! `kref`: stable references to files and fragments of files.
//!
//! Only the dependency-free reference parser is implemented so far.
//! Registry and opening commands are planned in `docs/plan/mvp.md`.

mod reference;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [flag] if flag == "--version" || flag == "-V" => {
            println!("kref {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        [cmd, raw] if cmd == "parse" => match reference::parse(raw) {
            Ok(reference) => {
                println!("{reference}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::from(error.kind.code())
            }
        },
        _ => {
            eprintln!("usage: kref --version | kref parse <reference>");
            ExitCode::from(2)
        }
    }
}
