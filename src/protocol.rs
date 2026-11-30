//! Per-user link handler and file-manager context-menu registration.
//!
//! Registers the windowless `rpin-open` executable so clicking an `rpin:` link
//! in Logseq, Obsidian, VS Code, or a browser—or selecting a `Rootpin: Copy ...`
//! action in Windows Explorer—executes without flashing a console window.
//! Windows uses the registry. Freedesktop link registration and Dolphin menu
//! registration use separate desktop entries.

use std::env;
use std::path::{Path, PathBuf};

use crate::registry::{RpinError, canonicalize_clean};

#[cfg(windows)]
mod registration;

/// Windows Installer's per-user registration and rollback entry point.
///
/// # Errors
/// Returns an error for invalid action data, ownership conflicts or registry failures.
#[cfg(windows)]
#[doc(hidden)]
pub fn installer_action(args: &[String]) -> Result<(), RpinError> {
    registration::installer_action(args)
}

#[cfg(all(unix, not(target_os = "macos")))]
mod desktop_entry;

#[cfg(target_os = "linux")]
mod dolphin;

#[cfg(windows)]
const DEFAULT_REG_KEY: &str = r"HKCU\Software\Classes\rpin";
#[cfg(windows)]
const DEFAULT_CLASSES_ROOT: &str = r"HKCU\Software\Classes";

/// Install the per-user `rpin:` protocol handler pointing to `rpin-open`.
///
/// # Errors
///
/// Returns `HandlerUnavailable` (30) if `rpin-open` cannot be located or the
/// registration cannot be written, or `PolicyDenied` (31) if the handler is
/// already owned by another application.
pub fn install_protocol() -> Result<String, RpinError> {
    let rpin_open = locate_rpin_open()?;
    install_protocol_for_binary(&rpin_open)
}

/// Install the per-user `rpin:` protocol handler for a specific `rpin-open`
/// binary path.
///
/// # Errors
///
/// Returns `HandlerUnavailable` (30), `PolicyDenied` (31), or
/// `InvalidReference` (10) on failure.
pub fn install_protocol_for_binary(rpin_open: &Path) -> Result<String, RpinError> {
    let canonical = registration_binary(rpin_open)?;
    #[cfg(windows)]
    {
        let command_value = format!("\"{}\" \"%1\"", canonical.display());
        registration::install(&target_registry_key()?, &canonical, &command_value)?;
        Ok(command_value)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        desktop_entry::install(&canonical)
    }
    #[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
    {
        let _ = canonical;
        Err(RpinError::handler_unavailable(
            "protocol installation is not available on this platform",
        ))
    }
}

/// Remove the per-user `rpin:` protocol handler registration if it is owned by
/// `rpin-open`.
///
/// # Errors
///
/// Returns `PolicyDenied` (31) if the registration is owned by another
/// application, or `HandlerUnavailable` (30) if it cannot be removed.
pub fn uninstall_protocol() -> Result<(), RpinError> {
    #[cfg(windows)]
    {
        let rpin_open = registration_binary(&locate_rpin_open()?)?;
        registration::uninstall(&target_registry_key()?, &rpin_open)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        desktop_entry::uninstall(&registration_binary(&locate_rpin_open()?)?)
    }
    #[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
    Err(RpinError::handler_unavailable(
        "protocol removal is not available on this platform",
    ))
}

/// Install per-user Windows Explorer actions for copying references and tracking
/// a selected or current folder with the windowless `rpin-open` executable.
///
/// # Errors
///
/// Returns `HandlerUnavailable` (30), `PolicyDenied` (31), or
/// `InvalidReference` (10) on failure.
pub fn install_context_menu() -> Result<Vec<String>, RpinError> {
    let rpin_open = locate_rpin_open()?;
    install_context_menu_for_binary(&rpin_open)
}

/// Install per-user Windows Explorer context-menu actions for a specific
/// `rpin-open` executable path.
///
/// # Errors
///
/// Returns `HandlerUnavailable` (30), `PolicyDenied` (31), or
/// `InvalidReference` (10) on failure.
pub fn install_context_menu_for_binary(rpin_open: &Path) -> Result<Vec<String>, RpinError> {
    let canonical = registration_binary(rpin_open)?;
    #[cfg(windows)]
    {
        registration::update_menu(
            &target_classes_root()?,
            &canonical,
            registration::MenuAction::Install,
        )
    }
    #[cfg(not(windows))]
    {
        let _ = canonical;
        Err(RpinError::handler_unavailable(
            "Explorer context menus require Windows",
        ))
    }
}

