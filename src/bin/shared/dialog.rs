use rpin::registry::{ContentChange, Registry, RpinError};
use std::path::Path;
#[cfg(windows)]
use std::process::{Command, Stdio};

#[cfg(target_os = "linux")]
#[path = "kdialog.rs"]
pub(super) mod kdialog;

pub(super) fn desktop_session() -> bool {
    #[cfg(target_os = "linux")]
    {
        kdialog::desktop_session()
    }
    #[cfg(not(target_os = "linux"))]
    {
        cfg!(windows)
    }
}

pub(super) fn with_confirmation<T>(
    db_path: &Path,
    mut operation: impl FnMut() -> Result<T, RpinError>,
) -> Result<Option<T>, RpinError> {
    if !desktop_session() || std::env::var_os("RPIN_NO_GUI_DIALOG").is_some() {
        return operation().map(Some);
    }
    retry(db_path, operation, confirm_change)
}

#[cfg(target_os = "linux")]
use kdialog::confirm_change;

#[cfg(not(any(windows, target_os = "linux")))]
fn confirm_change(_: &ContentChange) -> Result<bool, RpinError> {
    Err(RpinError::handler_unavailable(
        "interactive confirmation is unavailable on this platform",
    ))
}

pub(super) fn retry<T>(
    db_path: &Path,
    mut operation: impl FnMut() -> Result<T, RpinError>,
    mut confirm: impl FnMut(&ContentChange) -> Result<bool, RpinError>,
) -> Result<Option<T>, RpinError> {
    loop {
        let error = match operation() {
            Ok(value) => return Ok(Some(value)),
            Err(error) => error,
        };
        let Some(change) = &error.content_change else {
            return Err(error);
        };
        if !confirm(change)? {
            return Ok(None);
        }
        Registry::open_existing(db_path)?.accept_content_change(change)?;
    }
}

#[cfg(windows)]
fn confirm_change(change: &ContentChange) -> Result<bool, RpinError> {
    let mut cmd = windows_powershell();
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Sta",
        "-Command",
        include_str!("../confirm-change.ps1"),
    ])
    .env("RPIN_CHANGED_FILE", change.path())
    .env(
        "RPIN_MATCHED_PAGE",
        change
            .matched_annotation_page()
            .map(|page| page.to_string())
            .unwrap_or_default(),
    );
    Ok(read_dialog(&mut cmd)?.is_some())
}

#[cfg(windows)]
pub(super) fn read_dialog(cmd: &mut Command) -> Result<Option<String>, RpinError> {
    let output = rpin::hide_console_window(cmd.stdin(Stdio::null()))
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

#[cfg(windows)]
pub(super) fn windows_powershell() -> Command {
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    Command::new(Path::new(&windows).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
}
