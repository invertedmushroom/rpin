use std::{io, path::Path};
use winreg::{
    HKCU, RegKey, RegValue,
    enums::{KEY_READ, KEY_WRITE, REG_OPENED_EXISTING_KEY, REG_SZ},
    transaction::Transaction,
    types::{FromRegValue, ToRegValue},
};

use super::RpinError;

mod msi;
pub(super) use msi::installer_action;

const COMMAND: &str = r"shell\open\command";
const REINSTALL_OWNER_PREFIX: &str = "Rootpin.ReinstallCommand.";
const VALUES: [(&str, &str); 2] = [("", "URL:rpin Protocol"), ("URL Protocol", "")];

fn registry_error(err: impl std::fmt::Display) -> RpinError {
    RpinError::handler_unavailable(format!("Windows registry operation failed: {err}"))
}

fn optional<T>(result: io::Result<T>) -> Result<Option<T>, RpinError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(registry_error(err)),
    }
}

fn user_subkey(key: &str) -> Result<&str, RpinError> {
    key.strip_prefix(r"HKCU\")
        .ok_or_else(|| RpinError::invalid("expected a per-user registry key"))
}

fn verify_command(
    value: &RegValue<'_>,
    executables: &[&Path],
    allowed_args: &[&str],
) -> Result<(), RpinError> {
    let text = String::from_reg_value(value).ok();
    if value.vtype == REG_SZ
        && let Some(command) = text.as_deref()
    {
        let command = command.trim();
        let parts = if let Some(quoted) = command.strip_prefix('"') {
            quoted.split_once('"')
        } else {
            Some(command.split_at(command.find(char::is_whitespace).unwrap_or(command.len())))
        };
        if let Some((path, tail)) = parts
            && executables
                .iter()
                .any(|exe| path.eq_ignore_ascii_case(&exe.to_string_lossy()))
            && (allowed_args.is_empty()
                || (tail.starts_with(char::is_whitespace) && allowed_args.contains(&tail.trim())))
        {
            return Ok(());
        }
    }
    Err(RpinError::policy_denied(
        "registry command is not owned by Rootpin",
    ))
}

pub(super) fn install(key: &str, expected: &Path, command: &str) -> Result<(), RpinError> {
    let tx = Transaction::new().map_err(registry_error)?;
    install_in(&tx, key, expected, command)?;
    tx.commit().map_err(registry_error)
}

fn install_in(
    tx: &Transaction,
    key: &str,
    expected: &Path,
    command: &str,
) -> Result<(), RpinError> {
    let (base, _) = HKCU
        .create_subkey_transacted(user_subkey(key)?, tx)
        .map_err(registry_error)?;
    let existing_verb =
        optional(base.open_subkey_transacted_with_flags(r"shell\open", tx, KEY_READ | KEY_WRITE))?;
    let (handler, disposition) = base
        .create_subkey_transacted(COMMAND, tx)
        .map_err(registry_error)?;
    if let Some(verb) = &existing_verb
        && (optional(handler.get_raw_value("DelegateExecute"))?.is_some()
            || optional(verb.get_raw_value("ExplorerCommandHandler"))?.is_some()
            || optional(verb.open_subkey_transacted("DropTarget", tx))?.is_some()
            || optional(verb.open_subkey_transacted("ddeexec", tx))?.is_some())
    {
        return Err(RpinError::policy_denied(
            "protocol verb has another opening handler",
        ));
    }
    if let Some(value) = optional(handler.get_raw_value(""))? {
        verify_command(&value, &[expected], &[])?;
    } else if let Some(verb) = existing_verb {
        let retained = if disposition == REG_OPENED_EXISTING_KEY {
            &handler
        } else {
            &verb
        };
        reclaim_command(retained, expected)?;
    }
    for (name, text) in VALUES {
        match optional(base.get_raw_value(name))? {
            None => base.set_value(name, &text).map_err(registry_error)?,
            Some(value) if value == text.to_reg_value() => {}
            Some(_) => {
                return Err(RpinError::policy_denied(
                    "protocol registration contains foreign values",
                ));
            }
        }
    }
    handler.set_value("", &command).map_err(registry_error)?;
    Ok(())
}

pub(super) fn uninstall(key: &str, expected: &Path) -> Result<(), RpinError> {
    let tx = Transaction::new().map_err(registry_error)?;
    uninstall_in(&tx, key, expected)?;
    tx.commit().map_err(registry_error)
}

fn uninstall_in(tx: &Transaction, key: &str, expected: &Path) -> Result<(), RpinError> {
    let path = user_subkey(key)?;
    let Some(base) =
        optional(HKCU.open_subkey_transacted_with_flags(path, tx, KEY_READ | KEY_WRITE))?
    else {
        return Ok(());
    };
    let handler =
        optional(base.open_subkey_transacted_with_flags(COMMAND, tx, KEY_READ | KEY_WRITE))?
            .ok_or_else(|| RpinError::policy_denied("missing owned protocol command"))?;
    let value = optional(handler.get_raw_value(""))?
        .ok_or_else(|| RpinError::policy_denied("missing owned protocol command"))?;
    verify_command(&value, &[expected], &[])?;
    handler.delete_value("").map_err(registry_error)?;
    drop(handler);
    for (name, text) in VALUES {
        if optional(base.get_raw_value(name))? == Some(text.to_reg_value()) {
            base.delete_value(name).map_err(registry_error)?;
        }
    }
    for subkey in [COMMAND, r"shell\open", "shell"] {
        if !delete_empty(&base, subkey, tx)? {
            // Keep provenance on the retained key so replacing that key invalidates it.
            if subkey != "shell" {
                let retained = base
                    .open_subkey_transacted_with_flags(subkey, tx, KEY_READ | KEY_WRITE)
                    .map_err(registry_error)?;
                remember_command(&retained, &value)?;
            }
            break;
        }
    }
    drop(base);
    delete_empty(HKCU, path, tx)?;
    Ok(())
}

fn remember_command(key: &RegKey, command: &RegValue<'_>) -> Result<(), RpinError> {
    let mut slot = 0u64;
    loop {
        let name = format!("{REINSTALL_OWNER_PREFIX}{slot}");
        if optional(key.get_raw_value(&name))?.is_none() {
            return key.set_raw_value(name, command).map_err(registry_error);
        }
        slot += 1;
    }
}

fn reclaim_command(key: &RegKey, expected: &Path) -> Result<(), RpinError> {
    for value in key.enum_values() {
        let (name, command) = value.map_err(registry_error)?;
        if name
            .strip_prefix(REINSTALL_OWNER_PREFIX)
            .is_some_and(|slot| slot.parse::<u64>().is_ok())
            && verify_command(&command, &[expected], &[]).is_ok()
        {
            return key.delete_value(name).map_err(registry_error);
        }
    }
    Err(RpinError::policy_denied(
        "existing protocol open verb has no verified Rootpin command",
    ))
}

fn delete_empty(parent: &RegKey, path: &str, tx: &Transaction) -> Result<bool, RpinError> {
    let info = parent
        .open_subkey_transacted(path, tx)
        .and_then(|k| k.query_info())
        .map_err(registry_error)?;
    if info.sub_keys != 0 || info.values != 0 {
        return Ok(false);
    }
    parent
        .delete_subkey_transacted(path, tx)
        .map_err(registry_error)?;
    Ok(true)
}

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
        r#"capture "%1\." --copy"#,
    ),
    (
        r"Directory\shell\rpin.copy.md",
        "Rootpin: Copy Folder Markdown Link",
        r#"capture "%1\." --markdown --copy"#,
    ),
    (
        r"Directory\shell\rpin.track",
        "Rootpin: Track Folder",
        r#"track-folder "%1\.""#,
    ),
    (
        r"Directory\Background\shell\rpin.track",
        "Rootpin: Track Current Folder",
        r#"track-folder "%V\.""#,
    ),
];

