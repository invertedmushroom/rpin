//! Versioned, metadata-only portable manifest export and import (`rpin export`,
//! `rpin import [--dry-run] [--map-root <from>=<to>] <manifest>`).
//!
//! Portable manifests contain logical root names, immutable asset IDs, active
//! and retired aliases, root-relative paths, SHA-256 verification fingerprints,
//! and policy attributes. Machine-local filesystem paths and file bytes are
//! never exported.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use crate::reference::{is_asset_id, parse_alias, parse_asset, validate_member};
use crate::registry::{
    AssetRecord, EntryKind, Policy, Registry, RpinError, canonicalize_clean, compute_file_sha256,
    current_unix_seconds, join_relative, normalize_tags, parse_tag, relative_components_within,
    validate_notes, validate_title,
};

pub const MANIFEST_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortableManifest {
    pub schema_version: u32,
    pub roots: Vec<String>,
    pub assets: Vec<PortableAssetEntry>,
}

fn normalize_manifest_ids(mut manifest: PortableManifest) -> Result<PortableManifest, RpinError> {
    for entry in &mut manifest.assets {
        let normalized = parse_asset(&entry.asset_id).map_err(RpinError::from)?;
        if !is_asset_id(&normalized) {
            return Err(RpinError::invalid(format!(
                "invalid asset_id '{}' in manifest",
                entry.asset_id
            )));
        }
        entry.asset_id = normalized;
    }
    Ok(manifest)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortableAssetEntry {
    pub asset_id: String,
    pub entry_kind: EntryKind,
    pub root: String,
    pub relative_path: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retired_aliases: Vec<String>,
    pub sha256: Option<String>,
    pub size_bytes: Option<u64>,
    pub policy: Policy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportOptions {
    pub dry_run: bool,
    pub root_mappings: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportAction {
    Create,
    Merge,
    Unchanged,
    Conflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportTargetStatus {
    Verified,
    DirectoryPresent,
    PresentUnverified,
    MissingFile,
    OfflineRoot,
    UnmappedRoot,
    HashMismatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportConflictKind {
    AssetIdConflict,
    LocationConflict,
    AliasConflict,
    ContentMismatch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportConflict {
    pub kind: ImportConflictKind,
    pub asset_id: String,
    pub root: String,
    pub relative_path: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportEntryReport {
    pub asset_id: String,
    pub canonical_reference: String,
    pub entry_kind: EntryKind,
    pub source_root: String,
    pub effective_root: String,
    pub relative_path: String,
    pub action: ImportAction,
    pub target_status: ImportTargetStatus,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ImportSummaryCounts {
    pub total_entries: usize,
    pub created: usize,
    pub merged: usize,
    pub unchanged: usize,
    pub conflicts: usize,
    pub verified_targets: usize,
    pub directory_present_targets: usize,
    pub present_unverified_targets: usize,
    pub missing_targets: usize,
    pub offline_root_targets: usize,
    pub unmapped_root_targets: usize,
    pub hash_mismatch_targets: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportReport {
    pub schema_version: u32,
    pub dry_run: bool,
    pub ready: bool,
    pub unmapped_roots: Vec<String>,
    pub summary: ImportSummaryCounts,
    pub conflicts: Vec<ImportConflict>,
    pub entries: Vec<ImportEntryReport>,
}

/// Parse a `--map-root <from>=<to>` argument and validate both root names.
///
/// # Errors
///
/// Returns `InvalidReference` (10) if `<from>=<to>` is malformed or either root
/// name is invalid.
pub fn parse_root_mapping(raw: &str) -> Result<(String, String), RpinError> {
    let Some((from, to)) = raw.split_once('=') else {
        return Err(RpinError::invalid(format!(
            "expected <from>=<to> for --map-root, got '{raw}'"
        )));
    };
    let canonical_from = parse_alias(from)?;
    let canonical_to = parse_alias(to)?;
    Ok((canonical_from, canonical_to))
}

/// Deserialize a [`PortableManifest`] from a JSON string.
///
/// # Errors
///
/// Returns `InvalidReference` (10) if JSON parsing fails.
pub fn parse_manifest_json(raw: &str) -> Result<PortableManifest, RpinError> {
    let manifest: PortableManifest = serde_json::from_str(raw)
        .map_err(|e| RpinError::invalid(format!("invalid portable manifest JSON: {e}")))?;
    normalize_manifest_ids(manifest)
}

/// Write a serialized manifest JSON string to `out_path` using exclusive file
/// creation (`create_new(true)`), refusing to overwrite any existing file,
/// directory, or symlink.
///
/// # Errors
///
/// Returns `PolicyDenied` (31) if `out_path` already exists (including a
/// symlink or dangling symlink), or `InvalidReference` (10) on I/O failure.
pub fn write_manifest_file(out_path: &Path, json: &str) -> Result<(), RpinError> {
    if fs::symlink_metadata(out_path).is_ok() {
        return Err(RpinError::policy_denied(format!(
            "refusing to overwrite existing path '{}'",
            out_path.display()
        )));
    }
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| RpinError::invalid(format!("failed to create export directory: {e}")))?;
    }

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(out_path)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                RpinError::policy_denied(format!(
                    "refusing to overwrite existing path '{}'",
                    out_path.display()
                ))
            } else {
                RpinError::invalid(format!(
                    "failed to create manifest file '{}': {e}",
                    out_path.display()
                ))
            }
        })?;

    if let Err(write_err) = file
        .write_all(format!("{json}\n").as_bytes())
        .and_then(|()| file.sync_all())
    {
        let _ = fs::remove_file(out_path);
        return Err(RpinError::invalid(format!(
            "failed to write manifest file '{}': {write_err}",
            out_path.display()
        )));
    }
    Ok(())
}

impl Registry {
    /// Export a metadata-only [`PortableManifest`] containing logical root
    /// names, asset identities, aliases, relative paths, verified SHA-256
    /// fingerprints, and policy metadata.
    ///
    /// Any file asset whose lazy SHA-256 has not yet been computed is hashed
    /// and persisted before export so exported file identities always carry a
    /// cryptographic content fingerprint.
    ///
    /// # Errors
    ///
    /// Returns `InvalidReference` (10) if `filter_root` is not a valid root
    /// name, `UnmappedRoot` (21) if a required root is unmapped/offline, or
    /// `MissingFile` (22) if an unhashed file asset cannot be verified on disk.
    pub fn export_manifest(
        &mut self,
        filter_root: Option<&str>,
    ) -> Result<PortableManifest, RpinError> {
        let (mut root_set, ids) = self.collect_export_scope(filter_root)?;

        let mut assets = Vec::with_capacity(ids.len());
        for id in ids {
            let record = self.load_asset(&id)?;
            let (sha256, size_bytes) = if record.entry_kind == EntryKind::File {
                let (sha, size) = self.ensure_file_hashed_for_export(&record)?;
                (Some(sha), Some(size))
            } else {
                (None, None)
            };
            let (aliases, retired_aliases) = self.list_aliases_split(&record.asset_id)?;
            root_set.insert(record.root_name.clone());
            assets.push(PortableAssetEntry {
                asset_id: record.asset_id,
                entry_kind: record.entry_kind,
                root: record.root_name,
                relative_path: record.relative_path,
                aliases,
                retired_aliases,
                sha256,
                size_bytes,
                policy: record.policy,
                title: record.title,
                notes: record.notes,
                tags: record.tags,
                captured_at: record.captured_at,
            });
        }

        Ok(PortableManifest {
            schema_version: MANIFEST_SCHEMA_VERSION,
            roots: root_set.into_iter().collect(),
            assets,
        })
    }

    fn collect_export_scope(
        &self,
        filter_root: Option<&str>,
    ) -> Result<(BTreeSet<String>, Vec<String>), RpinError> {
        let mut root_set = BTreeSet::new();
        let ids = if let Some(root) = filter_root {
            let valid_root = parse_alias(root)?;
            if !self.is_root_registered(&valid_root)? {
                return Err(RpinError::unmapped_root(format!(
                    "storage root '{valid_root}' is not mapped"
                )));
            }
            root_set.insert(valid_root.clone());
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT asset_id FROM assets WHERE root_name = ?1 ORDER BY root_name, relative_path, asset_id",
                )
                .map_err(|e| RpinError::invalid(format!("failed to prepare export query: {e}")))?;
            let rows = stmt
                .query_map(params![valid_root], |row| row.get::<_, String>(0))
                .map_err(|e| RpinError::invalid(format!("failed to query exported assets: {e}")))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| RpinError::invalid(format!("export row error: {e}")))?
        } else {
            for r in self.list_roots()? {
                root_set.insert(r.root);
            }
            let mut stmt = self
                .conn
                .prepare("SELECT asset_id FROM assets ORDER BY root_name, relative_path, asset_id")
                .map_err(|e| RpinError::invalid(format!("failed to prepare export query: {e}")))?;
            let rows = stmt
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(|e| RpinError::invalid(format!("failed to query exported assets: {e}")))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| RpinError::invalid(format!("export row error: {e}")))?
        };
        Ok((root_set, ids))
    }

    fn ensure_file_hashed_for_export(
        &mut self,
        record: &AssetRecord,
    ) -> Result<(String, u64), RpinError> {
        if let (Some(sha), Some(size)) = (&record.sha256, record.size_bytes) {
            return Ok((sha.clone(), size));
        }
        let canonical_root = self.resolve_root_dir(&record.root_name)?;
        let target_path = join_relative(&canonical_root, &record.relative_path);
        let meta = fs::metadata(&target_path).map_err(|_| {
            RpinError::missing_file(format!(
                "cannot export unhashed file asset '{}' ({}/{}): file is missing on disk",
                record.asset_id, record.root_name, record.relative_path
            ))
        })?;
        if !meta.is_file() {
            return Err(RpinError::missing_file(format!(
                "cannot export file asset '{}': expected regular file at {}/{}",
                record.asset_id, record.root_name, record.relative_path
            )));
        }
        if let Some(recorded_size) = record.size_bytes
            && recorded_size != meta.len()
        {
            return Err(RpinError::missing_file(format!(
                "cannot export unhashed file asset '{}': file size changed since registration",
                record.asset_id
            )));
        }
        let canonical_file = canonicalize_clean(&target_path)
            .map_err(|_| RpinError::missing_file("failed to canonicalize export file path"))?;
        if relative_components_within(&canonical_file, &canonical_root).is_none() {
            return Err(RpinError::missing_file("asset escapes its storage root"));
        }

        let (sha256, size_bytes) = compute_file_sha256(&canonical_file)?;
        let size_db = i64::try_from(size_bytes)
            .map_err(|_| RpinError::invalid("file size exceeds SQLite integer range"))?;
        let changed = self
            .conn
            .execute(
                "UPDATE assets SET sha256 = ?1, size_bytes = ?2
                 WHERE asset_id = ?3 AND sha256 IS NULL",
                params![sha256, size_db, record.asset_id],
            )
            .map_err(|e| RpinError::invalid(format!("failed to persist export SHA-256: {e}")))?;
        if changed == 0 {
            let current = self.load_asset(&record.asset_id)?;
            if current.sha256.as_deref() != Some(&sha256) || current.size_bytes != Some(size_bytes)
            {
                return Err(RpinError::missing_file(
                    "file fingerprint changed concurrently during export",
                ));
            }
        }
        Ok((sha256, size_bytes))
    }

    /// Preview (`options.dry_run = true`) or transactionally import
    /// (`options.dry_run = false`) a [`PortableManifest`] into the local
    /// registry.
    ///
    /// # Errors
    ///
    /// Returns `InvalidReference` (10) if the manifest fails structural/path
    /// validation, lacks a verified `sha256` on a file entry, or encounters
    /// ID/location/alias/content conflicts when `dry_run` is `false`, or
    /// `UnmappedRoot` (21) when `dry_run` is `false` and a required target root
    /// is not mapped locally.
    pub fn import_manifest(
        &mut self,
        manifest: &PortableManifest,
        options: &ImportOptions,
    ) -> Result<ImportReport, RpinError> {
        let manifest = normalize_manifest_ids(manifest.clone())?;
        validate_manifest(&manifest, &options.root_mappings)?;

        let mut unmapped_set = BTreeSet::new();
        for declared_root in &manifest.roots {
            let eff = effective_root_name(declared_root, &options.root_mappings);
            if !self.is_root_registered(&eff)? {
                unmapped_set.insert(eff);
            }
        }

        let mut conflicts = Vec::new();
        let mut entries = Vec::with_capacity(manifest.assets.len());
        let mut counts = ImportSummaryCounts {
            total_entries: manifest.assets.len(),
            ..ImportSummaryCounts::default()
        };

        for entry in &manifest.assets {
            let eff_root = effective_root_name(&entry.root, &options.root_mappings);
            if !self.is_root_registered(&eff_root)? {
                unmapped_set.insert(eff_root.clone());
            }
            let (entry_report, mut entry_conflicts) =
                self.evaluate_import_entry(entry, &eff_root)?;
            record_import_entry_counts(&mut counts, &entry_report);
            conflicts.append(&mut entry_conflicts);
            entries.push(entry_report);
        }

        let unmapped_roots: Vec<String> = unmapped_set.into_iter().collect();
        let ready = conflicts.is_empty() && unmapped_roots.is_empty();

        if !options.dry_run {
            if !conflicts.is_empty() {
                return Err(RpinError::invalid(format!(
                    "import aborted due to {} conflict(s); first conflict: {}",
                    conflicts.len(),
                    conflicts[0].detail
                )));
            }
            if !unmapped_roots.is_empty() {
                return Err(RpinError::unmapped_root(format!(
                    "import requires mapped storage root(s): {}",
                    unmapped_roots.join(", ")
                )));
            }
            self.apply_import_transaction(&manifest, &options.root_mappings)?;
        }

        Ok(ImportReport {
            schema_version: MANIFEST_SCHEMA_VERSION,
            dry_run: options.dry_run,
            ready,
            unmapped_roots,
            summary: counts,
            conflicts,
            entries,
        })
    }

    pub(crate) fn is_root_registered(&self, root_name: &str) -> Result<bool, RpinError> {
        let found: Option<String> = self
            .conn
            .query_row(
                "SELECT name FROM roots WHERE name = ?1",
                params![root_name],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| RpinError::invalid(format!("failed to query root '{root_name}': {e}")))?;
        Ok(found.is_some())
    }

    fn evaluate_import_entry(
        &self,
        entry: &PortableAssetEntry,
        eff_root: &str,
    ) -> Result<(ImportEntryReport, Vec<ImportConflict>), RpinError> {
        let mut entry_conflicts = Vec::new();
        let existing_by_id = self.load_asset(&entry.asset_id).ok();

        if let Some(ref existing) = existing_by_id {
            if existing.entry_kind != entry.entry_kind
                || existing.root_name != eff_root
                || existing.relative_path != entry.relative_path
            {
                entry_conflicts.push(ImportConflict {
                    kind: ImportConflictKind::AssetIdConflict,
                    asset_id: entry.asset_id.clone(),
                    root: eff_root.to_owned(),
                    relative_path: entry.relative_path.clone(),
                    detail: format!(
                        "asset_id '{}' already exists at '{}/{}' ({})",
                        entry.asset_id,
                        existing.root_name,
                        existing.relative_path,
                        existing.entry_kind.as_str()
                    ),
                });
            } else if let (Some(local_sha), Some(manifest_sha)) = (&existing.sha256, &entry.sha256)
                && local_sha != manifest_sha
            {
                entry_conflicts.push(ImportConflict {
                    kind: ImportConflictKind::AssetIdConflict,
                    asset_id: entry.asset_id.clone(),
                    root: eff_root.to_owned(),
                    relative_path: entry.relative_path.clone(),
                    detail: format!(
                        "asset_id '{}' recorded SHA-256 differs from manifest SHA-256",
                        entry.asset_id
                    ),
                });
            }
        }

        if let Some(loc_owner) = self.find_asset_by_location(eff_root, &entry.relative_path)?
            && loc_owner != entry.asset_id
        {
            entry_conflicts.push(ImportConflict {
                kind: ImportConflictKind::LocationConflict,
                asset_id: entry.asset_id.clone(),
                root: eff_root.to_owned(),
                relative_path: entry.relative_path.clone(),
                detail: format!(
                    "location '{}/{}' is already bound to asset_id '{loc_owner}'",
                    eff_root, entry.relative_path
                ),
            });
        }

        for alias in entry.aliases.iter().chain(entry.retired_aliases.iter()) {
            if let Some(alias_owner) = self.find_alias_owner(alias)?
                && alias_owner != entry.asset_id
            {
                entry_conflicts.push(ImportConflict {
                    kind: ImportConflictKind::AliasConflict,
                    asset_id: entry.asset_id.clone(),
                    root: eff_root.to_owned(),
                    relative_path: entry.relative_path.clone(),
                    detail: format!(
                        "alias '{alias}' is already bound to a different asset_id '{alias_owner}'"
                    ),
                });
            }
        }

        let target_status = self.inspect_import_target(entry, eff_root, &mut entry_conflicts)?;

        let action = if !entry_conflicts.is_empty() {
            ImportAction::Conflict
        } else if let Some(ref existing) = existing_by_id {
            if self.would_merge_change_existing(existing, entry)? {
                ImportAction::Merge
            } else {
                ImportAction::Unchanged
            }
        } else {
            ImportAction::Create
        };

        let preferred_ident = entry
            .aliases
            .first()
            .or_else(|| entry.retired_aliases.first())
            .unwrap_or(&entry.asset_id);

        Ok((
            ImportEntryReport {
                asset_id: entry.asset_id.clone(),
                canonical_reference: format!("rpin:{preferred_ident}"),
                entry_kind: entry.entry_kind,
                source_root: entry.root.clone(),
                effective_root: eff_root.to_owned(),
                relative_path: entry.relative_path.clone(),
                action,
                target_status,
            },
            entry_conflicts,
        ))
    }

    fn find_alias_owner(&self, alias: &str) -> Result<Option<String>, RpinError> {
        self.conn
            .query_row(
                "SELECT asset_id FROM aliases WHERE alias = ?1",
                params![alias],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|e| RpinError::invalid(format!("failed to query alias '{alias}': {e}")))
    }

    fn would_merge_change_existing(
        &self,
        existing: &AssetRecord,
        entry: &PortableAssetEntry,
    ) -> Result<bool, RpinError> {
        let merged_policy = existing.policy.merge_restrictive(entry.policy);
        if merged_policy != existing.policy {
            return Ok(true);
        }
        if existing.sha256.is_none() && entry.sha256.is_some() {
            return Ok(true);
        }
        if existing.size_bytes.is_none() && entry.size_bytes.is_some() {
            return Ok(true);
        }
        if existing.title.is_none() && entry.title.is_some() {
            return Ok(true);
        }
        if existing.notes.is_none() && entry.notes.is_some() {
            return Ok(true);
        }
        if let Some(incoming_ts) = entry.captured_at.filter(|value| *value > 0)
            && existing
                .captured_at
                .is_none_or(|local_ts| incoming_ts < local_ts)
        {
            return Ok(true);
        }
        let normalized_entry_tags = normalize_tags(&entry.tags)?;
        if normalized_entry_tags
            .iter()
            .any(|t| !existing.tags.contains(t))
        {
            return Ok(true);
        }
        let (local_active, local_retired) = self.list_aliases_split(&existing.asset_id)?;
        for alias in &entry.aliases {
            if !local_active.contains(alias) && !local_retired.contains(alias) {
                return Ok(true);
            }
        }
        for retired_alias in &entry.retired_aliases {
            if !local_retired.contains(retired_alias) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn inspect_import_target(
        &self,
        entry: &PortableAssetEntry,
        eff_root: &str,
        conflicts: &mut Vec<ImportConflict>,
    ) -> Result<ImportTargetStatus, RpinError> {
        if !self.is_root_registered(eff_root)? {
            return Ok(ImportTargetStatus::UnmappedRoot);
        }
        let Ok(canonical_root) = self.resolve_root_dir(eff_root) else {
            return Ok(ImportTargetStatus::OfflineRoot);
        };
        let target_path = join_relative(&canonical_root, &entry.relative_path);
        let Ok(meta) = fs::metadata(&target_path) else {
            return Ok(ImportTargetStatus::MissingFile);
        };
        let kind_ok = match entry.entry_kind {
            EntryKind::File => meta.is_file(),
            EntryKind::Directory => meta.is_dir(),
        };
        if !kind_ok {
            conflicts.push(ImportConflict {
                kind: ImportConflictKind::ContentMismatch,
                asset_id: entry.asset_id.clone(),
                root: eff_root.to_owned(),
                relative_path: entry.relative_path.clone(),
                detail: format!(
                    "on-disk entry kind at '{}/{}' does not match '{}'",
                    eff_root,
                    entry.relative_path,
                    entry.entry_kind.as_str()
                ),
            });
            return Ok(ImportTargetStatus::HashMismatch);
        }
        let Ok(canonical_target) = canonicalize_clean(&target_path) else {
            return Ok(ImportTargetStatus::MissingFile);
        };
        if relative_components_within(&canonical_target, &canonical_root).is_none() {
            conflicts.push(ImportConflict {
                kind: ImportConflictKind::ContentMismatch,
                asset_id: entry.asset_id.clone(),
                root: eff_root.to_owned(),
                relative_path: entry.relative_path.clone(),
                detail: "on-disk target escapes its storage root".to_owned(),
            });
            return Ok(ImportTargetStatus::HashMismatch);
        }

        if entry.entry_kind == EntryKind::Directory {
            return Ok(ImportTargetStatus::DirectoryPresent);
        }

        let Some(ref expected_sha) = entry.sha256 else {
            return Ok(ImportTargetStatus::PresentUnverified);
        };
        let (actual_sha, actual_size) = compute_file_sha256(&canonical_target)?;
        if actual_sha != *expected_sha || entry.size_bytes.is_some_and(|s| s != actual_size) {
            conflicts.push(ImportConflict {
                kind: ImportConflictKind::ContentMismatch,
                asset_id: entry.asset_id.clone(),
                root: eff_root.to_owned(),
                relative_path: entry.relative_path.clone(),
                detail: format!(
                    "on-disk file at '{}/{}' SHA-256 ({actual_sha}) differs from manifest SHA-256 ({expected_sha})",
                    eff_root, entry.relative_path
                ),
            });
            return Ok(ImportTargetStatus::HashMismatch);
        }
        Ok(ImportTargetStatus::Verified)
    }

    fn apply_import_transaction(
        &mut self,
        manifest: &PortableManifest,
        root_mappings: &BTreeMap<String, String>,
    ) -> Result<(), RpinError> {
        let existing_records: BTreeMap<String, AssetRecord> = manifest
            .assets
            .iter()
            .filter_map(|e| {
                self.load_asset(&e.asset_id)
                    .ok()
                    .map(|rec| (e.asset_id.clone(), rec))
            })
            .collect();

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| RpinError::invalid(format!("failed to start import transaction: {e}")))?;

        for entry in &manifest.assets {
            let eff_root = effective_root_name(&entry.root, root_mappings);
            if let Some(existing) = existing_records.get(&entry.asset_id) {
                merge_existing_asset_tx(&tx, existing, entry, &eff_root)?;
            } else {
                insert_imported_asset_tx(&tx, entry, &eff_root)?;
            }
            upsert_imported_aliases_tx(&tx, entry)?;
        }

        tx.commit()
            .map_err(|e| RpinError::invalid(format!("failed to commit import transaction: {e}")))
    }
}

fn record_import_entry_counts(counts: &mut ImportSummaryCounts, entry_report: &ImportEntryReport) {
    match entry_report.action {
        ImportAction::Create => counts.created += 1,
        ImportAction::Merge => counts.merged += 1,
        ImportAction::Unchanged => counts.unchanged += 1,
        ImportAction::Conflict => counts.conflicts += 1,
    }
    match entry_report.target_status {
        ImportTargetStatus::Verified => counts.verified_targets += 1,
        ImportTargetStatus::DirectoryPresent => counts.directory_present_targets += 1,
        ImportTargetStatus::PresentUnverified => counts.present_unverified_targets += 1,
        ImportTargetStatus::MissingFile => counts.missing_targets += 1,
        ImportTargetStatus::OfflineRoot => counts.offline_root_targets += 1,
        ImportTargetStatus::UnmappedRoot => counts.unmapped_root_targets += 1,
        ImportTargetStatus::HashMismatch => counts.hash_mismatch_targets += 1,
    }
}

fn insert_imported_asset_tx(
    tx: &Transaction<'_>,
    entry: &PortableAssetEntry,
    eff_root: &str,
) -> Result<(), RpinError> {
    let size_db = entry
        .size_bytes
        .map(i64::try_from)
        .transpose()
        .map_err(|_| RpinError::invalid("size_bytes exceeds SQLite integer range"))?;
    let title = entry.title.as_deref().map(validate_title).transpose()?;
    let notes = entry.notes.as_deref().map(validate_notes).transpose()?;
    let captured_at = entry
        .captured_at
        .filter(|v| *v > 0)
        .and_then(|v| i64::try_from(v).ok())
        .unwrap_or_else(current_unix_seconds);
    tx.execute(
        "INSERT INTO assets (
             asset_id, entry_kind, root_name, relative_path,
             size_bytes, mtime_ns, sha256,
             sensitivity, license, quarantine,
             title, notes, captured_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            entry.asset_id,
            entry.entry_kind.as_str(),
            eff_root,
            entry.relative_path,
            size_db,
            entry.sha256,
            entry.policy.sensitivity.as_str(),
            entry.policy.license.as_str(),
            i32::from(entry.policy.quarantine),
            title,
            notes,
            captured_at,
        ],
    )
    .map_err(|e| RpinError::invalid(format!("failed to insert imported asset: {e}")))?;
    upsert_imported_tags_tx(tx, &entry.asset_id, &entry.tags)?;
    Ok(())
}

fn merge_existing_asset_tx(
    tx: &Transaction<'_>,
    existing: &AssetRecord,
    entry: &PortableAssetEntry,
    eff_root: &str,
) -> Result<(), RpinError> {
    let (kind_raw, root, relative_path, current_sha): (String, String, String, Option<String>) = tx
        .query_row(
            "SELECT entry_kind, root_name, relative_path, sha256
             FROM assets WHERE asset_id = ?1",
            params![existing.asset_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .map_err(|e| RpinError::invalid(format!("failed to recheck imported asset: {e}")))?;
    if kind_raw != entry.entry_kind.as_str()
        || root != eff_root
        || relative_path != entry.relative_path
        || current_sha
            .as_ref()
            .zip(entry.sha256.as_ref())
            .is_some_and(|(current, incoming)| current != incoming)
    {
        return Err(RpinError::invalid(format!(
            "asset '{}' changed concurrently during import",
            entry.asset_id
        )));
    }
    let size_db = entry
        .size_bytes
        .map(i64::try_from)
        .transpose()
        .map_err(|_| RpinError::invalid("size_bytes exceeds SQLite integer range"))?;
    let entry_title = entry.title.as_deref().map(validate_title).transpose()?;
    let entry_notes = entry.notes.as_deref().map(validate_notes).transpose()?;
    let entry_captured_at = entry
        .captured_at
        .filter(|value| *value > 0)
        .and_then(|value| i64::try_from(value).ok());
    tx.execute(
        "UPDATE assets
         SET size_bytes = CASE WHEN sha256 IS NULL THEN ?1 ELSE size_bytes END,
             sha256 = COALESCE(sha256, ?2),
             sensitivity = CASE
                 WHEN (CASE sensitivity
                     WHEN 'public' THEN 0 WHEN 'internal' THEN 1 ELSE 2 END)
                   < (CASE ?3
                     WHEN 'public' THEN 0 WHEN 'internal' THEN 1 ELSE 2 END)
                 THEN ?3 ELSE sensitivity END,
             license = CASE
                 WHEN (CASE license WHEN 'unrestricted' THEN 0 ELSE 1 END)
                   < (CASE ?4 WHEN 'unrestricted' THEN 0 ELSE 1 END)
                 THEN ?4 ELSE license END,
             quarantine = MAX(quarantine, ?5),
             title = COALESCE(title, ?6),
             notes = COALESCE(notes, ?7),
             captured_at = CASE
                 WHEN captured_at IS NULL THEN ?8
                 WHEN ?8 IS NOT NULL AND ?8 > 0 AND ?8 < captured_at THEN ?8
                 ELSE captured_at END
         WHERE asset_id = ?9",
        params![
            size_db,
            entry.sha256,
            entry.policy.sensitivity.as_str(),
            entry.policy.license.as_str(),
            i32::from(entry.policy.quarantine),
            entry_title,
            entry_notes,
            entry_captured_at,
            existing.asset_id,
        ],
    )
    .map_err(|e| RpinError::invalid(format!("failed to merge existing asset: {e}")))?;
    upsert_imported_tags_tx(tx, &existing.asset_id, &entry.tags)?;
    Ok(())
}

fn upsert_imported_tags_tx(
    tx: &Transaction<'_>,
    asset_id: &str,
    raw_tags: &[String],
) -> Result<(), RpinError> {
    for tag in normalize_tags(raw_tags)? {
        tx.execute(
            "INSERT OR IGNORE INTO asset_tags (asset_id, tag) VALUES (?1, ?2)",
            params![asset_id, tag],
        )
        .map_err(|e| RpinError::invalid(format!("failed to import tag '{tag}': {e}")))?;
    }
    Ok(())
}

fn upsert_imported_aliases_tx(
    tx: &Transaction<'_>,
    entry: &PortableAssetEntry,
) -> Result<(), RpinError> {
    for alias in &entry.aliases {
        tx.execute(
            "INSERT INTO aliases (alias, asset_id, retired)
             VALUES (?1, ?2, 0)
             ON CONFLICT(alias) DO NOTHING",
            params![alias, entry.asset_id],
        )
        .map_err(|e| RpinError::invalid(format!("failed to import alias '{alias}': {e}")))?;
        let owner: String = tx
            .query_row(
                "SELECT asset_id FROM aliases WHERE alias = ?1",
                params![alias],
                |row| row.get(0),
            )
            .map_err(|e| RpinError::invalid(format!("failed to verify alias '{alias}': {e}")))?;
        if owner != entry.asset_id {
            return Err(RpinError::invalid(format!(
                "alias '{alias}' is already bound to another asset_id"
            )));
        }
    }
    for retired_alias in &entry.retired_aliases {
        tx.execute(
            "INSERT INTO aliases (alias, asset_id, retired)
             VALUES (?1, ?2, 1)
             ON CONFLICT(alias) DO UPDATE SET retired = 1 WHERE asset_id = excluded.asset_id",
            params![retired_alias, entry.asset_id],
        )
        .map_err(|e| {
            RpinError::invalid(format!(
                "failed to import retired alias '{retired_alias}': {e}"
            ))
        })?;
        let owner: String = tx
            .query_row(
                "SELECT asset_id FROM aliases WHERE alias = ?1",
                params![retired_alias],
                |row| row.get(0),
            )
            .map_err(|e| {
                RpinError::invalid(format!("failed to verify alias '{retired_alias}': {e}"))
            })?;
        if owner != entry.asset_id {
            return Err(RpinError::invalid(format!(
                "alias '{retired_alias}' is already bound to another asset_id"
            )));
        }
    }
    Ok(())
}

fn effective_root_name(source_root: &str, root_mappings: &BTreeMap<String, String>) -> String {
    root_mappings
        .get(source_root)
        .cloned()
        .unwrap_or_else(|| source_root.to_owned())
}

fn validate_manifest(
    manifest: &PortableManifest,
    root_mappings: &BTreeMap<String, String>,
) -> Result<(), RpinError> {
    if manifest.schema_version != MANIFEST_SCHEMA_VERSION {
        return Err(RpinError::invalid(format!(
            "unsupported manifest schema_version {} (expected {MANIFEST_SCHEMA_VERSION})",
            manifest.schema_version
        )));
    }
    for root in &manifest.roots {
        parse_alias(root)?;
    }
    for (from, to) in root_mappings {
        parse_alias(from)?;
        parse_alias(to)?;
    }

    let mut seen_ids = BTreeSet::new();
    let mut seen_locations = BTreeSet::new();
    let mut seen_aliases = BTreeSet::new();

    for entry in &manifest.assets {
        validate_manifest_entry(entry)?;
        let eff_root = effective_root_name(&entry.root, root_mappings);
        if !seen_ids.insert(entry.asset_id.as_str()) {
            return Err(RpinError::invalid(format!(
                "duplicate asset_id '{}' in manifest",
                entry.asset_id
            )));
        }
        if !seen_locations.insert((eff_root.clone(), entry.relative_path.as_str())) {
            return Err(RpinError::invalid(format!(
                "duplicate location '{}/{}' in manifest",
                eff_root, entry.relative_path
            )));
        }
        for alias in entry.aliases.iter().chain(entry.retired_aliases.iter()) {
            if !seen_aliases.insert(alias.as_str()) {
                return Err(RpinError::invalid(format!(
                    "duplicate alias '{alias}' in manifest"
                )));
            }
        }
    }
    Ok(())
}

fn validate_manifest_entry(entry: &PortableAssetEntry) -> Result<(), RpinError> {
    if !is_asset_id(&entry.asset_id) || parse_asset(&entry.asset_id)? != entry.asset_id {
        return Err(RpinError::invalid(format!(
            "invalid asset_id '{}' in manifest",
            entry.asset_id
        )));
    }
    parse_alias(&entry.root)?;
    validate_portable_relative_path(&entry.relative_path)?;

    match entry.entry_kind {
        EntryKind::Directory => {
            if entry.sha256.is_some() || entry.size_bytes.is_some() {
                return Err(RpinError::invalid(format!(
                    "directory asset '{}' cannot specify sha256 or size_bytes",
                    entry.asset_id
                )));
            }
        }
        EntryKind::File => {
            let Some(ref sha) = entry.sha256 else {
                return Err(RpinError::invalid(format!(
                    "portable file asset '{}' must include a verified sha256 fingerprint",
                    entry.asset_id
                )));
            };
            if !is_valid_sha256(sha) {
                return Err(RpinError::invalid(format!(
                    "invalid sha256 '{}' on asset '{}'",
                    sha, entry.asset_id
                )));
            }
            if entry.size_bytes.is_none() {
                return Err(RpinError::invalid(format!(
                    "portable file asset '{}' must include size_bytes",
                    entry.asset_id
                )));
            }
        }
    }
    for alias in entry.aliases.iter().chain(entry.retired_aliases.iter()) {
        parse_alias(alias)?;
    }
    if let Some(ref title) = entry.title {
        validate_title(title)?;
    }
    if let Some(ref notes) = entry.notes {
        validate_notes(notes)?;
    }
    for tag in &entry.tags {
        parse_tag(tag)?;
    }
    Ok(())
}

fn validate_portable_relative_path(relative_path: &str) -> Result<(), RpinError> {
    if relative_path.is_empty()
        || relative_path.starts_with('/')
        || relative_path.ends_with('/')
        || relative_path.contains('\\')
    {
        return Err(RpinError::invalid(format!(
            "invalid relative_path '{relative_path}' in manifest"
        )));
    }
    for segment in relative_path.split('/') {
        validate_member(segment).map_err(|_| {
            RpinError::invalid(format!(
                "invalid path segment '{segment}' in manifest relative_path '{relative_path}'"
            ))
        })?;
    }
    Ok(())
}

fn is_valid_sha256(raw: &str) -> bool {
    raw.len() == 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::AddOptions;
    use tempfile::TempDir;

    #[test]
    fn ensure_file_hashed_for_export_fails_closed_on_concurrent_hash_conflict() {
        let temp = TempDir::new().expect("create temp dir");
        let db_path = temp.path().join("rpin.sqlite3");
        let root_dir = temp.path().join("manuals");
        fs::create_dir_all(&root_dir).unwrap();
        let pdf = root_dir.join("okuma.pdf");
        fs::write(&pdf, b"%PDF-1.7 original").unwrap();

        let mut reg_a = Registry::open(&db_path).unwrap();
        reg_a.set_root("manuals", &root_dir).unwrap();
        let stale_record = reg_a.add_asset(&pdf, &AddOptions::default()).unwrap();
        assert!(stale_record.sha256.is_none());

        // Simulate a concurrent connection writing a different SHA-256 while `reg_a` holds the stale record.
        let reg_b = Registry::open(&db_path).unwrap();
        let conflicting_sha = "f".repeat(64);
        reg_b
            .conn
            .execute(
                "UPDATE assets SET sha256 = ?1 WHERE asset_id = ?2",
                params![conflicting_sha, stale_record.asset_id],
            )
            .unwrap();

        let err = reg_a
            .ensure_file_hashed_for_export(&stale_record)
            .expect_err("concurrent hash conflict must fail closed");
        assert_eq!(err.kind, crate::reference::ErrorKind::MissingFile);
        let persisted = reg_b.load_asset(&stale_record.asset_id).unwrap();
        assert_eq!(persisted.sha256.as_deref(), Some(conflicting_sha.as_str()));
    }
}
