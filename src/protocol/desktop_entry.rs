//! Per-user freedesktop registration of the `rpin:` scheme handler.
//!
//! A desktop entry declares the handler and `mimeapps.list` makes it the
//! default, which is what `xdg-mime default` writes. Both files are edited
//! directly so that install needs no extra tool and uninstall can remove
//! exactly what install added.

use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::RpinError;

const ENTRY_NAME: &str = "rpin-open.desktop";
const SCHEME_TYPE: &str = "x-scheme-handler/rpin";
const DEFAULTS_SECTION: &str = "[Default Applications]";

pub(super) fn io_error(action: &str, path: &Path, err: &std::io::Error) -> RpinError {
    RpinError::handler_unavailable(format!("failed to {action} '{}': {err}", path.display()))
}

pub(super) fn base_dir(variable: &str, home_relative: &[&str]) -> Result<PathBuf, RpinError> {
    // The XDG base directory specification ignores relative values.
    if let Some(dir) = env::var_os(variable).map(PathBuf::from)
        && dir.is_absolute()
    {
        return Ok(dir);
    }
    let home = env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .ok_or_else(|| {
            RpinError::handler_unavailable(format!(
                "cannot locate the desktop configuration; set HOME or {variable}"
            ))
        })?;
    let mut dir = PathBuf::from(home);
    dir.extend(home_relative);
    Ok(dir)
}

fn entry_path() -> Result<PathBuf, RpinError> {
    Ok(base_dir("XDG_DATA_HOME", &[".local", "share"])?
        .join("applications")
        .join(ENTRY_NAME))
}

fn defaults_path() -> Result<PathBuf, RpinError> {
    Ok(base_dir("XDG_CONFIG_HOME", &[".config"])?.join("mimeapps.list"))
}

fn exec_command(handler: &Path) -> Result<String, RpinError> {
    // xdg-open runs the first word of Exec, and no quoting form works for it and gio alike.
    handler
        .to_str()
        .filter(|path| {
            path.chars()
                .all(|c| c.is_alphanumeric() || "/._-+@,".contains(c))
        })
        .map(|path| format!("{path} %u"))
        .ok_or_else(|| {
            RpinError::invalid(format!(
                "desktop launchers cannot run rpin-open at '{}'; install it under a path made of letters, digits, and / . _ - + @ ,",
                handler.display()
            ))
        })
}

fn entry_text(command: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Rootpin\nComment=Open rpin: references\n\
         Exec={command}\nMimeType={SCHEME_TYPE};\nNoDisplay=true\nTerminal=false\n"
    )
}

fn read_optional(path: &Path) -> Result<Option<String>, RpinError> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(io_error("read", path, &err)),
    }
}

/// Where the scheme's default sits in a `mimeapps.list`.
struct SchemeDefault<'a> {
    lines: Vec<&'a str>,
    section: Option<usize>,
    assigned: Option<(usize, &'a str)>,
}

impl<'a> SchemeDefault<'a> {
    fn parse(text: &'a str) -> Self {
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let mut section = None;
        let mut assigned = None;
        let mut in_defaults = false;
        for (index, raw) in lines.iter().enumerate() {
            let line = raw.trim();
            if line.starts_with('[') {
                in_defaults = line == DEFAULTS_SECTION;
                if in_defaults && section.is_none() {
                    section = Some(index);
                }
            } else if in_defaults
                && assigned.is_none()
                && let Some((key, value)) = line.split_once('=')
                && key.trim() == SCHEME_TYPE
            {
                assigned = Some((index, value.trim()));
            }
        }
        Self {
            lines,
            section,
            assigned,
        }
    }

    fn with_handler(&self) -> String {
        let assignment = format!("{SCHEME_TYPE}={ENTRY_NAME}\n");
        let mut text = String::new();
        for (index, line) in self.lines.iter().enumerate() {
            text.push_str(line);
            if self.section == Some(index) {
                if !line.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(&assignment);
            }
        }
        if self.section.is_none() {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(DEFAULTS_SECTION);
            text.push('\n');
            text.push_str(&assignment);
        }
        text
    }

    fn without_line(&self, removed: usize) -> String {
        let mut text = String::new();
        for (index, line) in self.lines.iter().enumerate() {
            if index != removed {
                text.push_str(line);
            }
        }
        text
    }
}

/// Replace `path` in one step so a failed write cannot truncate the user's file.
fn write_file(path: &Path, text: &str) -> Result<(), RpinError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| io_error("create", parent, &err))?;
    }
    // Renaming over a symlink would replace the link, so target the file it names.
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut staged = target.clone().into_os_string();
    staged.push(".rpin-new");
    let staged = PathBuf::from(staged);
    let replace = || {
        fs::write(&staged, text)?;
        if let Ok(existing) = fs::metadata(&target) {
            fs::set_permissions(&staged, existing.permissions())?;
        }
        fs::rename(&staged, &target)
    };
    replace().map_err(|err| {
        let _ = fs::remove_file(&staged);
        io_error("write", path, &err)
    })
}

fn is_this_entry(assigned: &str) -> bool {
    assigned.trim_end_matches(';') == ENTRY_NAME
}

/// An existing entry belongs to this installation only if it launches `handler`.
fn check_entry_owner(path: &Path, handler: &Path) -> Result<(), RpinError> {
    let Some(existing) = read_optional(path)? else {
        return Ok(());
    };
    let registered = existing
        .lines()
        .find_map(|line| line.strip_prefix("Exec="))
        .and_then(|command| command.split_whitespace().next())
        .unwrap_or_default();
    if Path::new(registered) == handler {
        return Ok(());
    }
    Err(RpinError::policy_denied(format!(
        "desktop entry '{}' launches '{registered}', not '{}'",
        path.display(),
        handler.display()
    )))
}

pub(super) fn install(handler: &Path) -> Result<String, RpinError> {
    let command = exec_command(handler)?;
    let entry_path = entry_path()?;
    let defaults_path = defaults_path()?;
    let defaults_text = read_optional(&defaults_path)?.unwrap_or_default();
    let defaults = SchemeDefault::parse(&defaults_text);

    check_entry_owner(&entry_path, handler)?;
    if let Some((_, assigned)) = defaults.assigned
        && !is_this_entry(assigned)
    {
        return Err(RpinError::policy_denied(format!(
            "rpin: links are assigned to '{assigned}' in '{}'",
            defaults_path.display()
        )));
    }

    write_file(&entry_path, &entry_text(&command))?;
    if defaults.assigned.is_none() {
        write_file(&defaults_path, &defaults.with_handler())?;
    }
    Ok(command)
}

pub(super) fn uninstall(handler: &Path) -> Result<(), RpinError> {
    let entry_path = entry_path()?;
    let defaults_path = defaults_path()?;
    check_entry_owner(&entry_path, handler)?;
    if let Some(text) = read_optional(&defaults_path)? {
        let defaults = SchemeDefault::parse(&text);
        // A different default was chosen by the user and stays in place.
        if let Some((index, assigned)) = defaults.assigned
            && is_this_entry(assigned)
        {
            write_file(&defaults_path, &defaults.without_line(index))?;
        }
    }
    match fs::remove_file(&entry_path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(io_error("remove", &entry_path, &err)),
    }
}