const OBSOLETE_PAGE: (&str, &str, &str) = (
    r"SystemFileAssociations\.pdf\shell\rpin.copy.page",
    "Rootpin: Copy PDF Page Reference...",
    "capture \"%1\" --prompt-page --markdown --copy",
);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuAction {
    Install,
    Remove,
    RemoveOwned,
}

pub(super) fn update_menu(
    classes_root: &str,
    expected: &Path,
    action: MenuAction,
) -> Result<Vec<String>, RpinError> {
    let cli = std::env::current_exe()
        .and_then(|p| crate::registry::canonicalize_clean(&p))
        .map_err(registry_error)?;
    let tx = Transaction::new().map_err(registry_error)?;
    let keys = menu_in(&tx, classes_root, expected, &cli, action)?;
    tx.commit().map_err(registry_error)?;
    Ok(keys)
}

fn menu_in(
    tx: &Transaction,
    classes_root: &str,
    expected: &Path,
    cli: &Path,
    action: MenuAction,
) -> Result<Vec<String>, RpinError> {
    let mut installed = Vec::new();
    for &(subkey, label, args) in CONTEXT_MENU_VERBS.iter().chain([&OBSOLETE_PAGE]) {
        let key = format!(r"{classes_root}\{subkey}");
        let path = user_subkey(&key)?;
        let legacy = subkey == OBSOLETE_PAGE.0;
        let install = action == MenuAction::Install && !legacy;
        let (verb, disposition) = if install {
            HKCU.create_subkey_transacted(path, tx)
                .map_err(registry_error)?
        } else {
            let Some(verb) = optional(HKCU.open_subkey_transacted(path, tx))? else {
                continue;
            };
            (verb, REG_OPENED_EXISTING_KEY)
        };
        if disposition == REG_OPENED_EXISTING_KEY {
            let owners: &[&Path] = if legacy {
                &[expected, cli]
            } else {
                &[expected]
            };
            if let Err(error) = verify_menu_verb(&verb, tx, owners, label, args, legacy) {
                if action == MenuAction::RemoveOwned
                    && error.kind == crate::reference::ErrorKind::PolicyDenied
                {
                    eprintln!("Preserved customized Explorer verb {key}: {error}");
                    continue;
                }
                return Err(error);
            }
        }
        if install {
            verb.set_value("", &label).map_err(registry_error)?;
            let (command, _) = verb
                .create_subkey_transacted("command", tx)
                .map_err(registry_error)?;
            command
                .set_value("", &format!("\"{}\" {args}", expected.display()))
                .map_err(registry_error)?;
            installed.push(key);
        } else {
            drop(verb);
            HKCU.delete_subkey_transacted(format!(r"{path}\command"), tx)
                .map_err(registry_error)?;
            HKCU.delete_subkey_transacted(path, tx)
                .map_err(registry_error)?;
        }
    }
    Ok(installed)
}

fn verify_menu_verb(
    verb: &RegKey,
    tx: &Transaction,
    owners: &[&Path],
    label: &str,
    args: &str,
    allow_missing_label: bool,
) -> Result<(), RpinError> {
    let foreign = || RpinError::policy_denied("Explorer verb contains data not owned by Rootpin");
    let info = verb.query_info().map_err(registry_error)?;
    let owned_label = match optional(verb.get_raw_value(""))? {
        Some(stored) => info.values == 1 && stored == label.to_reg_value(),
        None => info.values == 0 && allow_missing_label,
    };
    if info.sub_keys != 1 || !owned_label {
        return Err(foreign());
    }
    let command = optional(verb.open_subkey_transacted("command", tx))?.ok_or_else(foreign)?;
    let info = command.query_info().map_err(registry_error)?;
    if info.sub_keys != 0 || info.values != 1 {
        return Err(foreign());
    }
    let value = optional(command.get_raw_value(""))?.ok_or_else(foreign)?;
    // Earlier directory verbs quoted the placeholder without a trailing \. component.
    let previous_args = args.replace(r#"\.""#, "\"");
    verify_command(&value, owners, &[args, &previous_args])
}
