//! Safe viewer planning and process launch without shell interpolation.
//!
//! `opener` enforces two core invariants:
//! 1. A quarantined asset never reaches an opening handler; it is only revealed
//!    in the file manager.
//! 2. When a file type has no approved viewer handler, `kref open` reveals the
//!    file in the file manager rather than delegating to the OS default handler.

use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Serialize;

use crate::reference::Fragment;
use crate::registry::{EntryKind, KrefError, Resolution, canonicalize_clean};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum LaunchPlan {
    Viewer {
        handler: &'static str,
        program: PathBuf,
        args: Vec<String>,
    },
    RevealInFileManager {
        program: PathBuf,
        args: Vec<String>,
        target_path: String,
    },
}

/// Build a validated `LaunchPlan` for a resolved reference without spawning any
/// process.
///
/// # Errors
///
/// Returns `UnsupportedFragment` (11) if a fragment does not match the media
/// handler, or `HandlerUnavailable` (30) if the required viewer or file manager
/// binary is missing.
pub fn plan_launch(resolution: &Resolution) -> Result<LaunchPlan, KrefError> {
    let resolved_path = &resolution.location.resolved_path;

    // Invariant: A quarantined asset never reaches an opening handler.
    if resolution.policy.quarantine {
        return plan_file_manager_reveal(resolved_path);
    }

    if resolution.entry_kind == EntryKind::File && is_pdf_path(resolved_path) {
        let sumatra = locate_sumatrapdf()?;
        let args = match &resolution.fragment {
            None => vec![resolved_path.clone()],
            Some(Fragment::PdfPage { page }) => {
                vec!["-page".to_owned(), page.to_string(), resolved_path.clone()]
            }
            Some(_) => {
                return Err(KrefError::unsupported(
                    "PDF handler only supports #page=N fragments",
                ));
            }
        };
        return Ok(LaunchPlan::Viewer {
            handler: "sumatrapdf",
            program: sumatra,
            args,
        });
    }

    if resolution.fragment.is_some() {
        return Err(KrefError::handler_unavailable(
            "no approved handler supports fragments for this file type",
        ));
    }

    plan_file_manager_reveal(resolved_path)
}

/// Execute a validated `LaunchPlan` using a direct argument array.
///
/// # Errors
///
/// Returns `HandlerUnavailable` (30) if the process cannot be spawned.
pub fn execute_launch(plan: &LaunchPlan) -> Result<(), KrefError> {
    let (program, args) = match plan {
        LaunchPlan::Viewer { program, args, .. }
        | LaunchPlan::RevealInFileManager { program, args, .. } => (program, args),
    };
    if !program.is_file() {
        return Err(KrefError::handler_unavailable(format!(
            "handler executable does not exist: {}",
            program.display()
        )));
    }
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| {
            KrefError::handler_unavailable(format!(
                "failed to launch handler '{}': {e}",
                program.display()
            ))
        })
}

fn is_pdf_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
}

/// Locate the `SumatraPDF` executable.
///
/// If `KREF_SUMATRAPDF` is set in the environment, only that path is checked.
///
/// # Errors
///
/// Returns `HandlerUnavailable` (30) when `SumatraPDF` cannot be found.
pub fn locate_sumatrapdf() -> Result<PathBuf, KrefError> {
    if let Some(override_path) = env::var_os("KREF_SUMATRAPDF") {
        let candidate = PathBuf::from(override_path);
        if candidate.is_file() {
            return Ok(canonicalize_clean(&candidate).unwrap_or(candidate));
        }
        return Err(KrefError::handler_unavailable(format!(
            "configured KREF_SUMATRAPDF was not found at '{}'",
            candidate.display()
        )));
    }

    let mut candidates = Vec::new();
    for var in ["LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(base) = env::var_os(var)
            && !base.is_empty()
        {
            candidates.push(
                PathBuf::from(base)
                    .join("SumatraPDF")
                    .join("SumatraPDF.exe"),
            );
        }
    }
    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            candidates.push(dir.join(if cfg!(windows) {
                "SumatraPDF.exe"
            } else {
                "sumatrapdf"
            }));
        }
    }

    for candidate in candidates {
        if candidate.is_file() {
            return Ok(canonicalize_clean(&candidate).unwrap_or(candidate));
        }
    }

    Err(KrefError::handler_unavailable(
        "SumatraPDF executable was not found; install SumatraPDF or set KREF_SUMATRAPDF",
    ))
}

fn plan_file_manager_reveal(resolved_path: &str) -> Result<LaunchPlan, KrefError> {
    if let Some(override_fm) = env::var_os("KREF_FILE_MANAGER") {
        let candidate = PathBuf::from(override_fm);
        if candidate.is_file() {
            let program = canonicalize_clean(&candidate).unwrap_or(candidate);
            return Ok(LaunchPlan::RevealInFileManager {
                program,
                args: vec!["--reveal".to_owned(), resolved_path.to_owned()],
                target_path: resolved_path.to_owned(),
            });
        }
        return Err(KrefError::handler_unavailable(format!(
            "configured KREF_FILE_MANAGER was not found at '{}'",
            candidate.display()
        )));
    }

    if cfg!(windows) {
        let system_root =
            env::var_os("SystemRoot").unwrap_or_else(|| std::ffi::OsString::from(r"C:\Windows"));
        let explorer = PathBuf::from(system_root).join("explorer.exe");
        if explorer.is_file() {
            return Ok(LaunchPlan::RevealInFileManager {
                program: explorer,
                args: vec![format!("/select,{resolved_path}")],
                target_path: resolved_path.to_owned(),
            });
        }
    } else if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            let xdg = dir.join("xdg-open");
            if xdg.is_file() {
                let reveal_dir = Path::new(resolved_path)
                    .parent()
                    .unwrap_or_else(|| Path::new(resolved_path))
                    .to_string_lossy()
                    .into_owned();
                return Ok(LaunchPlan::RevealInFileManager {
                    program: xdg,
                    args: vec![reveal_dir],
                    target_path: resolved_path.to_owned(),
                });
            }
        }
    }

    Err(KrefError::handler_unavailable(
        "file manager executable was not found",
    ))
}
