//! Windows per-user URL protocol (`HKCU\Software\Classes\rpin`) and Windows
//! Explorer context-menu registration.
//!
//! Registers the windowless `rpin-open` executable so clicking an `rpin:` link
//! in Logseq, Obsidian, VS Code, or a browser—or selecting a `Rootpin: Copy ...`
//! action in Windows Explorer—executes without flashing a console window.
//! Refuses to overwrite or remove any registry key owned by a different
//! application.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::hide_console_window;
use crate::registry::{RpinError, canonicalize_clean};

const DEFAULT_REG_KEY: &str = r"HKCU\Software\Classes\rpin";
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
        r"Directory\shell\rpin.copy.md",
        "Rootpin: Copy Folder Markdown Link",
        "capture \"%1\" --markdown --copy",
    ),
    (
        r"Directory\shell\rpin.track",
        "Rootpin: Track Folder",
        "track-folder \"%1\"",
    ),
    (
        r"Directory\Background\shell\rpin.track",
        "Rootpin: Track Current Folder",
        "track-folder \"%V\"",
    ),
];

const OBSOLETE_CONTEXT_MENU_VERBS: &[&str] = &[r"SystemFileAssociations\.pdf\shell\rpin.copy.page"];

/// Install the per-user `rpin:` protocol handler pointing to `rpin-open`.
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
    verify_command_ownership(&format!(r"{base_key}\shell\open\command"), &canonical)?;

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
    let rpin_open = canonicalize_clean(&locate_rpin_open()?).map_err(|e| {
        RpinError::handler_unavailable(format!("failed to canonicalize rpin-open: {e}"))
    })?;
    let base_key = target_registry_key()?;
    if !registry_key_exists(&base_key)? {
        return Ok(());
    }

    let command_key = format!(r"{base_key}\shell\open\command");
    verify_command_ownership_required(&command_key, &rpin_open)?;
    run_reg(&["delete", &command_key, "/ve", "/f"])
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

    let classes_root = target_classes_root()?;
    for (subkey, _, _) in CONTEXT_MENU_VERBS {
        let verb_key = format!(r"{classes_root}\{subkey}");
        if registry_key_exists(&verb_key)? {
            verify_context_verb_ownership(&verb_key, &canonical)?;
        }
    }

    cleanup_obsolete_context_menu_verbs(&classes_root, &canonical)?;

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
    let rpin_open = canonicalize_clean(&locate_rpin_open()?).map_err(|e| {
        RpinError::handler_unavailable(format!("failed to canonicalize rpin-open: {e}"))
    })?;
    let classes_root = target_classes_root()?;
    cleanup_obsolete_context_menu_verbs(&classes_root, &rpin_open)?;
    for (subkey, _, _) in CONTEXT_MENU_VERBS {
        let verb_key = format!(r"{classes_root}\{subkey}");
        if !registry_key_exists(&verb_key)? {
            continue;
        }
        verify_context_verb_ownership(&verb_key, &rpin_open)?;
        run_reg(&["delete", &verb_key, "/f"])?;
    }
    Ok(())
}

fn cleanup_obsolete_context_menu_verbs(
    classes_root: &str,
    current_rpin_open: &Path,
) -> Result<(), RpinError> {
    let current_rpin = canonicalize_clean(&env::current_exe().map_err(|e| {
        RpinError::handler_unavailable(format!("failed to locate current rpin binary: {e}"))
    })?)
    .map_err(|e| RpinError::handler_unavailable(format!("failed to canonicalize rpin: {e}")))?;
    for subkey in OBSOLETE_CONTEXT_MENU_VERBS {
        let verb_key = format!(r"{classes_root}\{subkey}");
        if !registry_key_exists(&verb_key)? {
            continue;
        }
        let command_key = format!(r"{verb_key}\command");
        verify_legacy_context_command_ownership(
            &command_key,
            &[current_rpin.as_path(), current_rpin_open],
        )?;
        run_reg(&["delete", &verb_key, "/f"])?;
    }
    Ok(())
}

fn registry_key_exists(key: &str) -> Result<bool, RpinError> {
    let reg = reg_exe_path();
    let mut cmd = Command::new(&reg);
    let status = hide_console_window(cmd.args(["query", key]))
        .output()
        .map_err(|e| RpinError::handler_unavailable(format!("failed to invoke reg.exe: {e}")))?;
    Ok(status.status.success())
}

