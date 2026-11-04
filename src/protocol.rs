//! Windows per-user URL protocol (`HKCU\Software\Classes\rpin`) and Windows
//! Explorer context-menu registration.
//!
//! Registers the windowless `rpin-open` executable so clicking an `rpin:` link
//! in Logseq, Obsidian, VS Code, or a browser opens the target without flashing
//! a console window, and registers per-user Explorer context-menu verbs for
//! one-click file, folder, and PDF-page capture. Refuses to overwrite or remove
//! any registry key owned by a different application.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::registry::{RpinError, canonicalize_clean};

const DEFAULT_REG_KEY: &str = r"HKCU\Software\Classes\rpin";
const DEFAULT_LEGACY_KREF_KEY: &str = r"HKCU\Software\Classes\kref";
const DEFAULT_CLASSES_ROOT: &str = r"HKCU\Software\Classes";

const CONTEXT_MENU_VERBS: &[(&str, &str, &str)] = &[
    (
        r"*\shell\rpin.copy",
        "Rootpin: Copy Reference",
        "capture \"%1\" --copy",
    ),
    (
        r"*\shell\rpin.copy.md",
        "Rootpin: Copy Markdown Link",
        "capture \"%1\" --markdown --copy",
    ),
    (
        r"Directory\shell\rpin.copy",
        "Rootpin: Copy Folder Reference",
        "capture \"%1\" --copy",
    ),
    (
        r"SystemFileAssociations\.pdf\shell\rpin.copy.page",
        "Rootpin: Copy PDF Page Reference...",
        "capture \"%1\" --prompt-page --markdown --copy",
    ),
];

/// Install the per-user `rpin:` protocol handler pointing to `rpin-open`, and
/// remove any legacy development `kref:` handler if and only if it is owned by
/// `kref-open`.
///
/// # Errors
///
/// Returns `HandlerUnavailable` (30) if `rpin-open` cannot be located or the
/// Windows registry update fails, or `PolicyDenied` (31) if the protocol key is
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
    if !rpin_open.is_file() {
        return Err(RpinError::handler_unavailable(format!(
            "rpin-open binary does not exist at '{}'",
            rpin_open.display()
        )));
    }
    let canonical = canonicalize_clean(rpin_open).unwrap_or_else(|_| rpin_open.to_path_buf());
    let exe_str = canonical.to_string_lossy();
    if exe_str.contains('"') {
        return Err(RpinError::invalid(
            "rpin-open path must not contain double quotes",
        ));
    }

    let base_key = target_registry_key()?;
    verify_command_ownership(&format!(r"{base_key}\shell\open\command"), "rpin-open")?;

    let command_key = format!(r"{base_key}\shell\open\command");
    let command_value = format!("\"{exe_str}\" \"%1\"");

    run_reg(&[
        "add",
        &base_key,
        "/ve",
        "/t",
        "REG_SZ",
        "/d",
        "URL:rpin Protocol",
        "/f",
    ])?;
    run_reg(&[
        "add",
        &base_key,
        "/v",
        "URL Protocol",
        "/t",
        "REG_SZ",
        "/d",
        "",
        "/f",
    ])?;
    run_reg(&[
        "add",
        &command_key,
        "/ve",
        "/t",
        "REG_SZ",
        "/d",
        &command_value,
        "/f",
    ])?;

    cleanup_legacy_kref_protocol()?;

    Ok(command_value)
}

/// Remove the per-user `rpin:` protocol handler registration if it is owned by
/// `rpin-open`.
///
/// # Errors
///
/// Returns `PolicyDenied` (31) if the protocol key is owned by another
/// application, or `HandlerUnavailable` (30) if registry deletion fails.
pub fn uninstall_protocol() -> Result<(), RpinError> {
    let base_key = target_registry_key()?;
    if !registry_key_exists(&base_key)? {
        return Ok(());
    }

    verify_command_ownership(&format!(r"{base_key}\shell\open\command"), "rpin-open")?;
    run_reg(&["delete", &base_key, "/f"])
}

/// Install per-user Windows Explorer context-menu actions (`Copy Reference`,
/// `Copy Markdown Link`, `Copy Folder Reference`, and `Copy PDF Page Reference...`).
///
/// # Errors
///
/// Returns `HandlerUnavailable` (30), `PolicyDenied` (31), or
/// `InvalidReference` (10) on failure.
pub fn install_context_menu() -> Result<Vec<String>, RpinError> {
    let rpin_exe = locate_rpin_cli()?;
    install_context_menu_for_binary(&rpin_exe)
}

/// Install per-user Windows Explorer context-menu actions for a specific `rpin`
/// CLI executable path.
///
/// # Errors
///
/// Returns `HandlerUnavailable` (30), `PolicyDenied` (31), or
/// `InvalidReference` (10) on failure.
pub fn install_context_menu_for_binary(rpin_exe: &Path) -> Result<Vec<String>, RpinError> {
    if !rpin_exe.is_file() {
        return Err(RpinError::handler_unavailable(format!(
            "rpin binary does not exist at '{}'",
            rpin_exe.display()
        )));
    }
    let canonical = canonicalize_clean(rpin_exe).unwrap_or_else(|_| rpin_exe.to_path_buf());
    let exe_str = canonical.to_string_lossy();
    if exe_str.contains('"') {
        return Err(RpinError::invalid(
            "rpin path must not contain double quotes",
        ));
    }

    let classes_root = target_classes_root()?;
    for (subkey, _, _) in CONTEXT_MENU_VERBS {
        let command_key = format!(r"{classes_root}\{subkey}\command");
        verify_command_ownership(&command_key, "rpin")?;
    }

    let mut installed = Vec::with_capacity(CONTEXT_MENU_VERBS.len());
    for (subkey, label, args) in CONTEXT_MENU_VERBS {
        let verb_key = format!(r"{classes_root}\{subkey}");
        let command_key = format!(r"{verb_key}\command");
        let command_value = format!("\"{exe_str}\" {args}");
        run_reg(&["add", &verb_key, "/ve", "/t", "REG_SZ", "/d", label, "/f"])?;
        run_reg(&[
            "add",
            &command_key,
            "/ve",
            "/t",
            "REG_SZ",
            "/d",
            &command_value,
            "/f",
        ])?;
        installed.push(verb_key);
    }

    Ok(installed)
}

