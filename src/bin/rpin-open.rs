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
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use rpin::application::{Application, CaptureSource, TrackRootRequest};
use rpin::reference::ErrorKind;
use rpin::registry::{ContentChange, Registry, RpinError, canonicalize_clean, parse_tag_list};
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
    if !cfg!(windows) || std::env::var_os("RPIN_NO_GUI_DIALOG").is_some() {
        return dispatch(&db_path, args);
    }
    run_with_confirmation(&db_path, args, confirm_change)
}

fn run_with_confirmation(
    db_path: &Path,
    args: &[String],
    mut confirm: impl FnMut(&ContentChange) -> Result<bool, RpinError>,
) -> Result<(), RpinError> {
    loop {
        let Err(error) = dispatch(db_path, args) else {
            return Ok(());
        };
        let Some(change) = &error.content_change else {
            return Err(error);
        };
        if !confirm(change)? {
            return Ok(());
        }
        Registry::open(db_path)?.accept_content_change(change)?;
    }
}

fn confirm_change(change: &ContentChange) -> Result<bool, RpinError> {
    let mut cmd = windows_powershell();
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Sta",
        "-Command",
        include_str!("confirm-change.ps1"),
    ])
    .env("RPIN_CHANGED_FILE", change.path());
    Ok(read_dialog(&mut cmd)?.is_some())
}

fn dispatch(db_path: &Path, args: &[String]) -> Result<(), RpinError> {
    match args {
        [cmd, path, rest @ ..] if cmd == "capture" => capture_file(db_path, Path::new(path), rest),
        [cmd, raw_reference] if cmd == "open" => {
            open_with_db(db_path, raw_reference, false)?;
            Ok(())
        }
        [cmd, path] if cmd == "track-folder" => {
            track_folder(db_path, Path::new(path), None)?;
            Ok(())
        }
        [raw_reference] => {
            open_with_db(db_path, raw_reference, false)?;
            Ok(())
        }
        _ => Err(RpinError::invalid(
            "expected 'rpin-open <rpin:...>' or 'rpin-open capture <path> [--copy] [--markdown]'",
        )),
    }
}

fn capture_file(db_path: &Path, path: &Path, flags: &[String]) -> Result<(), RpinError> {
    let source = CaptureSource::from_env(CaptureSource::Windowless);
    let error = match capture_with_db_source(db_path, path, flags, source) {
        Ok(_) => return Ok(()),
        Err(error) if cfg!(windows) && error.kind == ErrorKind::UnmappedRoot => error,
        Err(error) => return Err(error),
    };
    let file = canonicalize_clean(path).map_err(|e| RpinError::missing_file(e.to_string()))?;
    if !file.is_file() || Registry::open_readonly(db_path)?.has_storage_root(&file)? {
        return Err(error);
    }
    let folder = if std::env::var_os("RPIN_NO_GUI_DIALOG").is_some() {
        let Some(choice) = std::env::var_os("RPIN_TRACK_ROOT_FOLDER") else {
            return Err(error);
        };
        (!choice.is_empty()).then(|| PathBuf::from(choice))
    } else {
        pick_root_folder(&file)?
    };
    if let Some(folder) = folder
        && track_folder(db_path, &folder, Some(&file))?
    {
        capture_with_db_source(db_path, &file, flags, source)?;
    }
    Ok(())
}

fn pick_root_folder(file: &Path) -> Result<Option<PathBuf>, RpinError> {
    let parent = file
        .parent()
        .ok_or_else(|| RpinError::invalid("capture file has no parent folder"))?;
    let mut command = windows_powershell();
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Sta",
            "-Command",
            include_str!("pick-root.ps1"),
        ])
        .env("RPIN_INITIAL_FOLDER", parent)
        .env("RPIN_CAPTURE_FILE", file);
    Ok(read_dialog(&mut command)?.map(Into::into))
}

fn track_folder(
    db_path: &Path,
    path: &Path,
    capture_file: Option<&Path>,
) -> Result<bool, RpinError> {
    let mut request = TrackRootRequest::draft(path);
    request.must_contain = capture_file.map(Path::to_path_buf);
    let Some((root_name, tags_raw)) = prompt_track_request(&request.name)? else {
        return Ok(false);
    };
    request.name = root_name;
    request.tags = if tags_raw.trim().is_empty() {
        Vec::new()
    } else {
        parse_tag_list(&tags_raw)?
    };
    Application::new(db_path).track_root_request(&request)?;
    Ok(true)
}

