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

/// Canonicalize a path and strip Windows `\\?\` verbatim prefixes so paths
/// remain compatible with standard external viewers.
///
/// # Errors
///
/// Returns an `std::io::Error` if the path cannot be canonicalized.
pub fn canonicalize_clean(path: &Path) -> std::io::Result<PathBuf> {
    let canonical = fs::canonicalize(path)?;
    #[cfg(windows)]
    {
        if let Some(raw) = canonical.to_str()
            && let Some(stripped) = raw.strip_prefix(r"\\?\")
            && !stripped.starts_with(r"UNC\")
        {
            return Ok(PathBuf::from(stripped));
        }
    }
    Ok(canonical)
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
    let mut file = File::open(path).map_err(|e| {
        RpinError::missing_file(format!("unable to open file '{}': {e}", path.display()))
    })?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 8192];
    let mut total_bytes: u64 = 0;
    loop {
        let count = file.read(&mut buffer).map_err(|e| {
            RpinError::missing_file(format!("error reading '{}': {e}", path.display()))
        })?;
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
) -> Result<(), RpinError> {
    match fragment {
        Some(Fragment::PdfPage { page }) => validate_pdf_page(path, *page),
        Some(Fragment::Lines { start, end }) => validate_line_fragment(path, *start, *end),
        Some(Fragment::ImageRegion {
            x,
            y,
            width,
            height,
        }) => crate::opener::validate_image_region_fragment(path, *x, *y, *width, *height),
        _ => Ok(()),
    }
}

fn validate_pdf_page(path: &Path, page: u32) -> Result<(), RpinError> {
    if !crate::opener::is_pdf_path(&path.to_string_lossy()) {
        return Err(RpinError::unsupported("#page requires a PDF file"));
    }
    let count = pdf_page_count(path).map_err(|error| {
        RpinError::missing_file(format!(
            "cannot verify PDF page {page} in '{}': {error}",
            path.display()
        ))
    })?;
    if page > count {
        let unit = if count == 1 { "page" } else { "pages" };
        return Err(RpinError::missing_file(format!(
            "requested page {page}, but '{}' has {count} {unit}",
            path.display()
        )));
    }
    Ok(())
}

fn pdf_page_count(path: &Path) -> Result<u32, lopdf::Error> {
    // /Count can be stale, and lopdf's page_iter() yields placeholders for missing children.
    let doc = lopdf::Document::load(path)?;
    let root = doc.catalog()?.get(b"Pages")?.as_reference()?;
    let mut pending = vec![root];
    let mut seen = std::collections::HashSet::new();
    let mut count = 0;
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            return Err(lopdf::Error::ReferenceCycle(id));
        }
        let node = doc.get_dictionary(id)?;
        match node.get_type()? {
            b"Page" if id != root => count += 1,
            b"Pages" => {
                for child in node.get_deref(b"Kids", &doc)?.as_array()? {
                    pending.push(child.as_reference()?);
                }
            }
            _ => return Err(lopdf::Error::Syntax("invalid PDF page tree".into())),
        }
    }
    Ok(count)
}

pub(crate) fn validate_line_fragment(path: &Path, start: u32, end: u32) -> Result<(), RpinError> {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
    {
        return Err(RpinError::unsupported(
            "PDF assets only support #page=N fragments",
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