/// Remove per-user Windows Explorer context-menu actions registered by `rpin`.
///
/// # Errors
///
/// Returns `PolicyDenied` (31) if any context-menu key is owned by another
/// application, or `HandlerUnavailable` (30) if registry deletion fails.
pub fn uninstall_context_menu() -> Result<(), RpinError> {
    let classes_root = target_classes_root()?;
    for (subkey, _, _) in CONTEXT_MENU_VERBS {
        let verb_key = format!(r"{classes_root}\{subkey}");
        if !registry_key_exists(&verb_key)? {
            continue;
        }
        let command_key = format!(r"{verb_key}\command");
        verify_command_ownership(&command_key, "rpin")?;
        run_reg(&["delete", &verb_key, "/f"])?;
    }
    Ok(())
}

fn cleanup_legacy_kref_protocol() -> Result<(), RpinError> {
    let legacy_key = if let Some(custom) = env::var_os("RPIN_LEGACY_KREF_REG_KEY") {
        let key = custom.to_string_lossy().into_owned();
        if key.starts_with(DEFAULT_LEGACY_KREF_KEY) && !key.contains("..") {
            key
        } else {
            return Err(RpinError::invalid(
                "RPIN_LEGACY_KREF_REG_KEY must start with HKCU\\Software\\Classes\\kref",
            ));
        }
    } else if env::var_os("RPIN_PROTOCOL_REG_KEY").is_some() {
        return Ok(());
    } else {
        DEFAULT_LEGACY_KREF_KEY.to_owned()
    };

    if !registry_key_exists(&legacy_key)? {
        return Ok(());
    }

    let command_key = format!(r"{legacy_key}\shell\open\command");
    let reg = reg_exe_path();
    let output = Command::new(&reg)
        .args(["query", &command_key, "/ve"])
        .output()
        .map_err(|e| RpinError::handler_unavailable(format!("failed to invoke reg.exe: {e}")))?;

    if output.status.success() {
        let stdout_lower = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
        if stdout_lower.contains("kref-open") {
            run_reg(&["delete", &legacy_key, "/f"])?;
        }
    }
    Ok(())
}

fn registry_key_exists(key: &str) -> Result<bool, RpinError> {
    let reg = reg_exe_path();
    let status = Command::new(&reg)
        .args(["query", key])
        .output()
        .map_err(|e| RpinError::handler_unavailable(format!("failed to invoke reg.exe: {e}")))?;
    Ok(status.status.success())
}

fn verify_command_ownership(command_key: &str, expected_token: &str) -> Result<(), RpinError> {
    let reg = reg_exe_path();
    let output = Command::new(&reg)
        .args(["query", command_key, "/ve"])
        .output()
        .map_err(|e| RpinError::handler_unavailable(format!("failed to invoke reg.exe: {e}")))?;

    if !output.status.success() {
        return Ok(());
    }

    let stdout_lower = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
    if stdout_lower.contains(expected_token) {
        Ok(())
    } else {
        Err(RpinError::policy_denied(format!(
            "registry key '{command_key}' is registered to another application; refusing to overwrite or remove it"
        )))
    }
}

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

fn target_classes_root() -> Result<String, RpinError> {
    if let Some(custom) = env::var_os("RPIN_CONTEXT_MENU_REG_ROOT") {
        let key = custom.to_string_lossy().into_owned();
        if key.starts_with(DEFAULT_CLASSES_ROOT) && !key.contains("..") {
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

fn locate_rpin_cli() -> Result<PathBuf, RpinError> {
    if let Some(custom) = env::var_os("RPIN_CLI_EXE") {
        let candidate = PathBuf::from(custom);
        if candidate.is_file() {
            return Ok(candidate);
        }
        return Err(RpinError::handler_unavailable(format!(
            "configured RPIN_CLI_EXE was not found at '{}'",
            candidate.display()
        )));
    }

    env::current_exe().map_err(|e| {
        RpinError::handler_unavailable(format!("unable to determine current executable path: {e}"))
    })
}

fn reg_exe_path() -> PathBuf {
    let system_root =
        env::var_os("SystemRoot").unwrap_or_else(|| std::ffi::OsString::from(r"C:\Windows"));
    PathBuf::from(system_root).join("System32").join("reg.exe")
}

fn run_reg(args: &[&str]) -> Result<(), RpinError> {
    let reg = reg_exe_path();
    let output = Command::new(&reg)
        .args(args)
        .output()
        .map_err(|e| RpinError::handler_unavailable(format!("failed to execute reg.exe: {e}")))?;

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(RpinError::handler_unavailable(format!(
            "reg.exe failed: {}",
            stderr.trim()
        )))
    }
}