fn verify_command_ownership(
    command_key: &str,
    expected_executable: &Path,
) -> Result<(), RpinError> {
    let reg = reg_exe_path();
    let mut cmd = Command::new(&reg);
    let output = hide_console_window(cmd.args(["query", command_key, "/ve"]))
        .output()
        .map_err(|e| RpinError::handler_unavailable(format!("failed to invoke reg.exe: {e}")))?;

    if !output.status.success() {
        return query_failure_means_absent(&output, command_key);
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let command = registry_command_value(&stdout);
    if command
        .and_then(command_executable)
        .is_some_and(|actual| executable_paths_equal(Path::new(actual), expected_executable))
    {
        Ok(())
    } else {
        Err(RpinError::policy_denied(format!(
            "registry key '{command_key}' is registered to another application; refusing to overwrite or remove it"
        )))
    }
}

fn verify_command_ownership_required(
    command_key: &str,
    expected_executable: &Path,
) -> Result<(), RpinError> {
    let reg = reg_exe_path();
    let mut cmd = Command::new(&reg);
    let output = hide_console_window(cmd.args(["query", command_key, "/ve"]))
        .output()
        .map_err(|e| RpinError::handler_unavailable(format!("failed to invoke reg.exe: {e}")))?;
    if !output.status.success() {
        return Err(RpinError::policy_denied(format!(
            "registry key '{command_key}' has no positively verified Rootpin command"
        )));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let owned = registry_command_value(&stdout)
        .and_then(command_executable)
        .is_some_and(|actual| executable_paths_equal(Path::new(actual), expected_executable));
    if owned {
        Ok(())
    } else {
        Err(RpinError::policy_denied(format!(
            "registry key '{command_key}' is registered to another application; refusing to remove it"
        )))
    }
}

fn verify_context_verb_ownership(
    verb_key: &str,
    expected_executable: &Path,
) -> Result<(), RpinError> {
    let command_key = format!(r"{verb_key}\command");
    verify_command_ownership(&command_key, expected_executable)?;

    let reg = reg_exe_path();
    let mut cmd = Command::new(&reg);
    let output = hide_console_window(cmd.args(["query", verb_key, "/s"]))
        .output()
        .map_err(|e| RpinError::handler_unavailable(format!("failed to invoke reg.exe: {e}")))?;
    if !output.status.success() {
        return Err(RpinError::policy_denied(format!(
            "registry verb '{verb_key}' could not be verified"
        )));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let key_count = stdout
        .lines()
        .filter(|line| line.trim_start().starts_with("HKEY_"))
        .count();
    let value_count = stdout
        .lines()
        .filter(|line| line.split_whitespace().any(|part| part.starts_with("REG_")))
        .count();
    if key_count != 2 || value_count != 2 {
        return Err(RpinError::policy_denied(format!(
            "registry verb '{verb_key}' contains data not owned by Rootpin; refusing to modify or remove it"
        )));
    }
    Ok(())
}

fn verify_legacy_context_command_ownership(
    command_key: &str,
    expected_executables: &[&Path],
) -> Result<(), RpinError> {
    let reg = reg_exe_path();
    let mut cmd = Command::new(&reg);
    let output = hide_console_window(cmd.args(["query", command_key, "/ve"]))
        .output()
        .map_err(|e| RpinError::handler_unavailable(format!("failed to invoke reg.exe: {e}")))?;
    if !output.status.success() {
        return query_failure_means_absent(&output, command_key);
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let command = registry_command_value(&stdout);
    let owned = command.is_some_and(|value| {
        value.contains(" capture ")
            && command_executable(value).is_some_and(|actual| {
                expected_executables
                    .iter()
                    .any(|expected| executable_paths_equal(Path::new(actual), expected))
            })
    });
    if owned {
        Ok(())
    } else {
        Err(RpinError::policy_denied(format!(
            "registry key '{command_key}' is registered to another application; refusing to overwrite or remove it"
        )))
    }
}

fn query_failure_means_absent(
    output: &std::process::Output,
    command_key: &str,
) -> Result<(), RpinError> {
    if output.status.success() {
        return Ok(());
    }
    let parent_key = command_key.strip_suffix(r"\command").unwrap_or(command_key);
    let reg = reg_exe_path();
    let mut cmd = Command::new(&reg);
    let key_query = hide_console_window(cmd.args(["query", parent_key]))
        .output()
        .map_err(|e| RpinError::handler_unavailable(format!("failed to invoke reg.exe: {e}")))?;
    if key_query.status.success() {
        return Err(RpinError::policy_denied(format!(
            "registry key '{parent_key}' exists but its command could not be verified"
        )));
    }
    let detail = format!(
        "{}{}",
        String::from_utf8_lossy(&key_query.stdout),
        String::from_utf8_lossy(&key_query.stderr)
    )
    .to_ascii_lowercase();
    if detail.contains("unable to find") || detail.contains("could not find") {
        Ok(())
    } else {
        Err(RpinError::policy_denied(format!(
            "cannot prove registry key '{parent_key}' is absent; refusing to modify it"
        )))
    }
}

fn registry_command_value(output: &str) -> Option<&str> {
    output
        .lines()
        .find_map(|line| line.split_once("REG_SZ").map(|(_, value)| value.trim()))
}

fn command_executable(command: &str) -> Option<&str> {
    let trimmed = command.trim();
    if let Some(after_quote) = trimmed.strip_prefix('"') {
        after_quote
            .split_once('"')
            .map(|(executable, _)| executable)
    } else {
        trimmed.split_whitespace().next()
    }
}

fn executable_paths_equal(left: &Path, right: &Path) -> bool {
    if cfg!(windows) {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    } else {
        left == right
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

fn reg_exe_path() -> PathBuf {
    let system_root =
        env::var_os("SystemRoot").unwrap_or_else(|| std::ffi::OsString::from(r"C:\Windows"));
    PathBuf::from(system_root).join("System32").join("reg.exe")
}

fn run_reg(args: &[&str]) -> Result<(), RpinError> {
    let reg = reg_exe_path();
    let mut cmd = Command::new(&reg);
    let output = hide_console_window(cmd.args(args))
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
