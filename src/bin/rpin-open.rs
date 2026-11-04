//! Windowless protocol handler entry point for `rpin:` URIs.
//!
//! Invoked by the OS when a user clicks an `rpin:` link in a note, editor, or
//! browser. Built with `windows_subsystem = "windows"` so no console window
//! flashes on click.

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

use rpin::open_reference;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [raw_reference] = args.as_slice() else {
        return ExitCode::from(2);
    };

    match open_reference(raw_reference, false) {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => ExitCode::from(error.kind.code()),
    }
}
