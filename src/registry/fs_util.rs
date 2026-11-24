//! Filesystem containment, SHA-256 hashing, fragment validation, and timestamp
//! helpers shared across registry operations.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use sha2::{Digest, Sha256};

use super::RpinError;
use crate::fs_identity::identity;
use crate::reference::Fragment;

/// Canonicalize a registry path, retaining the Windows UNC namespace internally.
///
/// # Errors
///
/// Returns an `std::io::Error` if the path cannot be canonicalized.
pub fn canonicalize_clean(path: &Path) -> std::io::Result<PathBuf> {
    let canonical = fs::canonicalize(path)?;
    #[cfg(windows)]
    let canonical = normalize_windows_path(canonical);
    Ok(canonical)
}

#[cfg(windows)]
fn normalize_windows_path(canonical: PathBuf) -> PathBuf {
    // Windows returns a bare verbatim UNC prefix for a share root. Its
    // children have a RootDir component after that prefix in Rust paths.
    let mut parts = canonical.components();
    if let Some(Component::Prefix(prefix)) = parts.next()
        && matches!(prefix.kind(), std::path::Prefix::VerbatimUNC(_, _))
        && parts.next().is_none()
    {
        let mut root = canonical.into_os_string();
        root.push(r"\");
        return PathBuf::from(root);
    }
    if let Some(raw) = canonical.to_str()
        && let Some(stripped) = raw.strip_prefix(r"\\?\")
        && !stripped.starts_with(r"UNC\")
    {
        return PathBuf::from(stripped);
    }
    canonical
}

/// Format ordinary UNC paths for callers and the Windows shell after verification.
#[must_use]
pub fn external_path(path: String) -> String {
    #[cfg(windows)]
    if let Some(share_path) = path.strip_prefix(r"\\?\UNC\") {
        let ordinary = format!(r"\\{share_path}");
        // Legacy shell paths must fit MAX_PATH including NUL. Verbatim components
        // ending in a dot or space can name a different file under Win32 parsing.
        if ordinary.encode_utf16().count() < 260
            && !share_path
                .split('\\')
                .any(|part| part.ends_with(['.', ' ']))
            && std::path::absolute(&ordinary).is_ok_and(|full| full == Path::new(&ordinary))
        {
            return ordinary;
        }
    }
    path
}

fn components_equal(left: Component<'_>, right: Component<'_>) -> bool {
    let left_str = left.as_os_str().to_string_lossy();
    let right_str = right.as_os_str().to_string_lossy();
    if cfg!(windows) {
        left_str.to_lowercase() == right_str.to_lowercase()
    } else {
        left_str == right_str
    }
}

/// Check whether two paths refer to the same accessible filesystem entry
/// (same volume/device and file index/inode).
pub(crate) fn same_filesystem_entry(left: &Path, right: &Path) -> bool {
    identity(left).is_ok_and(|id| identity(right).is_ok_and(|other| id == other))
}

/// Check whether `target` lies inside (or equals) `root`, verifying OS
/// filesystem identity when `root` is accessible on disk.
#[must_use]
pub fn path_is_within(target: &Path, root: &Path) -> bool {
    if let Ok(root_id) = identity(root) {
        return target
            .ancestors()
            .any(|ancestor| identity(ancestor).is_ok_and(|id| id == root_id));
    }
    relative_components_within(target, root).is_some()
}

pub(crate) fn relative_components_within(target: &Path, root: &Path) -> Option<Vec<String>> {
    let mut target_iter = target.components();
    for root_comp in root.components() {
        let target_comp = target_iter.next()?;
        if !components_equal(target_comp, root_comp) {
            return None;
        }
    }
    let mut relative = Vec::new();
    for comp in target_iter {
        match comp {
            Component::Normal(os) => relative.push(os.to_string_lossy().into_owned()),
            _ => return None,
        }
    }
    Some(relative)
}

pub(crate) fn join_relative(root: &Path, relative_path: &str) -> PathBuf {
    let mut full = root.to_path_buf();
    for segment in relative_path.split('/') {
        if !segment.is_empty() {
            full.push(segment);
        }
    }
    full
}

fn encode_sha256_hex(digest: &[u8]) -> String {
    let mut hex = String::with_capacity(64);
    for byte in digest {
        write!(&mut hex, "{byte:02x}").expect("writing to String cannot fail");
    }
    hex
}

pub(crate) fn compute_bytes_sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    encode_sha256_hex(&hasher.finalize())
}

pub(crate) fn compute_file_sha256(path: &Path) -> Result<(String, u64), RpinError> {
    let file = File::open(path).map_err(|e| {
        RpinError::missing_file(format!("unable to open file '{}': {e}", path.display()))
    })?;
    sha256_reader(file)
        .map_err(|e| RpinError::missing_file(format!("error reading '{}': {e}", path.display())))
}

pub(crate) fn sha256_reader(mut file: impl Read) -> std::io::Result<(String, u64)> {
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 8192];
    let mut total_bytes: u64 = 0;
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
        total_bytes += u64::try_from(count).unwrap_or(0);
    }
    Ok((encode_sha256_hex(&hasher.finalize()), total_bytes))
}

