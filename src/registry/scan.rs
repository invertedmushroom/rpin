//! Explicit relinking and root-contained SHA-256 relocation scanning.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, Transaction, TransactionBehavior, params};

use super::fs_util::{
    canonicalize_clean, compute_file_sha256, extract_mtime_ns, join_relative,
    relative_components_within,
};
use super::store::{
    AssetPath, PathLookup, find_asset_by_location_conn, locate_asset_path, resolve_root_dir_conn,
};
use super::types::SqlResultExt;
use super::{AssetRecord, EntryKind, Registry, RpinError};

impl Registry {
    /// Explicitly update an asset's location to `new_path`.
    ///
    /// If the asset already has a verified SHA-256, `new_path` must have the
    /// exact same SHA-256 content hash.
    ///
    /// # Errors
    ///
    /// Returns `UnknownAsset`, `MissingFile`, `UnmappedRoot`, or
    /// `InvalidReference` when the relink target is invalid or its content hash
    /// mismatches, and `AmbiguousRelocation` (23) when another asset is
    /// registered at the target under any containing root.
    pub fn relink(&mut self, asset: &str, new_path: &Path) -> Result<AssetRecord, RpinError> {
        let record = self.load_asset(asset)?;
        let metadata = fs::metadata(new_path).map_err(|_| {
            RpinError::missing_file(format!(
                "relink target does not exist: {}",
                new_path.display()
            ))
        })?;
        let new_kind = if metadata.is_file() {
            EntryKind::File
        } else if metadata.is_dir() {
            EntryKind::Directory
        } else {
            return Err(RpinError::invalid(
                "relink target must be a regular file or directory",
            ));
        };
        if new_kind != record.entry_kind {
            return Err(RpinError::invalid(
                "cannot relink a file asset to a directory or vice versa",
            ));
        }

        let canonical_target = canonicalize_clean(new_path).map_err(|e| {
            RpinError::missing_file(format!("failed to canonicalize relink target: {e}"))
        })?;
        // Reject an unusable destination before hashing a potentially large file.
        relink_destination(&self.conn, &canonical_target, &record.asset_id)?;

        let (size_bytes, mtime_ns, sha256) = if new_kind == EntryKind::File {
            let (computed_sha, computed_size) = compute_file_sha256(&canonical_target)?;
            if let Some(ref expected_sha) = record.sha256
                && *expected_sha != computed_sha
            {
                return Err(RpinError::invalid(
                    "relink target content SHA-256 does not match recorded asset hash",
                ));
            }
            (
                Some(computed_size),
                extract_mtime_ns(&metadata),
                Some(computed_sha),
            )
        } else {
            (None, None, None)
        };

        let size_db = size_bytes
            .map(i64::try_from)
            .transpose()
            .map_err(|_| RpinError::invalid("file size exceeds SQLite integer range"))?;

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .sql_err("failed to start relink transaction")?;
        let destination = relink_destination(&tx, &canonical_target, &record.asset_id)?;
        tx.execute(
            "UPDATE assets
                 SET root_name = ?1, relative_path = ?2, size_bytes = ?3, mtime_ns = ?4, sha256 = ?5
                 WHERE asset_id = ?6",
            params![
                destination.root,
                destination.relative_path,
                size_db,
                mtime_ns,
                sha256,
                record.asset_id
            ],
        )
        .sql_err("failed to update asset location")?;
        tx.commit().sql_err("failed to commit relink")?;

        self.load_asset(&record.asset_id)
    }

    /// Scan the asset's registered storage root for a unique file matching its
    /// recorded SHA-256 hash.
    ///
    /// # Errors
    ///
    /// Returns `AmbiguousRelocation` (23) if multiple available files match
    /// or the chosen path is claimed during the scan, `MissingFile` (22) if
    /// no matching path is available, or
    /// `InvalidReference` (10) if the asset has no recorded SHA-256 yet.
    pub fn relink_scan(&mut self, asset: &str) -> Result<AssetRecord, RpinError> {
        let record = self.load_asset(asset)?;
        if record.entry_kind != EntryKind::File {
            return Err(RpinError::invalid(
                "hash-based relink scan is only supported for file assets",
            ));
        }
        let Some(ref expected_sha) = record.sha256 else {
            return Err(RpinError::invalid(
                "asset has no recorded SHA-256; use explicit path relink",
            ));
        };
        let Some(expected_size) = record.size_bytes else {
            return Err(RpinError::invalid("asset has no recorded size_bytes"));
        };

        let scanned_root = ScannedRoot::open(self.resolve_root_dir(&record.root_name)?)?;
        let matches =
            scanned_root.find_matches(&self.conn, &record, expected_size, expected_sha)?;

        match matches.available.as_slice() {
            [] if !matches.registered.is_empty() => Err(RpinError::missing_file(format!(
                "all matching paths in storage root '{}' are registered to other assets",
                record.root_name
            ))),
            [] => Err(RpinError::missing_file(format!(
                "no file matching SHA-256 found in storage root '{}'",
                record.root_name
            ))),
            [relative_path] => {
                let candidate = join_relative(&scanned_root.path, relative_path);
                let canonical_candidate = canonicalize_clean(&candidate)
                    .map_err(|_| RpinError::missing_file("relink candidate changed during scan"))?;
                if relative_components_within(&canonical_candidate, &scanned_root.path).is_none() {
                    return Err(RpinError::missing_file(
                        "relink candidate changed to escape its storage root",
                    ));
                }
                let (actual_sha, _) = compute_file_sha256(&canonical_candidate)?;
                if actual_sha != *expected_sha {
                    return Err(RpinError::missing_file(
                        "relink candidate content changed during scan",
                    ));
                }
                let metadata = fs::metadata(&canonical_candidate).map_err(|e| {
                    RpinError::missing_file(format!(
                        "failed to re-inspect relink candidate '{}': {e}",
                        canonical_candidate.display()
                    ))
                })?;
                let mtime_ns = extract_mtime_ns(&metadata);
                self.commit_relinked_path(
                    &record,
                    &scanned_root,
                    relative_path,
                    expected_sha,
                    mtime_ns,
                )
            }
            _ => Err(RpinError::ambiguous_relocation(format!(
                "found {} identical copies in storage root '{}'; location unchanged",
                matches.available.len(),
                record.root_name
            ))),
        }
    }

