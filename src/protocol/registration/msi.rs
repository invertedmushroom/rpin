//! Apply selected MSI features together. Keep their undo record in the same
//! registry transaction so a later Windows Installer failure can restore them.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use winreg::enums::{KEY_READ, KEY_WRITE, REG_SZ};
use winreg::{HKCU, RegValue, transaction::Transaction};

use super::{
    CONTEXT_MENU_VERBS, MenuAction, OBSOLETE_PAGE, REINSTALL_OWNER_PREFIX, RpinError, delete_empty,
    install_in, menu_in, optional, registry_error, uninstall_in,
};

type Values = BTreeMap<String, (u32, Vec<u8>)>;

#[derive(Serialize, Deserialize)]
struct Change {
    key: String,
    before: Option<Values>,
    after: Option<Values>,
}

// Only these keys can be created or pruned by a registration operation.
// Ancestor keys need an existence check only. Foreign sibling trees stay opaque.
fn watched_keys(links: bool, explorer: bool) -> BTreeMap<String, bool> {
    let mut keys = BTreeMap::new();
    let mut watch = |path: String| {
        let mut parent = path.as_str();
        while let Some((ancestor, _)) = parent.rsplit_once('\\') {
            keys.entry(ancestor.to_owned()).or_insert(false);
            parent = ancestor;
        }
        keys.insert(path, true);
    };
    if links {
        for path in ["rpin", r"rpin\shell\open", r"rpin\shell\open\command"] {
            watch(path.to_owned());
        }
    }
    if explorer {
        for (path, _, _) in CONTEXT_MENU_VERBS.iter().chain([&OBSOLETE_PAGE]) {
            watch((*path).to_owned());
            watch(format!(r"{path}\command"));
        }
    }
    keys
}

fn owned_name(name: &str) -> bool {
    name.is_empty()
        || name == "URL Protocol"
        || name
            .strip_prefix(REINSTALL_OWNER_PREFIX)
            .is_some_and(|slot| slot.parse::<u64>().is_ok())
}

fn read_key(tx: &Transaction, path: &str, read_values: bool) -> Result<Option<Values>, RpinError> {
    let Some(key) = optional(HKCU.open_subkey_transacted(path, tx))? else {
        return Ok(None);
    };
    let mut values = Values::new();
    if read_values {
        for item in key.enum_values() {
            let (name, value) = item.map_err(registry_error)?;
            if owned_name(&name) {
                values.insert(name, (value.vtype as u32, value.bytes.into_owned()));
            }
        }
    }
    Ok(Some(values))
}

