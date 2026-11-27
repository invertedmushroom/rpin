//! User settings: an environment variable, or the same setting in the user's
//! settings file. The format is specified in `docs/contracts/settings.md`.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::registry::RpinError;

/// The settings a file may hold, by environment variable name. A file key is
/// the name without `RPIN_`, in lower case.
const FILE_SETTINGS: [&str; 10] = [
    "RPIN_DB",
    "RPIN_SUMATRAPDF",
    "RPIN_SUMATRAPDF_ANNOTATIONS",
    "RPIN_ZATHURA",
    "RPIN_OKULAR",
    "RPIN_EVINCE",
    "RPIN_VSCODE",
    "RPIN_MPV",
    "RPIN_IMAGE_VIEWER",
    "RPIN_FILE_MANAGER",
];

/// A configured path and where it was set, for error messages.
pub(crate) struct ConfiguredPath {
    pub path: PathBuf,
    pub origin: String,
}

fn file_key(variable: &str) -> String {
    variable.trim_start_matches("RPIN_").to_ascii_lowercase()
}

fn non_empty(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// The settings file to read, and whether the user named it explicitly.
fn settings_file() -> Option<(PathBuf, bool)> {
    if let Some(explicit) = non_empty("RPIN_CONFIG") {
        return Some((explicit, true));
    }
    #[cfg(windows)]
    let directory = non_empty("LOCALAPPDATA");
    // The XDG base directory specification ignores relative values.
    #[cfg(unix)]
    let directory = non_empty("XDG_CONFIG_HOME")
        .filter(|dir| dir.is_absolute())
        .or_else(|| non_empty("HOME").map(|home| home.join(".config")));
    #[cfg(not(any(windows, unix)))]
    let directory: Option<PathBuf> = None;
    directory.map(|dir| (dir.join("rpin").join("config.toml"), false))
}

fn read_settings(file: &Path, explicit: bool) -> Result<BTreeMap<String, String>, RpinError> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(err) if err.kind() == ErrorKind::NotFound && !explicit => return Ok(BTreeMap::new()),
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return Err(RpinError::missing_file(format!(
                "settings file does not exist at '{}'",
                file.display()
            )));
        }
        Err(err) if err.kind() == ErrorKind::InvalidData => {
            return Err(RpinError::invalid(format!(
                "settings file '{}' is not UTF-8 text",
                file.display()
            )));
        }
        Err(err) => {
            return Err(RpinError::storage(format!(
                "failed to read settings file '{}': {err}",
                file.display()
            )));
        }
    };
    let settings: BTreeMap<String, String> = toml::from_str(&text).map_err(|err| {
        RpinError::invalid(format!("invalid settings file '{}': {err}", file.display()))
    })?;
    for (key, value) in &settings {
        if !FILE_SETTINGS.iter().any(|name| file_key(name) == *key) {
            let known: Vec<String> = FILE_SETTINGS.iter().map(|name| file_key(name)).collect();
            return Err(RpinError::invalid(format!(
                "unknown setting '{key}' in '{}'; the settings are {}",
                file.display(),
                known.join(", ")
            )));
        }
        if !Path::new(value).is_absolute() {
            return Err(RpinError::invalid(format!(
                "setting '{key}' in '{}' must be an absolute path, not '{value}'",
                file.display()
            )));
        }
    }
    Ok(settings)
}

/// Look up a path setting by its environment variable name.
///
/// The environment wins over the settings file, and an empty variable counts
/// as unset. The file is read only when the environment does not supply the
/// setting.
///
/// # Errors
///
/// Returns `MissingFile` (22) when `RPIN_CONFIG` names a file that does not
/// exist, `StorageError` (40) when the settings file cannot be read, and
/// `InvalidReference` (10) when it is not valid.
pub(crate) fn configured_path(variable: &str) -> Result<Option<ConfiguredPath>, RpinError> {
    if let Some(path) = non_empty(variable) {
        return Ok(Some(ConfiguredPath {
            path,
            origin: variable.to_owned(),
        }));
    }
    let Some((file, explicit)) = settings_file() else {
        return Ok(None);
    };
    let key = file_key(variable);
    Ok(read_settings(&file, explicit)?
        .remove(&key)
        .map(|value| ConfiguredPath {
            path: PathBuf::from(value),
            origin: format!("`{key}` in '{}'", file.display()),
        }))
}
