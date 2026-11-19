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

use rpin::application::{Application, CaptureSource};
use rpin::reference::ErrorKind;
use rpin::registry::{Registry, RpinError, canonicalize_clean, parse_tag_list};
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
        [cmd, path] if cmd == "track-folder" => {
            track_folder(&db_path, Path::new(path))?;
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

fn track_folder(db_path: &Path, path: &Path) -> Result<(), RpinError> {
    let canonical = canonicalize_clean(path).map_err(|e| {
        RpinError::missing_file(format!(
            "tracked folder could not be canonicalized '{}': {e}",
            path.display()
        ))
    })?;
    if !canonical.is_dir() {
        return Err(RpinError::invalid(
            "track-folder requires an existing directory",
        ));
    }

    let default_name = suggested_root_name(&canonical);
    let Some(root_name) = prompt_track_value(
        "RPIN_TRACK_ROOT_NAME",
        "Track folder with Rootpin",
        "Logical root name:",
        &default_name,
    )?
    else {
        return Ok(());
    };
    let Some(tags_raw) = prompt_track_value(
        "RPIN_TRACK_ROOT_TAGS",
        "Track folder with Rootpin",
        "Optional tags (comma or semicolon separated):",
        "",
    )?
    else {
        return Ok(());
    };
    let tags = if tags_raw.trim().is_empty() {
        Vec::new()
    } else {
        parse_tag_list(&tags_raw)?
    };
    Application::new(db_path).track_root(root_name.trim(), &canonical, &tags)?;
    Ok(())
}

fn suggested_root_name(path: &Path) -> String {
    let source = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("storage-root");
    let mut name = String::new();
    for ch in source.chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            name.push(ch);
        } else if !name.ends_with('-') {
            name.push('-');
        }
    }
    let trimmed = name.trim_matches('-').to_owned();
    let candidate = if trimmed.is_empty() {
        "storage-root".to_owned()
    } else if trimmed
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_lowercase)
    {
        trimmed
    } else {
        format!("root-{trimmed}")
    };
    candidate.chars().take(64).collect()
}

fn prompt_track_value(
    env_name: &str,
    title: &str,
    prompt: &str,
    default: &str,
) -> Result<Option<String>, RpinError> {
    if let Some(value) = std::env::var_os(env_name) {
        let value = value.to_string_lossy().into_owned();
        return Ok(Some(value));
    }
    if !cfg!(windows) {
        return Err(RpinError::handler_unavailable(
            "interactive folder tracking is currently available from Windows Explorer",
        ));
    }

    let mut cmd = Command::new("powershell.exe");
    let output = hide_console_window(
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-Sta",
            "-Command",
            "Add-Type -AssemblyName System.Windows.Forms; $form = New-Object System.Windows.Forms.Form; $form.Text = $env:RPIN_PROMPT_TITLE; $form.Width = 420; $form.Height = 150; $form.StartPosition = 'CenterScreen'; $form.FormBorderStyle = 'FixedDialog'; $form.MaximizeBox = $false; $label = New-Object System.Windows.Forms.Label; $label.Text = $env:RPIN_PROMPT; $label.Left = 12; $label.Top = 12; $label.Width = 380; $box = New-Object System.Windows.Forms.TextBox; $box.Text = $env:RPIN_PROMPT_DEFAULT; $box.Left = 12; $box.Top = 40; $box.Width = 380; $ok = New-Object System.Windows.Forms.Button; $ok.Text = 'OK'; $ok.Left = 220; $ok.Top = 75; $ok.DialogResult = [System.Windows.Forms.DialogResult]::OK; $cancel = New-Object System.Windows.Forms.Button; $cancel.Text = 'Cancel'; $cancel.Left = 305; $cancel.Top = 75; $cancel.DialogResult = [System.Windows.Forms.DialogResult]::Cancel; $form.Controls.AddRange(@($label,$box,$ok,$cancel)); $form.AcceptButton = $ok; $form.CancelButton = $cancel; $result = $form.ShowDialog(); if ($result -eq [System.Windows.Forms.DialogResult]::OK) { 'OK:' + $box.Text } else { 'CANCEL' }",
        ])
        .env("RPIN_PROMPT", prompt)
        .env("RPIN_PROMPT_TITLE", title)
        .env("RPIN_PROMPT_DEFAULT", default)
        .stdin(Stdio::null()),
    )
    .output()
    .map_err(|e| RpinError::handler_unavailable(format!("failed to open folder dialog: {e}")))?;
    if !output.status.success() {
        return Err(RpinError::handler_unavailable(
            "folder tracking dialog failed",
        ));
    }
    let response = String::from_utf8_lossy(&output.stdout);
    let response = response.trim();
    if response == "CANCEL" {
        Ok(None)
    } else if let Some(value) = response.strip_prefix("OK:") {
        Ok(Some(value.to_owned()))
    } else {
        Err(RpinError::handler_unavailable(
            "folder tracking dialog returned an invalid response",
        ))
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