fn restore(tx: &Transaction, classes: &str, changes: &[Change]) -> Result<(), RpinError> {
    let allowed = watched_keys(true, true);
    // Validate the whole receipt before undoing any part. A concurrent change
    // of owner must survive rollback just as it would an ordinary uninstall.
    for change in changes {
        let path = format!(r"{classes}\{}", change.key);
        let read_values = allowed
            .get(&change.key)
            .ok_or_else(|| RpinError::invalid("invalid MSI undo key"))?;
        if change.before == change.after
            || [&change.before, &change.after]
                .into_iter()
                .flatten()
                .any(|values| values.keys().any(|name| !read_values || !owned_name(name)))
        {
            return Err(RpinError::invalid("invalid MSI undo values"));
        }
        if read_key(tx, &path, *read_values)? != change.after {
            return Err(RpinError::policy_denied(
                "desktop registration changed during MSI rollback",
            ));
        }
    }
    for change in changes {
        let Some(before) = &change.before else {
            continue;
        };
        let (key, _) = HKCU
            .create_subkey_transacted(format!(r"{classes}\{}", change.key), tx)
            .map_err(registry_error)?;
        if let Some(after) = &change.after {
            for name in after.keys().filter(|name| !before.contains_key(*name)) {
                key.delete_value(name).map_err(registry_error)?;
            }
        }
        for (name, value) in before {
            if change.after.as_ref().and_then(|after| after.get(name)) == Some(value) {
                continue;
            }
            if !owned_name(name) || value.0 != REG_SZ as u32 {
                return Err(RpinError::invalid("invalid MSI undo value"));
            }
            key.set_raw_value(
                name,
                &RegValue {
                    vtype: REG_SZ,
                    bytes: value.1.as_slice().into(),
                },
            )
            .map_err(registry_error)?;
        }
    }
    for change in changes.iter().rev().filter(|c| c.before.is_none()) {
        let path = format!(r"{classes}\{}", change.key);
        // Preserve any unrelated subkeys or values added in the meantime.
        if let Some(key) =
            optional(HKCU.open_subkey_transacted_with_flags(&path, tx, KEY_READ | KEY_WRITE))?
        {
            let added = change
                .after
                .as_ref()
                .ok_or_else(|| RpinError::invalid("invalid MSI undo record"))?;
            for name in added.keys() {
                key.delete_value(name).map_err(registry_error)?;
            }
            drop(key);
            delete_empty(HKCU, &path, tx)?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Selection {
    Keep,
    Install,
    Remove,
}

impl Selection {
    fn parse(s: &str) -> Result<Self, RpinError> {
        match s {
            "keep" => Ok(Self::Keep),
            "install" => Ok(Self::Install),
            "remove" => Ok(Self::Remove),
            _ => Err(RpinError::invalid("invalid MSI feature action")),
        }
    }
}

fn apply(
    tx: &Transaction,
    classes: &str,
    helper: &Path,
    links: Selection,
    explorer: Selection,
) -> Result<Vec<Change>, RpinError> {
    if !helper.is_absolute() || helper.file_name() != Some("rpin-open.exe".as_ref()) {
        return Err(RpinError::invalid("invalid MSI launcher path"));
    }
    let helper = match crate::registry::canonicalize_clean(helper) {
        Ok(path) => path,
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                && links != Selection::Install
                && explorer != Selection::Install =>
        {
            helper.to_owned()
        }
        Err(error) => return Err(registry_error(error)),
    };
    let keys = watched_keys(links != Selection::Keep, explorer != Selection::Keep);
    let snapshot =
        |(key, values): (&String, &bool)| read_key(tx, &format!(r"{classes}\{key}"), *values);
    let before = keys.iter().map(snapshot).collect::<Result<Vec<_>, _>>()?;
    let base = format!(r"HKCU\{classes}");
    let protocol = format!(r"{base}\rpin");
    match links {
        Selection::Install => install_in(
            tx,
            &protocol,
            &helper,
            &format!("\"{}\" \"%1\"", helper.display()),
        )?,
        Selection::Remove => {
            if let Err(error) = uninstall_in(tx, &protocol, &helper) {
                if error.kind != crate::reference::ErrorKind::PolicyDenied {
                    return Err(error);
                }
                eprintln!("Preserved the current rpin: handler: {error}");
            }
        }
        Selection::Keep => {}
    }
    let menu = match explorer {
        Selection::Install => Some(MenuAction::Install),
        Selection::Remove => Some(MenuAction::RemoveOwned),
        Selection::Keep => None,
    };
    if let Some(action) = menu {
        menu_in(
            tx,
            &base,
            &helper,
            &helper.with_file_name("rpin.exe"),
            action,
        )?;
    }
    let mut changes = Vec::new();
    for (entry, before) in keys.iter().zip(before) {
        let after = snapshot(entry)?;
        if before != after {
            changes.push(Change {
                key: entry.0.clone(),
                before,
                after,
            });
        }
    }
    Ok(changes)
}

pub(in crate::protocol) fn installer_action(args: &[String]) -> Result<(), RpinError> {
    let [mode, family, product, rest @ ..] = args else {
        return Err(RpinError::usage("invalid MSI action"));
    };
    let (classes, state) = match family.as_str() {
        "Rootpin" => (r"Software\Classes", r"Software\Rootpin\Installer"),
        "Rootpin MSI Test" => (
            r"Software\Classes\rpin-msi-test",
            r"Software\Rootpin MSI Test\Installer",
        ),
        _ => return Err(RpinError::invalid("invalid MSI family")),
    };
    if product.len() != 38
        || !product.starts_with('{')
        || !product.ends_with('}')
        || !product[1..37]
            .bytes()
            .all(|b| b.is_ascii_hexdigit() || b == b'-')
    {
        return Err(RpinError::invalid("invalid MSI product code"));
    }
    // One value per serialized MSI transaction. Keep the receipt separate
    // from MSI's component keypaths, which may disappear before rollback.
    let receipt = format!("Undo.{product}");
    let tx = Transaction::new().map_err(registry_error)?;
    match (mode.as_str(), rest) {
        ("check", []) => {
            if let Some(key) = optional(HKCU.open_subkey_transacted(state, &tx))?
                && optional(key.get_raw_value(&receipt))?.is_some()
            {
                return Err(RpinError::policy_denied(
                    "an unfinished MSI registration transaction exists",
                ));
            }
        }
        ("apply", [helper, links, explorer]) => {
            let (key, _) = HKCU
                .create_subkey_transacted(state, &tx)
                .map_err(registry_error)?;
            if optional(key.get_raw_value(&receipt))?.is_some() {
                return Err(RpinError::policy_denied(
                    "an unfinished MSI registration transaction exists",
                ));
            }
            let changes = apply(
                &tx,
                classes,
                Path::new(helper),
                Selection::parse(links)?,
                Selection::parse(explorer)?,
            )?;
            let json = serde_json::to_string(&changes).map_err(registry_error)?;
            key.set_value(&receipt, &json).map_err(registry_error)?;
        }
        ("rollback" | "finish", []) => {
            let Some(key) =
                optional(HKCU.open_subkey_transacted_with_flags(state, &tx, KEY_READ | KEY_WRITE))?
            else {
                return Ok(());
            };
            let Some(json): Option<String> = optional(key.get_value(&receipt))? else {
                return Ok(());
            };
            if mode == "rollback" {
                let changes: Vec<Change> = serde_json::from_str(&json).map_err(registry_error)?;
                restore(&tx, classes, &changes)?;
            }
            key.delete_value(&receipt).map_err(registry_error)?;
            drop(key);
            delete_empty(HKCU, state, &tx)?;
        }
        _ => return Err(RpinError::usage("invalid MSI action")),
    }
    tx.commit().map_err(registry_error)
}