/// Remove per-user Windows Explorer context-menu actions registered by `rpin`.
///
/// # Errors
///
/// Returns `PolicyDenied` (31) if any context-menu key is owned by another
/// application, or `HandlerUnavailable` (30) if registry deletion fails.
pub fn uninstall_context_menu() -> Result<(), RpinError> {
    #[cfg(windows)]
    {
        let binary = registration_binary(&locate_rpin_open()?)?;
        registration::update_menu(
            &target_classes_root()?,
            &binary,
            registration::MenuAction::Remove,
        )?;
        Ok(())
    }
    #[cfg(not(windows))]
    Err(RpinError::handler_unavailable(
        "Explorer context menus require Windows",
    ))
}

/// Install the per-user Dolphin service menus and return their paths.
///
/// # Errors
/// Returns an error when the handler or destination is unusable, or when a
/// different service menu occupies the destination.
pub fn install_dolphin_context_menu() -> Result<Vec<String>, RpinError> {
    #[cfg(target_os = "linux")]
    {
        dolphin::install(&registration_binary(&locate_rpin_open()?)?)
    }
    #[cfg(not(target_os = "linux"))]
    Err(RpinError::handler_unavailable(
        "Dolphin context menus are supported on Linux",
    ))
}

/// Remove the per-user Dolphin service menus for the current handler.
///
/// # Errors
/// Returns an error when the menu cannot be removed or belongs to a different
/// installation.
pub fn uninstall_dolphin_context_menu() -> Result<(), RpinError> {
    #[cfg(target_os = "linux")]
    {
        dolphin::uninstall(&registration_binary(&locate_rpin_open()?)?)
    }
    #[cfg(not(target_os = "linux"))]
    Err(RpinError::handler_unavailable(
        "Dolphin context menus are supported on Linux",
    ))
}

fn registration_binary(rpin_open: &Path) -> Result<PathBuf, RpinError> {
    if !rpin_open.is_file() {
        return Err(RpinError::handler_unavailable(format!(
            "rpin-open binary does not exist at '{}'",
            rpin_open.display()
        )));
    }
    let canonical = canonicalize_clean(rpin_open).map_err(|e| {
        RpinError::handler_unavailable(format!("failed to canonicalize rpin-open: {e}"))
    })?;
    if canonical.to_string_lossy().contains('"') {
        return Err(RpinError::invalid(
            "rpin-open path must not contain double quotes",
        ));
    }

    Ok(canonical)
}

#[cfg(windows)]
fn target_registry_key() -> Result<String, RpinError> {
    if let Some(custom) = env::var_os("RPIN_PROTOCOL_REG_KEY") {
        let key = custom.to_string_lossy().into_owned();
        if key.starts_with(DEFAULT_REG_KEY) && !key.contains("..") {
            return Ok(key);
        }
        return Err(RpinError::invalid(
            "RPIN_PROTOCOL_REG_KEY must start with HKCU\\Software\\Classes\\rpin",
        ));
    }
    Ok(DEFAULT_REG_KEY.to_owned())
}

#[cfg(windows)]
fn target_classes_root() -> Result<String, RpinError> {
    if let Some(custom) = env::var_os("RPIN_CONTEXT_MENU_REG_ROOT") {
        let key = custom.to_string_lossy().into_owned();
        if key
            .strip_prefix(DEFAULT_CLASSES_ROOT)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'))
            && !key.contains("..")
        {
            return Ok(key);
        }
        return Err(RpinError::invalid(
            "RPIN_CONTEXT_MENU_REG_ROOT must start with HKCU\\Software\\Classes",
        ));
    }
    Ok(DEFAULT_CLASSES_ROOT.to_owned())
}

fn locate_rpin_open() -> Result<PathBuf, RpinError> {
    if let Some(custom) = env::var_os("RPIN_OPEN_EXE") {
        let candidate = PathBuf::from(custom);
        if candidate.is_file() {
            return Ok(candidate);
        }
        return Err(RpinError::handler_unavailable(format!(
            "configured RPIN_OPEN_EXE was not found at '{}'",
            candidate.display()
        )));
    }

    let current = env::current_exe().map_err(|e| {
        RpinError::handler_unavailable(format!("unable to determine current executable path: {e}"))
    })?;
    let dir = current
        .parent()
        .ok_or_else(|| RpinError::handler_unavailable("executable path has no parent directory"))?;
    let binary_name = if cfg!(windows) {
        "rpin-open.exe"
    } else {
        "rpin-open"
    };
    let sibling = dir.join(binary_name);
    if sibling.is_file() {
        return Ok(sibling);
    }

    Err(RpinError::handler_unavailable(format!(
        "companion binary '{}' was not found next to rpin",
        sibling.display()
    )))
}
