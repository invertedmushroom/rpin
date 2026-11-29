//! Windowless GUI entry point for `rpin:` links and desktop capture actions.
//!
//! Built with `windows_subsystem = "windows"` so no console window flashes on
//! click. When an error occurs, writes it to stderr, appends a diagnostic entry
//! to `rpin-open.log` beside the registry, and shows a native Windows warning
//! dialog or a Linux desktop notification (unless `RPIN_NO_GUI_DIALOG` is set
//! in automated tests).

#![cfg_attr(windows, windows_subsystem = "windows")]

#[path = "shared/dialog.rs"]
mod dialog;
#[cfg(windows)]
use dialog::{read_dialog, windows_powershell};

#[cfg(target_os = "linux")]
#[path = "shared/qt_dialog.rs"]
mod qt_dialog;

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rpin::application::{Application, CaptureSource, TrackRootRequest};
use rpin::reference::ErrorKind;
use rpin::registry::{Registry, RpinError, canonicalize_clean, parse_tag_list};
use rpin::{capture_with_db_source, extract_db_flag, open_with_db};

fn main() -> ExitCode {
    let raw_args = match rpin::unicode_args() {
        Ok(args) => args,
        Err(error) => {
            let shown: Vec<String> = std::env::args_os()
                .skip(1)
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            report_gui_error(&shown, &error);
            return ExitCode::from(error.kind.code());
        }
    };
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
    dialog::with_confirmation(&db_path, || dispatch(&db_path, args))?;
    Ok(())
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
            "expected 'rpin-open <rpin:...>', 'rpin-open capture <path> [--copy] [--markdown]', or 'rpin-open track-folder <path>'",
        )),
    }
}