    fn commit_relinked_path(
        &mut self,
        record: &AssetRecord,
        scanned_root: &ScannedRoot,
        relative_path: &str,
        expected_sha: &str,
        mtime_ns: Option<i64>,
    ) -> Result<AssetRecord, RpinError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .sql_err("failed to start relink transaction")?;
        scanned_root.verify_mapping(&tx, &record.root_name, "relink")?;
        ensure_location_available(&tx, &record.root_name, relative_path, &record.asset_id)?;
        let changed = tx
            .execute(
                "UPDATE assets SET relative_path = ?1, mtime_ns = ?2
                 WHERE asset_id = ?3
                   AND root_name = ?4
                   AND relative_path = ?5
                   AND sha256 = ?6",
                params![
                    relative_path,
                    mtime_ns,
                    record.asset_id,
                    record.root_name,
                    record.relative_path,
                    expected_sha,
                ],
            )
            .sql_err("failed to update relinked path")?;
        if changed != 1 {
            return Err(RpinError::invalid(format!(
                "asset '{}' changed concurrently during relink",
                record.asset_id
            )));
        }
        tx.commit().sql_err("failed to commit relink transaction")?;
        self.load_asset(&record.asset_id)
    }
}

/// Locate an explicit relink target, keeping an existing registration under its
/// own root and refusing a path that belongs to another asset.
fn relink_destination(
    conn: &Connection,
    canonical_target: &Path,
    asset_id: &str,
) -> Result<AssetPath, RpinError> {
    let destination = locate_asset_path(conn, canonical_target, PathLookup::Standalone)?;
    if let Some(owner) = &destination.registration
        && owner.asset_id != asset_id
    {
        return Err(RpinError::ambiguous_relocation(format!(
            "relink target '{}/{}' is registered to rpin:{}",
            destination.root, destination.relative_path, owner.asset_id
        )));
    }
    Ok(destination)
}

#[derive(Default)]
pub(crate) struct RelocationMatches {
    pub(crate) available: Vec<String>,
    pub(crate) registered: BTreeMap<String, String>,
}

pub(crate) fn ensure_location_available(
    tx: &Transaction<'_>,
    root: &str,
    path: &str,
    asset_id: &str,
) -> Result<(), RpinError> {
    if let Some(owner) = find_asset_by_location_conn(tx, root, path)?
        && owner != asset_id
    {
        return Err(RpinError::ambiguous_relocation(format!(
            "matching location '{root}/{path}' is registered to rpin:{owner}"
        )));
    }
    Ok(())
}

/// Keeps the original directory alive until the relocation transaction commits.
pub(crate) struct ScannedRoot {
    pub(crate) path: PathBuf,
    directory: same_file::Handle,
}

impl ScannedRoot {
    pub(crate) fn open(path: PathBuf) -> Result<Self, RpinError> {
        let directory = same_file::Handle::from_path(&path).map_err(|e| {
            RpinError::missing_file(format!(
                "failed to inspect scan root '{}': {e}",
                path.display()
            ))
        })?;
        Ok(Self { path, directory })
    }

    pub(crate) fn find_matches(
        &self,
        conn: &Connection,
        record: &AssetRecord,
        size: u64,
        sha: &str,
    ) -> Result<RelocationMatches, RpinError> {
        let mut paths = Vec::new();
        scan_directory_for_hash(&self.path, &self.path, size, sha, &mut paths)?;
        let mut matches = RelocationMatches::default();
        for path in paths {
            if let Some(owner) = find_asset_by_location_conn(conn, &record.root_name, &path)?
                && owner != record.asset_id
            {
                matches.registered.insert(path, format!("rpin:{owner}"));
            } else {
                matches.available.push(path);
            }
        }
        matches.available.sort();
        Ok(matches)
    }

