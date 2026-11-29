use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, Stdio};

use rpin::registry::{ContentChange, RpinError};

pub(in crate::dialog) fn desktop_session() -> bool {
    ["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        .any(|variable| std::env::var_os(variable).is_some_and(|value| !value.is_empty()))
}

pub(crate) fn run(
    title: &str,
    args: impl IntoIterator<Item = impl AsRef<OsStr>>,
) -> Result<Option<String>, RpinError> {
    if !desktop_session() {
        return Err(RpinError::handler_unavailable(
            "Rootpin dialogs require a graphical session",
        ));
    }
    let output = Command::new("kdialog")
        .args(["--title", title])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| RpinError::handler_unavailable(format!("could not start kdialog: {err}")))?;
    match output.status.code() {
        Some(0) => {
            let response = String::from_utf8(output.stdout)
                .map_err(|_| RpinError::handler_unavailable("kdialog returned invalid UTF-8"))?;
            Ok(Some(
                response.strip_suffix('\n').unwrap_or(&response).to_owned(),
            ))
        }
        Some(1) => Ok(None),
        _ => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            Err(RpinError::handler_unavailable(format!(
                "kdialog failed ({}): {}",
                output.status,
                stderr.trim()
            )))
        }
    }
}

// KDialog expands backslash escapes before Qt interprets rich text.
pub(crate) fn path_label(path: &Path) -> String {
    path.to_string_lossy()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\\', "&#92;")
}

pub(in crate::dialog) fn confirm_change(change: &ContentChange) -> Result<bool, RpinError> {
    let path = path_label(change.path());
    let matched = change
        .matched_annotation_page()
        .map_or_else(String::new, |page| {
            format!("<p>The annotation still matches on page {page}.</p>")
        });
    let prompt = format!(
        "<qt><p>This file has changed:</p><pre>{path}</pre>{matched}\
         <p>Use this version for existing unpinned links and retry?</p></qt>"
    );
    match run(
        "Rootpin - File changed",
        [
            "--default",
            "Cancel",
            "--menu",
            &prompt,
            "--",
            "cancel",
            "Cancel",
            "accept",
            "Accept and retry",
        ],
    )?
    .as_deref()
    {
        Some("accept") => Ok(true),
        None | Some("cancel") => Ok(false),
        Some(_) => Err(RpinError::handler_unavailable(
            "kdialog returned an invalid choice",
        )),
    }
}