pub(crate) fn validate_file_fragment(
    path: &Path,
    fragment: Option<&Fragment>,
) -> Result<Option<crate::pdf::MatchedAnnotation>, RpinError> {
    match fragment {
        Some(Fragment::PdfPage { page }) => crate::pdf::validate_page(path, *page),
        Some(Fragment::PdfAnnotation { page, fingerprint }) => {
            return crate::pdf::inspect_annotation(path, *page, fingerprint).map(Some);
        }
        Some(Fragment::Lines { start, end }) => validate_line_fragment(path, *start, *end),
        Some(Fragment::ImageRegion {
            x,
            y,
            width,
            height,
        }) => crate::opener::validate_image_region_fragment(path, *x, *y, *width, *height),
        _ => Ok(()),
    }?;
    Ok(None)
}

pub(crate) fn validate_line_fragment(path: &Path, start: u32, end: u32) -> Result<(), RpinError> {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
    {
        return Err(RpinError::unsupported(
            "PDF assets support #page=N and #annot=<id> fragments",
        ));
    }
    let file = File::open(path).map_err(|_| {
        RpinError::missing_file(format!("unable to open file '{}'", path.display()))
    })?;
    validate_line_reader(file, start, end)
}

pub(crate) fn validate_line_reader(
    mut file: impl Read,
    start: u32,
    end: u32,
) -> Result<(), RpinError> {
    let mut buffer = [0u8; 8192];
    let mut newlines: u64 = 0;
    let mut last_byte: u8 = b'\n';
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|e| RpinError::missing_file(format!("error reading lines: {e}")))?;
        if count == 0 {
            break;
        }
        for &b in &buffer[..count] {
            if b == b'\n' {
                newlines += 1;
            }
        }
        if newlines >= u64::from(end) {
            return Ok(());
        }
        last_byte = buffer[count - 1];
    }
    let line_count = newlines + u64::from(last_byte != b'\n');
    if u64::from(end) > line_count {
        return Err(RpinError::missing_file(format!(
            "line range L{start}-L{end} exceeds file length ({line_count} lines)"
        )));
    }
    Ok(())
}

pub(crate) fn extract_mtime_ns(metadata: &fs::Metadata) -> Option<i64> {
    let modified = metadata.modified().ok()?;
    let duration = modified.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(duration.as_nanos()).ok()
}

pub(crate) fn current_unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

#[cfg(all(test, windows))]
mod tests {
    use super::{external_path, normalize_windows_path, relative_components_within};
    use std::path::Path;

    #[test]
    fn bare_unc_share_contains_its_direct_children() {
        let child = Path::new(r"\\?\UNC\server\share\paper.pdf");
        for spelling in [r"\\?\UNC\server\share", r"\\?\UNC\server\share\"] {
            let root = normalize_windows_path(spelling.into());
            assert_eq!(
                relative_components_within(child, &root).unwrap(),
                ["paper.pdf"]
            );
            let sibling = Path::new(r"\\?\UNC\server\share-two\paper.pdf");
            assert!(relative_components_within(sibling, &root).is_none());
        }
    }

    #[test]
    fn ordinary_unc_spelling_preserves_verbatim_only_names_and_long_paths() {
        let share = r"\\?\UNC\server\share";
        assert_eq!(
            external_path(format!(r"{share}\folder with spaces\雪.png")),
            r"\\server\share\folder with spaces\雪.png"
        );
        let long = format!(r"{share}\{}\{}\file", "é".repeat(130), "x".repeat(110));
        for path in [
            long,
            format!(r"{share}\folder.\note.txt"),
            format!(r"{share}\note "),
        ] {
            assert_eq!(external_path(path.clone()), path);
        }
    }
}