fn capture_file(db_path: &Path, path: &Path, flags: &[String]) -> Result<(), RpinError> {
    let source = CaptureSource::from_env(CaptureSource::Windowless);
    let error = match capture_with_db_source(db_path, path, flags, source) {
        Ok(_) => return Ok(()),
        Err(error) if error.kind == ErrorKind::UnmappedRoot && dialog::desktop_session() => error,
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

#[cfg(windows)]
fn pick_root_folder(file: &Path) -> Result<Option<PathBuf>, RpinError> {
    let parent = file
        .parent()
        .ok_or_else(|| RpinError::invalid("capture file has no parent folder"))?;
    let folder = rpin::registry::external_path(parent.to_string_lossy().into_owned());
    let title = format!(
        "Choose a storage folder for {}",
        file.file_name().unwrap_or_default().to_string_lossy()
    );
    let dialog = wfd::DialogParams {
        folder: &folder,
        title: &title,
        options: wfd::FOS_PICKFOLDERS | wfd::FOS_FORCEFILESYSTEM | wfd::FOS_PATHMUSTEXIST,
        ..Default::default()
    };
    match wfd::open_dialog(dialog) {
        Ok(selection) => Ok(Some(selection.selected_file_path)),
        Err(wfd::DialogError::UserCancelled) => Ok(None),
        Err(error) => Err(RpinError::handler_unavailable(format!(
            "Windows could not select a storage folder: {error:?}"
        ))),
    }
}

#[cfg(target_os = "linux")]
fn pick_root_folder(file: &Path) -> Result<Option<PathBuf>, RpinError> {
    use std::ffi::OsStr;

    let parent = file
        .parent()
        .ok_or_else(|| RpinError::invalid("capture file has no parent folder"))?;
    let Some(selection) = dialog::kdialog::run(
        "Rootpin - Choose a storage folder",
        [
            OsStr::new("--getexistingdirectory"),
            OsStr::new("--"),
            parent.as_os_str(),
        ],
    )?
    else {
        return Ok(None);
    };
    let folder = PathBuf::from(selection);
    if !folder.is_absolute() {
        return Err(RpinError::invalid("Choose a local storage folder"));
    }
    Ok(Some(folder))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn pick_root_folder(_: &Path) -> Result<Option<PathBuf>, RpinError> {
    Err(RpinError::handler_unavailable(
        "interactive folder tracking is unavailable on this platform",
    ))
}

fn track_folder(
    db_path: &Path,
    path: &Path,
    capture_file: Option<&Path>,
) -> Result<bool, RpinError> {
    let mut request = TrackRootRequest::draft(path);
    request.must_contain = capture_file.map(Path::to_path_buf);
    let Some((root_name, tags_raw)) = prompt_track_request(&request)? else {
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

fn prompt_track_request(request: &TrackRootRequest) -> Result<Option<(String, String)>, RpinError> {
    if let Some(name) = std::env::var_os("RPIN_TRACK_ROOT_NAME") {
        let tags = std::env::var_os("RPIN_TRACK_ROOT_TAGS")
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default();
        return Ok(Some((name.to_string_lossy().into_owned(), tags)));
    }
    if std::env::var_os("RPIN_NO_GUI_DIALOG").is_some() {
        return Ok(None);
    }
    prompt_root_fields(request)
}

#[cfg(windows)]
fn prompt_root_fields(request: &TrackRootRequest) -> Result<Option<(String, String)>, RpinError> {
    let mut cmd = windows_powershell();
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Sta",
        "-Command",
        include_str!("track-root.ps1"),
    ])
    .env("RPIN_TRACK_ROOT_NAME_DEFAULT", &request.name);
    let Some(response) = read_dialog(&mut cmd)? else {
        return Ok(None);
    };
    let (name, tags): (String, String) = serde_json::from_str(&response)
        .map_err(|e| RpinError::invalid(format!("invalid track-folder response: {e}")))?;
    Ok(Some((name, tags)))
}

#[cfg(target_os = "linux")]
fn prompt_root_fields(request: &TrackRootRequest) -> Result<Option<(String, String)>, RpinError> {
    if let Some(helper) = qt_dialog::installed_helper()? {
        return qt_dialog::track_folder(&helper, &request.path, &request.name);
    }
    let path = dialog::kdialog::path_label(&request.path);
    let prompt = format!("<qt><p>Choose a Rootpin name for this folder:</p><pre>{path}</pre></qt>");
    let Some(name) = dialog::kdialog::run(
        "Rootpin - Folder name",
        ["--inputbox", &prompt, "--", &request.name],
    )?
    else {
        return Ok(None);
    };
    let tags = dialog::kdialog::run(
        "Rootpin - Folder tags",
        ["--inputbox", "Optional tags, separated by commas", "--", ""],
    )?;
    Ok(tags.map(|tags| (name, tags)))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn prompt_root_fields(_: &TrackRootRequest) -> Result<Option<(String, String)>, RpinError> {
    Err(RpinError::handler_unavailable(
        "interactive folder tracking is unavailable on this platform",
    ))
}

fn report_gui_error(raw_args: &[String], error: &RpinError) {
    // A detached GUI process has no stderr. Adapters and terminals that provide one get the error.
    let _ = writeln!(std::io::stderr(), "{error}");
    let builtin = Registry::builtin_db_path().ok();
    // A broken settings file must not hide its own error, so log beside the built-in registry.
    let db_path = Registry::default_db_path().ok().or_else(|| builtin.clone());
    if let Some(db_path) = db_path
        && let Some(dir) = db_path.parent()
    {
        // Error logging may create the app data directory, but never a mistyped override.
        if builtin.as_ref() == Some(&db_path) {
            let _ = fs::create_dir_all(dir);
        }
        let log_path = dir.join("rpin-open.log");
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(log_path) {
            let _ = writeln!(file, "args={raw_args:?} error={error}");
        }
    }

    if std::env::var_os("RPIN_NO_GUI_DIALOG").is_some() {
        return;
    }
    let message = if error.kind == ErrorKind::UnmappedRoot {
        format!(
            "{error}\n\nTip: Register a storage root folder first in a terminal:\n  rpin root add <name> \"<folder>\""
        )
    } else {
        error.to_string()
    };
    show_error(&message);
}

#[cfg(windows)]
fn show_error(message: &str) {
    use std::process::Stdio;

    let mut cmd = windows_powershell();
    let _ = rpin::hide_console_window(
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-Sta",
            "-Command",
            "Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.MessageBox]::Show($env:RPIN_GUI_ERROR_MSG, 'Rootpin (rpin)', 'OK', 'Warning') | Out-Null",
        ])
        .env("RPIN_GUI_ERROR_MSG", message)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null()),
    )
    .status();
}

#[cfg(all(unix, not(target_os = "macos")))]
fn show_error(message: &str) {
    use std::process::{Command, Stdio};

    // Notification servers render body markup, so a path must not read as a tag.
    let body = message
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let _ = Command::new("notify-send")
        .args([
            "--app-name=Rootpin",
            "--icon=dialog-warning",
            "Rootpin (rpin)",
            &body,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
fn show_error(_: &str) {}

#[cfg(test)]
#[path = "../../tests/support/pdf.rs"]
mod pdf;

#[cfg(test)]
mod tests {
    use super::pdf::blank_pdf;
    use super::*;
    use rpin::registry::{ContentChange, HistoryFilter};

    #[test]
    fn page_capture_can_be_cancelled_then_retried_once_after_acceptance() {
        let temp = tempfile::tempdir().unwrap();
        let db = temp.path().join("rpin.sqlite3");
        let file = temp.path().join("notes.pdf");
        let app = Application::new(&db);
        app.track_root("docs", temp.path(), &[]).unwrap();
        fs::write(&file, blank_pdf(2)).unwrap();
        let args = [
            "capture",
            file.to_str().unwrap(),
            "--page",
            "2",
            "--markdown",
        ]
        .map(str::to_owned);
        let unexpected_prompt = |_: &ContentChange| panic!("unexpected confirmation");
        dialog::retry(&db, || dispatch(&db, &args), unexpected_prompt).unwrap();
        fs::write(&file, blank_pdf(3)).unwrap();

        dialog::retry(&db, || dispatch(&db, &args), |_| Ok(false)).unwrap();
        let history = || app.history(&HistoryFilter::default()).unwrap();
        assert_eq!(history().len(), 1);
        let mut approvals = 0;
        dialog::retry(
            &db,
            || dispatch(&db, &args),
            |change| {
                assert_eq!(change.path(), canonicalize_clean(&file).unwrap());
                approvals += 1;
                if approvals == 1 {
                    fs::write(&file, blank_pdf(4)).unwrap();
                }
                Ok(true)
            },
        )
        .unwrap();
        assert_eq!(approvals, 2);
        assert_eq!(history().len(), 2);
        assert!(history()[0].markdown_link.ends_with("#page=2)"));
        dialog::retry(&db, || dispatch(&db, &args), unexpected_prompt).unwrap();
        let reference = history()[0].canonical_reference.clone();
        fs::write(&file, blank_pdf(1)).unwrap();
        let mut prompted = false;
        let error = dialog::retry(
            &db,
            || rpin::open_with_db(&db, &reference, true).map(|_| ()),
            |_| {
                assert!(!prompted);
                prompted = true;
                Ok(true)
            },
        )
        .unwrap_err();
        assert!(prompted);
        assert_eq!(error.kind, ErrorKind::MissingFile);
        assert!(error.detail.contains("page 2"));
        assert!(error.detail.contains("1 page"));
        fs::remove_file(file).unwrap();
        assert_eq!(
            dialog::retry(&db, || dispatch(&db, &args), unexpected_prompt)
                .unwrap_err()
                .kind,
            ErrorKind::MissingFile
        );
    }
}
