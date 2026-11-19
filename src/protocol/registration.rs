use std::{io, path::Path};
use winreg::{
    HKCU, RegKey, RegValue,
    enums::{KEY_READ, KEY_WRITE, REG_OPENED_EXISTING_KEY, REG_SZ},
    transaction::Transaction,
    types::{FromRegValue, ToRegValue},
};

use super::{RpinError, command_executable, executable_paths_equal};

const COMMAND: &str = r"shell\open\command";
const REINSTALL_OWNER_PREFIX: &str = "Rootpin.ReinstallCommand.";
const VALUES: [(&str, &str); 2] = [("", "URL:rpin Protocol"), ("URL Protocol", "")];

fn registry_error(err: impl std::fmt::Display) -> RpinError {
    RpinError::handler_unavailable(format!("protocol registry operation failed: {err}"))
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

fn verify_command(value: &RegValue<'_>, expected: &Path) -> Result<(), RpinError> {
    if value.vtype == REG_SZ
        && String::from_reg_value(value)
            .ok()
            .as_deref()
            .and_then(command_executable)
            .is_some_and(|path| executable_paths_equal(Path::new(path), expected))
    {
        Ok(())
    } else {
        Err(RpinError::policy_denied(
            "protocol command is registered to another application",
        ))
    }
}

pub(super) fn install(key: &str, expected: &Path, command: &str) -> Result<(), RpinError> {
    let tx = Transaction::new().map_err(registry_error)?;
    let (base, _) = HKCU
        .create_subkey_transacted(user_subkey(key)?, &tx)
        .map_err(registry_error)?;
    let existing_verb =
        optional(base.open_subkey_transacted_with_flags(r"shell\open", &tx, KEY_READ | KEY_WRITE))?;
    let (handler, disposition) = base
        .create_subkey_transacted(COMMAND, &tx)
        .map_err(registry_error)?;
    if let Some(verb) = &existing_verb
        && (optional(handler.get_raw_value("DelegateExecute"))?.is_some()
            || optional(verb.get_raw_value("ExplorerCommandHandler"))?.is_some()
            || optional(verb.open_subkey_transacted("DropTarget", &tx))?.is_some()
            || optional(verb.open_subkey_transacted("ddeexec", &tx))?.is_some())
    {
        return Err(RpinError::policy_denied(
            "protocol verb has another opening handler",
        ));
    }
    if let Some(value) = optional(handler.get_raw_value(""))? {
        verify_command(&value, expected)?;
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
    tx.commit().map_err(registry_error)
}

pub(super) fn uninstall(key: &str, expected: &Path) -> Result<(), RpinError> {
    let path = user_subkey(key)?;
    let tx = Transaction::new().map_err(registry_error)?;
    let Some(base) =
        optional(HKCU.open_subkey_transacted_with_flags(path, &tx, KEY_READ | KEY_WRITE))?
    else {
        return Ok(());
    };
    let handler =
        optional(base.open_subkey_transacted_with_flags(COMMAND, &tx, KEY_READ | KEY_WRITE))?
            .ok_or_else(|| RpinError::policy_denied("missing owned protocol command"))?;
    let value = optional(handler.get_raw_value(""))?
        .ok_or_else(|| RpinError::policy_denied("missing owned protocol command"))?;
    verify_command(&value, expected)?;
    handler.delete_value("").map_err(registry_error)?;
    drop(handler);
    for (name, text) in VALUES {
        if optional(base.get_raw_value(name))? == Some(text.to_reg_value()) {
            base.delete_value(name).map_err(registry_error)?;
        }
    }
    for subkey in [COMMAND, r"shell\open", "shell"] {
        if !delete_empty(&base, subkey, &tx)? {
            // Keep provenance on the retained key so replacing that key invalidates it.
            if subkey != "shell" {
                let retained = base
                    .open_subkey_transacted_with_flags(subkey, &tx, KEY_READ | KEY_WRITE)
                    .map_err(registry_error)?;
                remember_command(&retained, &value)?;
            }
            break;
        }
    }
    drop(base);
    delete_empty(HKCU, path, &tx)?;
    tx.commit().map_err(registry_error)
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
            && verify_command(&command, expected).is_ok()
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