fn prompt_track_request(default_name: &str) -> Result<Option<(String, String)>, RpinError> {
    if let Some(name) = std::env::var_os("RPIN_TRACK_ROOT_NAME") {
        let tags = std::env::var_os("RPIN_TRACK_ROOT_TAGS")
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default();
        return Ok(Some((name.to_string_lossy().into_owned(), tags)));
    }
    if std::env::var_os("RPIN_NO_GUI_DIALOG").is_some() {
        return Ok(None);
    }
    if !cfg!(windows) {
        return Err(RpinError::handler_unavailable(
            "interactive folder tracking is currently available from Windows Explorer",
        ));
    }

    let mut cmd = windows_powershell();
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Sta",
        "-Command",
        include_str!("track-root.ps1"),
    ])
    .env("RPIN_TRACK_ROOT_NAME_DEFAULT", default_name);
    let Some(response) = read_dialog(&mut cmd)? else {
        return Ok(None);
    };
    let (name, tags): (String, String) = serde_json::from_str(&response)
        .map_err(|e| RpinError::invalid(format!("invalid track-folder response: {e}")))?;
    Ok(Some((name, tags)))
}

fn read_dialog(cmd: &mut Command) -> Result<Option<String>, RpinError> {
    let output = hide_console_window(cmd.stdin(Stdio::null()))
        .output()
        .map_err(|e| RpinError::handler_unavailable(format!("failed to open dialog: {e}")))?;
    if !output.status.success() {
        return Err(RpinError::handler_unavailable("Rootpin dialog failed"));
    }
    let response = String::from_utf8_lossy(&output.stdout);
    let response = response.trim_end_matches(['\r', '\n']);
    if response == "CANCEL" {
        Ok(None)
    } else if let Some(value) = response.strip_prefix("OK:") {
        Ok(Some(value.to_owned()))
    } else {
        Err(RpinError::handler_unavailable(
            "Rootpin dialog returned an invalid response",
        ))
    }
}

fn windows_powershell() -> Command {
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    Command::new(Path::new(&windows).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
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

        let mut cmd = windows_powershell();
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

#[cfg(test)]
mod tests {
    use super::*;
    use rpin::registry::HistoryFilter;

    #[test]
    fn page_capture_can_be_cancelled_then_retried_once_after_acceptance() {
        let temp = tempfile::tempdir().unwrap();
        let db = temp.path().join("rpin.sqlite3");
        let file = temp.path().join("notes.pdf");
        let app = Application::new(&db);
        app.track_root("docs", temp.path(), &[]).unwrap();
        fs::write(&file, b"original").unwrap();
        let args = [
            "capture",
            file.to_str().unwrap(),
            "--page",
            "2",
            "--markdown",
        ]
        .map(str::to_owned);
        let unexpected_prompt = |_: &ContentChange| panic!("unexpected confirmation");
        run_with_confirmation(&db, &args, unexpected_prompt).unwrap();
        fs::write(&file, b"annotations").unwrap();

        run_with_confirmation(&db, &args, |_| Ok(false)).unwrap();
        let history = || app.history(&HistoryFilter::default()).unwrap();
        assert_eq!(history().len(), 1);
        let mut approvals = 0;
        run_with_confirmation(&db, &args, |change| {
            assert_eq!(change.path(), canonicalize_clean(&file).unwrap());
            approvals += 1;
            if approvals == 1 {
                fs::write(&file, b"another edit").unwrap();
            }
            Ok(true)
        })
        .unwrap();
        assert_eq!(approvals, 2);
        assert_eq!(history().len(), 2);
        assert!(history()[0].markdown_link.ends_with("#page=2)"));
        run_with_confirmation(&db, &args, unexpected_prompt).unwrap();
        fs::remove_file(file).unwrap();
        assert_eq!(
            run_with_confirmation(&db, &args, unexpected_prompt)
                .unwrap_err()
                .kind,
            ErrorKind::MissingFile
        );
    }
}
