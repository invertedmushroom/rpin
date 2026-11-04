//! Windows per-user URL protocol registration (`HKCU\Software\Classes\kref`).
//!
//! Registers the windowless `kref-open` executable so clicking a `kref:` link in
//! Logseq, Obsidian, VS Code, or a browser opens the target without flashing a
//! console window. Refuses to overwrite or remove a protocol key registered to
//! a different application.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::registry::{KrefError, canonicalize_clean};

const DEFAULT_REG_KEY: &str = r"HKCU\Software\Classes\kref";

/// Install the per-user `kref:` protocol handler pointing to `kref-open`.
///
/// # Errors
///
/// Returns `HandlerUnavailable` (30) if `kref-open` cannot be located or the
/// Windows registry update fails, or `PolicyDenied` (31) if the protocol key is
/// already owned by another application.
pub fn install_protocol() -> Result<String, KrefError> {
    let kref_open = locate_kref_open()?;
    install_protocol_for_binary(&kref_open)
}

/// Install the per-user `kref:` protocol handler for a specific `kref-open`
/// binary path.
///
/// # Errors
///
/// Returns `HandlerUnavailable` (30), `PolicyDenied` (31), or
/// `InvalidReference` (10) on failure.
pub fn install_protocol_for_binary(kref_open: &Path) -> Result<String, KrefError> {
    if !kref_open.is_file() {
        return Err(KrefError::handler_unavailable(format!(
            "kref-open binary does not exist at '{}'",
            kref_open.display()
        )));
    }
    let canonical = canonicalize_clean(kref_open).unwrap_or_else(|_| kref_open.to_path_buf());
    let exe_str = canonical.to_string_lossy();
    if exe_str.contains('"') {
        return Err(KrefError::invalid(
            "kref-open path must not contain double quotes",
        ));
    }

    let base_key = target_registry_key()?;
    verify_protocol_ownership(&base_key)?;

    let command_key = format!(r"{base_key}\shell\open\command");
    let command_value = format!("\"{exe_str}\" \"%1\"");

    run_reg(&[
        "add",
        &base_key,
        "/ve",
        "/t",
        "REG_SZ",
        "/d",
        "URL:kref Protocol",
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

    Ok(command_value)
}

/// Remove the per-user `kref:` protocol handler registration if it is owned by
/// `kref-open`.
///
/// # Errors
///
/// Returns `PolicyDenied` (31) if the protocol key is owned by another
/// application, or `HandlerUnavailable` (30) if registry deletion fails.
pub fn uninstall_protocol() -> Result<(), KrefError> {
    let base_key = target_registry_key()?;
    let reg = reg_exe_path();
    let status = Command::new(&reg)
        .args(["query", &base_key])
        .output()
        .map_err(|e| KrefError::handler_unavailable(format!("failed to invoke reg.exe: {e}")))?;

    if !status.status.success() {
        return Ok(());
    }

    verify_protocol_ownership(&base_key)?;
    run_reg(&["delete", &base_key, "/f"])
}

fn verify_protocol_ownership(base_key: &str) -> Result<(), KrefError> {
    let command_key = format!(r"{base_key}\shell\open\command");
    let reg = reg_exe_path();
    let output = Command::new(&reg)
        .args(["query", &command_key, "/ve"])
        .output()
        .map_err(|e| KrefError::handler_unavailable(format!("failed to invoke reg.exe: {e}")))?;

    if !output.status.success() {
        return Ok(());
    }

    let stdout_lower = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
    if stdout_lower.contains("kref-open") {
        Ok(())
    } else {
        Err(KrefError::policy_denied(format!(
            "protocol key '{base_key}' is registered to another application; refusing to overwrite or remove it"
        )))
    }
}

fn target_registry_key() -> Result<String, KrefError> {
    if let Some(custom) = env::var_os("KREF_PROTOCOL_REG_KEY") {
        let key = custom.to_string_lossy().into_owned();
        if key.starts_with(DEFAULT_REG_KEY) && !key.contains("..") {
            return Ok(key);
        }
        return Err(KrefError::invalid(
            "KREF_PROTOCOL_REG_KEY must start with HKCU\\Software\\Classes\\kref",
        ));
    }
    Ok(DEFAULT_REG_KEY.to_owned())
}

fn locate_kref_open() -> Result<PathBuf, KrefError> {
    if let Some(custom) = env::var_os("KREF_OPEN_EXE") {
        let candidate = PathBuf::from(custom);
        if candidate.is_file() {
            return Ok(candidate);
        }
        return Err(KrefError::handler_unavailable(format!(
            "configured KREF_OPEN_EXE was not found at '{}'",
            candidate.display()
        )));
    }

    let current = env::current_exe().map_err(|e| {
        KrefError::handler_unavailable(format!("unable to determine current executable path: {e}"))
    })?;
    let dir = current
        .parent()
        .ok_or_else(|| KrefError::handler_unavailable("executable path has no parent directory"))?;
    let binary_name = if cfg!(windows) {
        "kref-open.exe"
    } else {
        "kref-open"
    };
    let sibling = dir.join(binary_name);
    if sibling.is_file() {
        return Ok(sibling);
    }

    Err(KrefError::handler_unavailable(format!(
        "companion binary '{}' was not found next to kref",
        sibling.display()
    )))
}

fn reg_exe_path() -> PathBuf {
    let system_root =
        env::var_os("SystemRoot").unwrap_or_else(|| std::ffi::OsString::from(r"C:\Windows"));
    PathBuf::from(system_root).join("System32").join("reg.exe")
}

fn run_reg(args: &[&str]) -> Result<(), KrefError> {
    let reg = reg_exe_path();
    let output = Command::new(&reg)
        .args(args)
        .output()
        .map_err(|e| KrefError::handler_unavailable(format!("failed to execute reg.exe: {e}")))?;

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(KrefError::handler_unavailable(format!(
            "reg.exe failed: {}",
            stderr.trim()
        )))
    }
}
