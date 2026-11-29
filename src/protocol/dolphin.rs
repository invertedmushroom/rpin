//! Per-user Dolphin service menu for capture through rpin-open.

use std::fs::{self, Permissions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::RpinError;
use super::desktop_entry::{base_dir, io_error};

fn exec_argument(handler: &Path) -> Result<String, RpinError> {
    let path = handler
        .to_str()
        .filter(|path| !path.chars().any(char::is_control))
        // KIO resolves the program before expanding field codes and skips tokens containing '='.
        .filter(|path| !path.contains(['%', '=']))
        .ok_or_else(|| {
            RpinError::invalid(format!(
                "Dolphin cannot use rpin-open at '{}'; use a UTF-8 path without control characters, '%' or '='",
                handler.display()
            ))
        })?;
    // Encode the quoted Exec argument, including the desktop entry's own backslash escaping.
    let mut executable = String::from("\"");
    for c in path.chars() {
        match c {
            '\\' => executable.push_str(r"\\\\"),
            '$' | '`' => {
                executable.push_str(r"\\");
                executable.push(c);
            }
            _ => executable.push(c),
        }
    }
    executable.push('"');
    Ok(executable)
}

fn menus(handler: &Path) -> Result<[(PathBuf, String); 2], RpinError> {
    let directory = base_dir("XDG_DATA_HOME", &[".local", "share"])?.join("kio/servicemenus");
    let executable = exec_argument(handler)?;
    let copy = format!(
        "[Desktop Entry]\nType=Service\nName=Rootpin\n\
         MimeType=application/octet-stream;inode/directory;\n\
         X-KDE-Protocols=file\nX-KDE-RequiredNumberOfUrls=1\nX-KDE-Submenu=Rootpin\n\
         Actions=copyUri;copyMarkdown;\n\
         \n[Desktop Action copyUri]\nName=Copy Reference\nIcon=insert-link\n\
         Exec={executable} capture %f --copy\n\
         \n[Desktop Action copyMarkdown]\nName=Copy Markdown Link\nIcon=edit-copy\n\
         Exec={executable} capture %f --markdown --copy\n"
    );
    let track = format!(
        "[Desktop Entry]\nType=Service\nName=Rootpin Track Folder\n\
         MimeType=inode/directory;\n\
         X-KDE-Protocols=file\nX-KDE-RequiredNumberOfUrls=1\nX-KDE-Submenu=Rootpin\n\
         Actions=trackRootpinFolder;\n\
         \n[Desktop Action trackRootpinFolder]\nName=Track Folder\nIcon=folder-new\n\
         Exec={executable} track-folder %f\n"
    );
    Ok([
        (directory.join("rootpin.desktop"), copy),
        (directory.join("rootpin-track-folder.desktop"), track),
    ])
}

fn owned_menu_permissions(path: &Path, text: &str) -> Result<Option<Permissions>, RpinError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(io_error("inspect", path, &err)),
    };
    if metadata.is_file()
        && fs::read(path).map_err(|err| io_error("read", path, &err))? == text.as_bytes()
    {
        return Ok(Some(metadata.permissions()));
    }
    Err(RpinError::policy_denied(format!(
        "Dolphin service menu '{}' differs from the Rootpin menu for this executable",
        path.display()
    )))
}

fn install_menu(
    path: &Path,
    text: &str,
    permissions: Option<Permissions>,
) -> Result<(), RpinError> {
    let directory = path.parent().expect("service menu has a parent directory");
    fs::create_dir_all(directory).map_err(|err| io_error("create directory", directory, &err))?;
    if let Some(mut permissions) = permissions {
        if permissions.mode() & 0o100 == 0 {
            permissions.set_mode(permissions.mode() | 0o100);
            fs::set_permissions(path, permissions)
                .map_err(|err| io_error("make executable", path, &err))?;
        }
        return Ok(());
    }

    let mut staged =
        tempfile::NamedTempFile::new_in(directory).map_err(|err| io_error("stage", path, &err))?;
    staged
        .write_all(text.as_bytes())
        .map_err(|err| io_error("write", path, &err))?;
    staged
        .as_file()
        .set_permissions(Permissions::from_mode(0o700))
        .map_err(|err| io_error("make executable", path, &err))?;
    if let Err(err) = staged.persist_noclobber(path)
        && (err.error.kind() != ErrorKind::AlreadyExists
            || owned_menu_permissions(path, text)?.is_none())
    {
        return Err(io_error("install", path, &err.error));
    }
    Ok(())
}

fn checked_menus(handler: &Path) -> Result<Vec<(PathBuf, String, Option<Permissions>)>, RpinError> {
    menus(handler)?
        .into_iter()
        .map(|(path, text)| {
            let permissions = owned_menu_permissions(&path, &text)?;
            Ok((path, text, permissions))
        })
        .collect()
}

pub(super) fn install(handler: &Path) -> Result<Vec<String>, RpinError> {
    checked_menus(handler)?
        .into_iter()
        .map(|(path, text, permissions)| {
            install_menu(&path, &text, permissions)?;
            Ok(path.display().to_string())
        })
        .collect()
}

pub(super) fn uninstall(handler: &Path) -> Result<(), RpinError> {
    for (path, _, permissions) in checked_menus(handler)? {
        if permissions.is_none() {
            continue;
        }
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(io_error("remove", &path, &err)),
        }
    }
    Ok(())
}