    pub(crate) fn verify_mapping(
        &self,
        tx: &Transaction<'_>,
        name: &str,
        operation: &str,
    ) -> Result<(), RpinError> {
        let current = resolve_root_dir_conn(tx, name)?;
        if same_file::Handle::from_path(current).is_ok_and(|handle| handle == self.directory) {
            Ok(())
        } else {
            Err(RpinError::invalid(format!(
                "storage root '{name}' changed concurrently during {operation}"
            )))
        }
    }
}

fn scan_directory_for_hash(
    canonical_root: &Path,
    current_dir: &Path,
    expected_size: u64,
    expected_sha: &str,
    matches: &mut Vec<String>,
) -> Result<(), RpinError> {
    let entries = fs::read_dir(current_dir).map_err(|e| {
        RpinError::missing_file(format!(
            "failed to scan directory '{}': {e}",
            current_dir.display()
        ))
    })?;

    for entry_res in entries {
        let entry = entry_res.map_err(|e| {
            RpinError::missing_file(format!(
                "failed to inspect directory entry in '{}': {e}",
                current_dir.display()
            ))
        })?;
        let file_type = entry.file_type().map_err(|e| {
            RpinError::missing_file(format!(
                "failed to inspect file type for '{}': {e}",
                entry.path().display()
            ))
        })?;
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        let canonical_entry = canonicalize_clean(&path).map_err(|e| {
            RpinError::missing_file(format!(
                "failed to canonicalize scan candidate '{}': {e}",
                path.display()
            ))
        })?;
        let Some(rel_parts) = relative_components_within(&canonical_entry, canonical_root) else {
            return Err(RpinError::missing_file(format!(
                "scan candidate '{}' escapes storage root",
                canonical_entry.display()
            )));
        };
        if rel_parts.is_empty() {
            continue;
        }
        if file_type.is_dir() {
            scan_directory_for_hash(
                canonical_root,
                &canonical_entry,
                expected_size,
                expected_sha,
                matches,
            )?;
        } else if file_type.is_file() {
            let metadata = entry.metadata().map_err(|e| {
                RpinError::missing_file(format!(
                    "failed to inspect scan candidate '{}': {e}",
                    path.display()
                ))
            })?;
            if metadata.len() != expected_size {
                continue;
            }
            let (sha, _) = compute_file_sha256(&canonical_entry)?;
            if sha == expected_sha {
                matches.push(rel_parts.join("/"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reference::ErrorKind;
    use crate::registry::AddOptions;
    use tempfile::TempDir;

    #[test]
    fn commit_relinked_path_aborts_when_physical_root_was_remapped() {
        let temp = TempDir::new().unwrap();
        let db_path = temp.path().join("rpin.sqlite3");
        let root_a = temp.path().join("root-a");
        let root_b = temp.path().join("root-b");
        fs::create_dir_all(&root_a).unwrap();
        fs::create_dir_all(&root_b).unwrap();
        let original = root_a.join("manual.pdf");
        fs::write(&original, b"%PDF-1.7 root remap test").unwrap();

        let mut reg = Registry::open(&db_path).unwrap();
        let scanned_root = ScannedRoot::open(reg.set_root("manuals", &root_a).unwrap()).unwrap();
        let added = reg
            .add_asset(
                &original,
                &AddOptions {
                    alias: Some("manual".to_owned()),
                    ..AddOptions::default()
                },
            )
            .unwrap();
        let parsed = crate::reference::parse("rpin:manual").unwrap();
        reg.resolve(&parsed).unwrap();
        let record = reg.load_asset(&added.asset_id).unwrap();
        let expected_sha = record.sha256.clone().unwrap();

        // Simulate a concurrent root remap while a scan was running.
        reg.set_root("manuals", &root_b).unwrap();

        let err = reg
            .commit_relinked_path(
                &record,
                &scanned_root,
                "moved/manual.pdf",
                &expected_sha,
                None,
            )
            .unwrap_err();
        assert_eq!(err.kind, ErrorKind::InvalidReference);
        assert!(
            err.detail.contains("changed concurrently"),
            "{}",
            err.detail
        );
        assert_eq!(
            reg.load_asset(&added.asset_id).unwrap().relative_path,
            "manual.pdf"
        );

        // The mapping text can also stay the same while the directory changes.
        reg.set_root("manuals", &root_a).unwrap();
        fs::rename(&root_a, temp.path().join("previous-root")).unwrap();
        fs::create_dir(&root_a).unwrap();
        assert!(
            reg.commit_relinked_path(
                &record,
                &scanned_root,
                "moved/manual.pdf",
                &expected_sha,
                None,
            )
            .is_err()
        );
        assert_eq!(
            reg.load_asset(&added.asset_id).unwrap().relative_path,
            "manual.pdf"
        );
    }
}
