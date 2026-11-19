//! Windowless GUI entry point for `rpin:` protocol links and Windows Explorer /
//! `SumatraPDF` context-menu `capture` actions.
//!
//! Built with `windows_subsystem = "windows"` so no console window flashes on
//! click. When an error occurs, appends a diagnostic entry to
//! `%LOCALAPPDATA%\rpin\rpin-open.log` and displays a native Windows warning
//! dialog (unless `RPIN_NO_GUI_DIALOG` is set in automated tests).

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

use rpin::application::CaptureSource;
use rpin::reference::ErrorKind;
use rpin::registry::{Registry, RpinError};
use rpin::{capture_with_db_source, extract_db_flag, hide_console_window, open_with_db};

fn main() -> ExitCode {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    if raw_args.is_empty() {
        return ExitCode::from(2);
    }

    match run_windowless(&raw_args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report_gui_error(&raw_args, &error);
            ExitCode::from(error.kind.code())
        }
    }
}

fn run_windowless(raw_args: &[String]) -> Result<(), RpinError> {
    let (db_path, args) = extract_db_flag(raw_args)?;
    match args {
        [cmd, path, rest @ ..] if cmd == "capture" => {
            capture_with_db_source(
                &db_path,
                Path::new(path),
                rest,
                CaptureSource::from_env(CaptureSource::Windowless),
            )?;
            Ok(())
        }
        [cmd, raw_reference] if cmd == "open" => {
            open_with_db(&db_path, raw_reference, false)?;
            Ok(())
        }
        [raw_reference] => {
            open_with_db(&db_path, raw_reference, false)?;
            Ok(())
        }
        _ => Err(RpinError::invalid(
            "expected 'rpin-open <rpin:...>' or 'rpin-open capture <path> [--copy] [--markdown]'",
        )),
    }
}

fn report_gui_error(raw_args: &[String], error: &RpinError) {
    if let Ok(db_path) = Registry::default_db_path()
        && let Some(dir) = db_path.parent()
    {
        let _ = fs::create_dir_all(dir);
        let log_path = dir.join("rpin-open.log");
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(log_path) {
            let _ = writeln!(file, "args={raw_args:?} error={error}");
        }
    }

    if cfg!(windows) && std::env::var_os("RPIN_NO_GUI_DIALOG").is_none() {
        let message = if error.kind == ErrorKind::UnmappedRoot {
            format!(
                "{error}\n\nTip: Register a storage root folder first in a terminal:\n  rpin root add <name> \"<folder>\""
            )
        } else {
            error.to_string()
        };

        let mut cmd = Command::new("powershell.exe");
        let _ = hide_console_window(
            cmd.args([
                "-NoProfile",
                "-NonInteractive",
                "-Sta",
                "-Command",
                "Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.MessageBox]::Show($env:RPIN_GUI_ERROR_MSG, 'Rootpin (rpin)', 'OK', 'Warning') | Out-Null",
            ])
            .env("RPIN_GUI_ERROR_MSG", &message)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
        )
        .status();
    }
}
