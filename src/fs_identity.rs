//! Identify filesystem entries without opening their contents.

use std::{io, path::Path};

#[cfg(unix)]
pub(crate) type FileIdentity = (u64, u64);

#[cfg(unix)]
pub(crate) fn identity(path: &Path) -> io::Result<FileIdentity> {
    use std::os::unix::fs::MetadataExt;
    let metadata = path.metadata()?;
    Ok((metadata.dev(), metadata.ino()))
}

#[cfg(not(unix))]
pub(crate) type FileIdentity = same_file::Handle;

#[cfg(windows)]
pub(crate) fn identity(path: &Path) -> io::Result<FileIdentity> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

    let file = std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    same_file::Handle::from_file(file)
}

#[cfg(not(any(windows, unix)))]
pub(crate) fn identity(path: &Path) -> io::Result<FileIdentity> {
    same_file::Handle::from_path(path)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{process::Command, sync::mpsc, thread, time::Duration};

    #[test]
    fn identifies_a_named_pipe_without_a_writer() {
        let dir = tempfile::tempdir().unwrap();
        let pipe = dir.path().join("pipe");
        assert!(
            Command::new("mkfifo")
                .arg(&pipe)
                .status()
                .unwrap()
                .success()
        );
        let (send, receive) = mpsc::channel();
        thread::spawn(move || send.send(identity(&pipe)).unwrap());
        receive
            .recv_timeout(Duration::from_secs(5))
            .expect("identity lookup blocked")
            .unwrap();
    }
}
