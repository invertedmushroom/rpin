use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rpin::registry::RpinError;

pub(super) fn installed_helper() -> Result<Option<PathBuf>, RpinError> {
    let executable = std::env::current_exe().map_err(|err| {
        RpinError::handler_unavailable(format!("could not locate rpin-open: {err}"))
    })?;
    let helper = executable.with_file_name("rpin-dialog");
    let exists = helper.try_exists().map_err(|err| {
        RpinError::handler_unavailable(format!("could not inspect '{}': {err}", helper.display()))
    })?;
    Ok(exists.then_some(helper))
}

pub(super) fn track_folder(
    helper: &Path,
    folder: &Path,
    suggested_name: &str,
) -> Result<Option<(String, String)>, RpinError> {
    if !super::dialog::desktop_session() {
        return Err(RpinError::handler_unavailable(
            "Rootpin dialogs require a graphical session",
        ));
    }
    let output = Command::new(helper)
        .arg(folder)
        .arg(suggested_name)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| {
            RpinError::handler_unavailable(format!("could not start rpin-dialog: {err}"))
        })?;
    match output.status.code() {
        Some(0) => serde_json::from_slice(&output.stdout)
            .map(Some)
            .map_err(|err| {
                RpinError::handler_unavailable(format!("invalid rpin-dialog response: {err}"))
            }),
        Some(1) => Ok(None),
        _ => Err(RpinError::handler_unavailable(format!(
            "rpin-dialog failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ))),
    }
}
