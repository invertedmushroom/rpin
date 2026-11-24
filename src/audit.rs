//! Reverse lookup (`of`), read-only registry auditing
//! (`audit`), guided relocation candidate inspection (`repair`), and explicit
//! in-place content revalidation (`revalidate`).

use std::collections::{BTreeMap, HashMap, hash_map::Entry};
use std::fmt::{self, Write as _};
use std::path::Path;
use std::{fs, io};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Serialize;

use crate::reference::Reference;
use crate::registry::{
    AssetPath, AssetRecord, ContentChange, EntryKind, License, PathLookup, Policy, Registry,
    RelocationMatches, RpinError, ScannedRoot, Sensitivity, canonicalize_clean,
    compute_file_sha256, ensure_location_available, extract_mtime_ns, join_relative,
    list_aliases_split_conn, load_asset_conn, load_policy_tx, locate_asset_path, normalize_tags,
    relative_components_within, resolve_root_dir_conn, sha256_reader, validate_notes,
    validate_title,
};
pub use crate::{application::copy_to_clipboard, capture::CaptureOutcome};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReverseMatchKind {
    ExactAsset,
    FolderMember,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveVerificationStatus {
    Verified,
    FolderMember,
    Unhashed,
    HashMismatch,
    Directory,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LiveVerification {
    pub status: LiveVerificationStatus,
    pub recorded_sha256: Option<String>,
    pub current_sha256: Option<String>,
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReverseLookup {
    pub schema_version: u32,
    pub match_kind: ReverseMatchKind,
    pub canonical_reference: String,
    pub asset_id: String,
    pub aliases: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub retired_aliases: Vec<String>,
    pub entry_kind: EntryKind,
    pub root: String,
    pub relative_path: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<String>,
    pub resolved_path: String,
    pub verification: LiveVerification,
    pub policy: Policy,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditStatus {
    Ok,
    OfflineRoot,
    MissingFile,
    HashMismatch,
    PermissionDenied,
    Unreadable,
}

impl AuditStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::OfflineRoot => "offline_root",
            Self::MissingFile => "missing_file",
            Self::HashMismatch => "hash_mismatch",
            Self::PermissionDenied => "permission_denied",
            Self::Unreadable => "unreadable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RootAuditEntry {
    pub root: String,
    pub local_path: String,
    pub status: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AssetAuditEntry {
    pub asset_id: String,
    pub canonical_reference: String,
    pub entry_kind: EntryKind,
    pub root: String,
    pub relative_path: String,
    pub status: AuditStatus,
    pub detail: String,
    pub recorded_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_sha256: Option<String>,
    pub policy: Policy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AuditSummaryCounts {
    pub total_roots: usize,
    pub offline_roots: usize,
    pub total_assets: usize,
    pub ok_assets: usize,
    pub offline_root_assets: usize,
    pub missing_file_assets: usize,
    pub hash_mismatch_assets: usize,
    pub permission_denied_assets: usize,
    pub unreadable_assets: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AuditReport {
    pub schema_version: u32,
    pub healthy: bool,
    pub summary: AuditSummaryCounts,
    pub roots: Vec<RootAuditEntry>,
    pub assets: Vec<AssetAuditEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RepairOutcome {
    Ok,
    OfflineRoot,
    UnhashedCannotScan,
    HashMismatchNeedsRevalidate,
    NoCandidates,
    UniqueCandidateFound,
    Repaired,
    AmbiguousCandidates,
    SharedCandidate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepairEntry {
    pub asset_id: String,
    pub canonical_reference: String,
    pub root: String,
    pub previous_relative_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repaired_relative_path: Option<String>,
    pub outcome: RepairOutcome,
    pub candidates: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub registered_matches: BTreeMap<String, String>,
}

impl fmt::Display for RepairEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let asset = &self.canonical_reference;
        write!(
            f,
            "{asset} ({}/{}): ",
            self.root, self.previous_relative_path
        )?;
        match self.outcome {
            RepairOutcome::Ok => f.write_str("File present at its recorded path."),
            RepairOutcome::OfflineRoot => {
                f.write_str("Root unavailable. Check its mapping and connection.")
            }
            RepairOutcome::UnhashedCannotScan => {
                f.write_str("The registry lacks the fingerprint needed to find this file.")
            }
            RepairOutcome::HashMismatchNeedsRevalidate => write!(
                f,
                "Contents have changed at the recorded path. Inspect the file before using rpin revalidate {asset}."
            ),
            RepairOutcome::NoCandidates if !self.registered_matches.is_empty() => {
                f.write_str("All matching paths are registered to other assets.")
            }
            RepairOutcome::NoCandidates => {
                f.write_str("Scan complete. No file matched the recorded size and SHA-256.")
            }
            RepairOutcome::UniqueCandidateFound => write!(
                f,
                "One matching file is available. Run rpin repair {asset} to recheck it and update the registry path."
            ),
            RepairOutcome::AmbiguousCandidates => write!(
                f,
                "{} matching files. Choose the intended file with rpin relink {asset} <full-path>.",
                self.candidates.len()
            ),
            RepairOutcome::SharedCandidate => f.write_str(
                "Multiple missing assets match this path. Run rpin repair <asset> for the intended asset.",
            ),
            RepairOutcome::Repaired => {
                f.write_str("Updated the registry path to the matching file.")
            }
        }?;
        for path in &self.candidates {
            write!(f, "\n  {path}")?;
        }
        for (path, owner) in &self.registered_matches {
            write!(f, "\n  {path} (registered to {owner})")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepairReport {
    pub schema_version: u32,
    pub dry_run: bool,
    pub entries: Vec<RepairEntry>,
}

struct VerifiedRepair {
    entry_index: usize,
    new_relative_path: String,
    mtime_ns: Option<i64>,
    expected_root: String,
    expected_path: String,
    expected_sha: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RevalidateOutcome {
    pub schema_version: u32,
    pub dry_run: bool,
    pub changed: bool,
    pub canonical_reference: String,
    pub asset_id: String,
    pub root: String,
    pub relative_path: String,
    pub previous_sha256: Option<String>,
    pub new_sha256: String,
    pub previous_size_bytes: Option<u64>,
    pub new_size_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PolicyUpdate {
    pub sensitivity: Option<Sensitivity>,
    pub license: Option<License>,
    pub quarantine: bool,
    pub unquarantine: bool,
    pub admin: bool,
    pub reason: Option<String>,
}

impl PolicyUpdate {
    #[must_use]
    pub const fn has_any(&self) -> bool {
        self.sensitivity.is_some() || self.license.is_some() || self.quarantine || self.unquarantine
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PolicyOutcome {
    pub schema_version: u32,
    pub changed: bool,
    pub canonical_reference: String,
    pub asset_id: String,
    pub previous_policy: Policy,
    pub policy: Policy,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub admin_override: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MetaUpdate {
    pub title: Option<Option<String>>,
    pub notes: Option<Option<String>>,
    pub add_tags: Vec<String>,
    pub remove_tags: Vec<String>,
}

impl MetaUpdate {
    #[must_use]
    pub fn has_any(&self) -> bool {
        self.title.is_some()
            || self.notes.is_some()
            || !self.add_tags.is_empty()
            || !self.remove_tags.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MetaOutcome {
    pub schema_version: u32,
    pub changed: bool,
    pub canonical_reference: String,
    pub asset_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<u64>,
}

impl Registry {
    /// Perform a read-only reverse lookup for `path` (`rpin of <path>`),
    /// returning the registered asset (or enclosing folder asset + member path)
    /// with its effective policy and live verification state without modifying the registry.
    ///
    /// # Errors
    ///
    /// Returns `MissingFile` (22) if `path` does not exist, `UnmappedRoot` (21)
    /// if `path` is outside all configured storage roots, or `UnknownAsset`
    /// (20) if `path` is not registered. Competing registrations return
    /// `AmbiguousAsset` (24).
    pub fn reverse_lookup(&self, path: &Path) -> Result<ReverseLookup, RpinError> {
        let metadata = fs::metadata(path).map_err(|_| {
            RpinError::missing_file(format!("path does not exist: {}", path.display()))
        })?;
        let target_kind = if metadata.is_file() {
            EntryKind::File
        } else if metadata.is_dir() {
            EntryKind::Directory
        } else {
            return Err(RpinError::invalid(
                "path must be a regular file or directory",
            ));
        };

        let canonical_target = canonicalize_clean(path)
            .map_err(|e| RpinError::missing_file(format!("failed to canonicalize path: {e}")))?;
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| RpinError::invalid(format!("failed to start reverse lookup: {e}")))?;
        let AssetPath {
            root: root_name,
            relative_path,
            registration,
        } = locate_asset_path(&tx, &canonical_target, PathLookup::ExactOrMember)?;
        let found = registration.ok_or_else(|| {
            RpinError::unknown_asset(format!(
                "path '{relative_path}' in root '{root_name}' is not registered"
            ))
        })?;
        let members = found.members;
        let match_kind = if members.is_empty() {
            ReverseMatchKind::ExactAsset
        } else {
            ReverseMatchKind::FolderMember
        };
        let record = load_asset_conn(&tx, &found.asset_id)?;
        let policy = Self::effective_policy_tx(&tx, record.policy, &canonical_target, target_kind)?;
        let (aliases, retired_aliases) = list_aliases_split_conn(&tx, &found.asset_id)?;
        tx.commit()
            .map_err(|e| RpinError::invalid(format!("failed to finish reverse lookup: {e}")))?;
        let preferred = aliases
            .first()
            .or_else(|| retired_aliases.first())
            .unwrap_or(&record.asset_id)
            .clone();

        let reference = Reference {
            asset: preferred,
            revision: None,
            members: members.clone(),
            fragment: None,
        };

        let verification = match target_kind {
            EntryKind::Directory => LiveVerification {
                status: LiveVerificationStatus::Directory,
                recorded_sha256: None,
                current_sha256: None,
                size_bytes: None,
            },
            EntryKind::File => {
                let (current_sha, current_size) = compute_file_sha256(&canonical_target)?;
                let status = match (match_kind, &record.sha256) {
                    (ReverseMatchKind::ExactAsset, Some(recorded)) if *recorded == current_sha => {
                        LiveVerificationStatus::Verified
                    }
                    (ReverseMatchKind::ExactAsset, Some(_)) => LiveVerificationStatus::HashMismatch,
                    (ReverseMatchKind::ExactAsset, None) => LiveVerificationStatus::Unhashed,
                    (ReverseMatchKind::FolderMember, _) => LiveVerificationStatus::FolderMember,
                };
                LiveVerification {
                    status,
                    recorded_sha256: record.sha256,
                    current_sha256: Some(current_sha),
                    size_bytes: Some(current_size),
                }
            }
        };

        Ok(ReverseLookup {
            schema_version: 1,
            match_kind,
            canonical_reference: reference.to_string(),
            asset_id: record.asset_id,
            aliases,
            retired_aliases,
            entry_kind: target_kind,
            root: root_name,
            relative_path,
            members,
            resolved_path: crate::registry::external_path(
                canonical_target.to_string_lossy().into_owned(),
            ),
            verification,
            policy,
            title: record.title,
            notes: record.notes,
            tags: record.tags,
            captured_at: record.captured_at,
        })
    }

    /// Perform a read-only audit of all configured roots and registered assets.
    ///
    /// Distinguishes offline storage roots from missing files, permission
    /// failures, and in-place content hash mismatches without modifying any
    /// database record or file.
    ///
    /// # Errors
    ///
    /// Returns an error only if the SQLite registry cannot be queried.
    pub fn audit(&self) -> Result<AuditReport, RpinError> {
        let root_summaries = self.list_roots()?;
        let mut offline_roots = 0usize;
        let mut roots = Vec::with_capacity(root_summaries.len());
        for r in &root_summaries {
            let status = if r.exists {
                "online"
            } else {
                offline_roots += 1;
                "offline"
            };
            roots.push(RootAuditEntry {
                root: r.root.clone(),
                local_path: r.local_path.clone(),
                status,
            });
        }

        let mut stmt = self
            .conn
            .prepare("SELECT asset_id FROM assets ORDER BY root_name, relative_path")
            .map_err(|e| RpinError::invalid(format!("failed to prepare audit query: {e}")))?;
        let ids: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| RpinError::invalid(format!("failed to query asset IDs: {e}")))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| RpinError::invalid(format!("audit row error: {e}")))?;

        let mut ok_assets = 0usize;
        let mut offline_root_assets = 0usize;
        let mut missing_file_assets = 0usize;
        let mut hash_mismatch_assets = 0usize;
        let mut permission_denied_assets = 0usize;
        let mut unreadable_assets = 0usize;
        let mut assets = Vec::with_capacity(ids.len());

        for id in ids {
            let entry = self.audit_single_asset(&id)?;
            match entry.status {
                AuditStatus::Ok => ok_assets += 1,
                AuditStatus::OfflineRoot => offline_root_assets += 1,
                AuditStatus::MissingFile => missing_file_assets += 1,
                AuditStatus::HashMismatch => hash_mismatch_assets += 1,
                AuditStatus::PermissionDenied => permission_denied_assets += 1,
                AuditStatus::Unreadable => unreadable_assets += 1,
            }
            assets.push(entry);
        }

        let healthy = offline_roots == 0 && ok_assets == assets.len();

        Ok(AuditReport {
            schema_version: 1,
            healthy,
            summary: AuditSummaryCounts {
                total_roots: roots.len(),
                offline_roots,
                total_assets: assets.len(),
                ok_assets,
                offline_root_assets,
                missing_file_assets,
                hash_mismatch_assets,
                permission_denied_assets,
                unreadable_assets,
            },
            roots,
            assets,
        })
    }

    fn audit_single_asset(&self, asset_id: &str) -> Result<AssetAuditEntry, RpinError> {
        let record = self.load_asset(asset_id)?;
        let canonical_reference = preferred_canonical_reference(&self.conn, &record.asset_id)?;

        let Ok(canonical_root) = self.resolve_root_dir(&record.root_name) else {
            let (status, detail) = self.audit_unavailable_root(&record.root_name)?;
            return Ok(make_audit_entry(
                record,
                canonical_reference,
                status,
                detail,
                None,
            ));
        };

        let target_path = join_relative(&canonical_root, &record.relative_path);
        let (status, detail, current_sha256) =
            match audit_target(&record, &canonical_root, &target_path) {
                Ok((status, detail, sha)) => (status, detail.to_owned(), sha),
                Err(error) => {
                    let status = match error.kind() {
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => {
                            AuditStatus::MissingFile
                        }
                        io::ErrorKind::PermissionDenied => AuditStatus::PermissionDenied,
                        _ => AuditStatus::Unreadable,
                    };
                    (
                        status,
                        format!("unable to inspect '{}': {error}", target_path.display()),
                        None,
                    )
                }
            };

        Ok(make_audit_entry(
            record,
            canonical_reference,
            status,
            detail,
            current_sha256,
        ))
    }

    fn audit_unavailable_root(&self, root_name: &str) -> Result<(AuditStatus, String), RpinError> {
        let local_path: Option<String> = self
            .conn
            .query_row(
                "SELECT local_path FROM roots WHERE name = ?1",
                params![root_name],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| RpinError::invalid(format!("failed to query root '{root_name}': {e}")))?;
        let Some(local_path) = local_path else {
            return Ok((
                AuditStatus::OfflineRoot,
                "storage root is not mapped".to_owned(),
            ));
        };
        if fs::metadata(&local_path)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied)
        {
            Ok((
                AuditStatus::PermissionDenied,
                format!("permission denied accessing storage root '{local_path}'"),
            ))
        } else {
            Ok((
                AuditStatus::OfflineRoot,
                "storage root directory is offline or unmapped".to_owned(),
            ))
        }
    }

    /// Inspect or repair relocated file assets by scanning their storage root
    /// for unique full SHA-256 matches (`rpin repair [--dry-run] [<asset>]`).
    ///
    /// When `dry_run` is `true`, no database rows are modified and all
    /// candidate relative paths are returned. When `dry_run` is `false`, any
    /// asset with multiple identical candidates aborts with
    /// `AmbiguousRelocation` (23).
    ///
    /// # Errors
    ///
    /// Returns `UnknownAsset` (20) if `target_asset` is unknown, or
    /// `AmbiguousRelocation` (23) if an apply finds competing candidates or
    /// another asset claims the destination.
    pub fn repair(
        &mut self,
        target_asset: Option<&str>,
        dry_run: bool,
    ) -> Result<RepairReport, RpinError> {
        let ids: Vec<String> = if let Some(ident) = target_asset {
            let record = self.load_asset(ident)?;
            vec![record.asset_id]
        } else {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT asset_id FROM assets WHERE entry_kind = 'file' ORDER BY root_name, relative_path",
                )
                .map_err(|e| RpinError::invalid(format!("failed to prepare repair query: {e}")))?;
            stmt.query_map([], |row| row.get::<_, String>(0))
                .map_err(|e| RpinError::invalid(format!("failed to query file assets: {e}")))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| RpinError::invalid(format!("repair row error: {e}")))?
        };

        let mut entries: Vec<RepairEntry> = Vec::with_capacity(ids.len());
        let mut proposed_paths = HashMap::<_, usize>::new();
        let mut scanned_roots = HashMap::new();
        for id in &ids {
            let mut entry = self.inspect_repair_asset(id, &mut scanned_roots)?;
            if let [candidate] = entry.candidates.as_slice()
                && let Some(previous) =
                    proposed_paths.insert((entry.root.clone(), candidate.clone()), entries.len())
            {
                entries[previous].outcome = RepairOutcome::SharedCandidate;
                entry.outcome = RepairOutcome::SharedCandidate;
            }
            entries.push(entry);
        }

        if dry_run {
            return Ok(RepairReport {
                schema_version: 1,
                dry_run,
                entries,
            });
        }

        if let Some(entry) = entries.iter().find(|entry| {
            matches!(
                entry.outcome,
                RepairOutcome::AmbiguousCandidates | RepairOutcome::SharedCandidate
            )
        }) {
            return Err(RpinError::ambiguous_relocation(entry.to_string()));
        }

        let verified_repairs = self.verify_repair_candidates(&entries, &scanned_roots)?;
        self.apply_verified_repairs(&mut entries, verified_repairs, &scanned_roots)?;

        Ok(RepairReport {
            schema_version: 1,
            dry_run,
            entries,
        })
    }

    fn verify_repair_candidates(
        &self,
        entries: &[RepairEntry],
        scanned_roots: &HashMap<String, ScannedRoot>,
    ) -> Result<Vec<VerifiedRepair>, RpinError> {
        let mut verified_repairs = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            if entry.outcome != RepairOutcome::UniqueCandidateFound {
                continue;
            }
            let Some(new_rel) = entry.candidates.first() else {
                continue;
            };
            let scanned = scanned_roots
                .get(&entry.root)
                .ok_or_else(|| RpinError::invalid("repair candidate has no scanned root"))?;
            let candidate = join_relative(&scanned.path, new_rel);
            let canonical_candidate = canonicalize_clean(&candidate).map_err(|_| {
                RpinError::missing_file("repair candidate changed during preflight")
            })?;
            if relative_components_within(&canonical_candidate, &scanned.path).is_none() {
                return Err(RpinError::missing_file(
                    "repair candidate changed to escape its storage root",
                ));
            }
            let record = self.load_asset(&entry.asset_id)?;
            if record.root_name != entry.root
                || record.relative_path != entry.previous_relative_path
            {
                return Err(RpinError::invalid(format!(
                    "asset '{}' changed concurrently during repair",
                    entry.asset_id
                )));
            }
            let Some(expected_sha) = record.sha256 else {
                return Err(RpinError::invalid(
                    "repair candidate no longer has a recorded SHA-256",
                ));
            };
            let (actual_sha, _) = compute_file_sha256(&canonical_candidate)?;
            if actual_sha != expected_sha {
                return Err(RpinError::missing_file(
                    "repair candidate content changed during preflight",
                ));
            }
            let metadata = fs::metadata(&canonical_candidate).map_err(|e| {
                RpinError::missing_file(format!(
                    "failed to re-inspect repair candidate '{}': {e}",
                    canonical_candidate.display()
                ))
            })?;
            let mtime_ns = extract_mtime_ns(&metadata);
            verified_repairs.push(VerifiedRepair {
                entry_index: index,
                new_relative_path: new_rel.clone(),
                mtime_ns,
                expected_root: record.root_name,
                expected_path: record.relative_path,
                expected_sha,
            });
        }
        Ok(verified_repairs)
    }

    fn apply_verified_repairs(
        &mut self,
        entries: &mut [RepairEntry],
        verified_repairs: Vec<VerifiedRepair>,
        scanned_roots: &HashMap<String, ScannedRoot>,
    ) -> Result<(), RpinError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| RpinError::invalid(format!("failed to start repair transaction: {e}")))?;
        for (name, scanned) in scanned_roots {
            scanned.verify_mapping(&tx, name, "repair")?;
        }
        for repair in &verified_repairs {
            let entry = &entries[repair.entry_index];
            ensure_location_available(
                &tx,
                &entry.root,
                &repair.new_relative_path,
                &entry.asset_id,
            )?;
            let changed = tx
                .execute(
                    "UPDATE assets SET relative_path = ?1, mtime_ns = ?2
                 WHERE asset_id = ?3
                   AND root_name = ?4
                   AND relative_path = ?5
                   AND sha256 = ?6",
                    params![
                        repair.new_relative_path,
                        repair.mtime_ns,
                        entry.asset_id,
                        repair.expected_root,
                        repair.expected_path,
                        repair.expected_sha
                    ],
                )
                .map_err(|e| RpinError::invalid(format!("failed to update repaired path: {e}")))?;
            if changed != 1 {
                return Err(RpinError::invalid(format!(
                    "asset '{}' changed concurrently during repair",
                    entry.asset_id
                )));
            }
        }
        tx.commit()
            .map_err(|e| RpinError::invalid(format!("failed to commit repair transaction: {e}")))?;
        for repair in verified_repairs {
            entries[repair.entry_index].repaired_relative_path = Some(repair.new_relative_path);
            entries[repair.entry_index].outcome = RepairOutcome::Repaired;
        }
        Ok(())
    }

    fn inspect_repair_asset(
        &self,
        asset_id: &str,
        scanned_roots: &mut HashMap<String, ScannedRoot>,
    ) -> Result<RepairEntry, RpinError> {
        let record = self.load_asset(asset_id)?;
        if record.entry_kind != EntryKind::File {
            return Err(RpinError::invalid(
                "repair is only supported for file assets",
            ));
        }
        let canonical_reference = preferred_canonical_reference(&self.conn, &record.asset_id)?;

        let Ok(canonical_root) = self.resolve_root_dir(&record.root_name) else {
            return Ok(make_repair_entry(
                record,
                canonical_reference,
                RepairOutcome::OfflineRoot,
                RelocationMatches::default(),
            ));
        };

        let current_path = join_relative(&canonical_root, &record.relative_path);
        if current_path.is_file() {
            let outcome = check_existing_repair_target(&record, &current_path, &canonical_root)?;
            return Ok(make_repair_entry(
                record,
                canonical_reference,
                outcome,
                RelocationMatches::default(),
            ));
        }

        let (Some(expected_sha), Some(expected_size)) = (record.sha256.clone(), record.size_bytes)
        else {
            return Ok(make_repair_entry(
                record,
                canonical_reference,
                RepairOutcome::UnhashedCannotScan,
                RelocationMatches::default(),
            ));
        };

        let incomplete_scan = |error: RpinError| {
            let root = &record.root_name;
            let cause = error.detail;
            RpinError::new(
                error.kind,
                format!(
                    "incomplete scan for {canonical_reference} in root '{root}': {cause}. Repair cannot establish a unique match. Resolve the scan error and retry."
                ),
            )
        };
        let scanned = match scanned_roots.entry(record.root_name.clone()) {
            Entry::Vacant(slot) => {
                slot.insert(ScannedRoot::open(canonical_root).map_err(incomplete_scan)?)
            }
            Entry::Occupied(slot) => slot.into_mut(),
        };
        let matches = scanned
            .find_matches(&self.conn, &record, expected_size, &expected_sha)
            .map_err(incomplete_scan)?;
        let outcome = match matches.available.len() {
            0 => RepairOutcome::NoCandidates,
            1 => RepairOutcome::UniqueCandidateFound,
            _ => RepairOutcome::AmbiguousCandidates,
        };
        Ok(make_repair_entry(
            record,
            canonical_reference,
            outcome,
            matches,
        ))
    }

    /// Explicitly accept (or preview with `dry_run = true`) the updated SHA-256,
    /// size, and modification time of an in-place modified file asset
    /// (`rpin revalidate [--dry-run] [--json] <asset>`).
    ///
    /// # Errors
    ///
    /// Returns `UnknownAsset` (20), `UnmappedRoot` (21), `MissingFile` (22), or
    /// `InvalidReference` (10) if the asset is a directory or missing on disk.
    pub fn revalidate_outcome(
        &mut self,
        asset: &str,
        dry_run: bool,
    ) -> Result<RevalidateOutcome, RpinError> {
        self.revalidate_checked(asset, dry_run, None)
    }

    /// Accept the displayed change only while both fingerprints and the target path match.
    /// Retry the original operation afterwards so a newer version gets its own confirmation.
    ///
    /// # Errors
    ///
    /// Returns a typed error if the file or its registry record cannot be verified or updated.
    pub fn accept_content_change(&mut self, change: &ContentChange) -> Result<(), RpinError> {
        self.revalidate_checked(&change.asset_id, false, Some(change))?;
        Ok(())
    }

    fn revalidate_checked(
        &mut self,
        asset: &str,
        dry_run: bool,
        approval: Option<&ContentChange>,
    ) -> Result<RevalidateOutcome, RpinError> {
        let record = self.load_asset(asset)?;
        if record.entry_kind != EntryKind::File {
            return Err(RpinError::invalid(
                "revalidate is only supported for file assets",
            ));
        }
        let canonical_reference = preferred_canonical_reference(&self.conn, &record.asset_id)?;
        let canonical_root = self.resolve_root_dir(&record.root_name)?;
        let asset_path = join_relative(&canonical_root, &record.relative_path);
        let metadata = fs::metadata(&asset_path).map_err(|_| {
            RpinError::missing_file(format!(
                "asset file is missing at {}/{}",
                record.root_name, record.relative_path
            ))
        })?;
        if !metadata.is_file() {
            return Err(RpinError::missing_file(
                "expected regular file at asset path",
            ));
        }
        let canonical_file = canonicalize_clean(&asset_path)
            .map_err(|_| RpinError::missing_file("failed to canonicalize file path"))?;
        if relative_components_within(&canonical_file, &canonical_root).is_none() {
            return Err(RpinError::missing_file("asset escapes its storage root"));
        }

        let (new_sha256, new_size_bytes) = compute_file_sha256(&canonical_file)?;
        let changed = record.sha256.as_deref() != Some(new_sha256.as_str())
            || record.size_bytes != Some(new_size_bytes);

        let approved = approval.is_none_or(|change| {
            change.path == canonical_file
                && record.sha256.as_ref() == Some(&change.previous_sha256)
                && new_sha256 == change.observed_sha256
        });
        if !dry_run && approved {
            let size_db = i64::try_from(new_size_bytes)
                .map_err(|_| RpinError::invalid("file size exceeds SQLite integer range"))?;
            let mtime_ns = extract_mtime_ns(&metadata);
            let tx = self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| RpinError::invalid(format!("failed to start revalidation: {e}")))?;
            if resolve_root_dir_conn(&tx, &record.root_name)? != canonical_root
                || canonicalize_clean(&asset_path).ok().as_ref() != Some(&canonical_file)
            {
                return Err(RpinError::missing_file(
                    "file location changed during revalidation",
                ));
            }
            let written = tx
                .execute(
                    "UPDATE assets SET sha256 = ?1, size_bytes = ?2, mtime_ns = ?3
                     WHERE asset_id = ?4 AND root_name = ?5 AND relative_path = ?6 AND sha256 IS ?7",
                    params![new_sha256, size_db, mtime_ns, record.asset_id, record.root_name, record.relative_path, record.sha256],
                )
                .map_err(|e| RpinError::invalid(format!("failed to revalidate asset: {e}")))?;
            if written == 0 && approval.is_none() {
                return Err(RpinError::missing_file(
                    "asset changed concurrently during revalidation",
                ));
            }
            tx.commit()
                .map_err(|e| RpinError::invalid(format!("failed to commit revalidation: {e}")))?;
        }

        Ok(RevalidateOutcome {
            schema_version: 1,
            dry_run,
            changed,
            canonical_reference,
            asset_id: record.asset_id,
            root: record.root_name,
            relative_path: record.relative_path,
            previous_sha256: record.sha256,
            new_sha256,
            previous_size_bytes: record.size_bytes,
            new_size_bytes,
        })
    }

    /// Explicitly accept and record the updated SHA-256, size, and modification
    /// time of an in-place modified file asset (`rpin revalidate <asset>`).
    ///
    /// # Errors
    ///
    /// Returns `UnknownAsset` (20), `UnmappedRoot` (21), `MissingFile` (22), or
    /// `InvalidReference` (10) if the asset is a directory or missing on disk.
    pub fn revalidate(&mut self, asset: &str) -> Result<AssetRecord, RpinError> {
        let outcome = self.revalidate_outcome(asset, false)?;
        self.load_asset(&outcome.asset_id)
    }

    /// Monotonically tighten the policy of a registered asset
    /// (`rpin policy <asset> [--sensitivity <level>] [--license <kind>] [--quarantine] [--json]`).
    ///
    /// # Errors
    ///
    /// Returns `UnknownAsset` (20) if `asset` is not registered,
    /// `InvalidReference` (10) if no policy flags are supplied, or
    /// `PolicyDenied` (31) if a requested sensitivity or license value would
    /// downgrade the asset's existing policy.
    pub fn update_policy(
        &mut self,
        asset: &str,
        update: &PolicyUpdate,
    ) -> Result<PolicyOutcome, RpinError> {
        if !update.has_any() {
            return Err(RpinError::invalid(
                "rpin policy requires at least one of --sensitivity, --license, or --quarantine",
            ));
        }
        if update.quarantine && update.unquarantine {
            return Err(RpinError::invalid(
                "--quarantine and --unquarantine cannot be combined",
            ));
        }
        if update.admin != update.reason.is_some() {
            return Err(RpinError::invalid(
                "--admin and --reason must be provided together",
            ));
        }
        let record = self.load_asset(asset)?;
        let canonical_reference = preferred_canonical_reference(&self.conn, &record.asset_id)?;
        let reason = update.reason.as_deref().map(validate_title).transpose()?;

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| RpinError::invalid(format!("failed to start policy transaction: {e}")))?;
        let previous_policy = load_policy_tx(&tx, &record.asset_id)?;
        let new_policy = resolve_policy_update(update, previous_policy, &canonical_reference)?;
        let changed = new_policy != previous_policy;
        if changed {
            tx.execute(
                "UPDATE assets SET sensitivity = ?1, license = ?2, quarantine = ?3 WHERE asset_id = ?4",
                params![
                    new_policy.sensitivity.as_str(),
                    new_policy.license.as_str(),
                    i64::from(new_policy.quarantine),
                    record.asset_id
                ],
            )
            .map_err(|e| RpinError::invalid(format!("failed to update asset policy: {e}")))?;
            record_policy_event_tx(
                &tx,
                &record.asset_id,
                previous_policy,
                new_policy,
                update.admin,
                reason.as_deref(),
            )?;
        }
        tx.commit()
            .map_err(|e| RpinError::invalid(format!("failed to commit policy transaction: {e}")))?;

        Ok(PolicyOutcome {
            schema_version: 1,
            changed,
            canonical_reference,
            asset_id: record.asset_id,
            previous_policy,
            policy: new_policy,
            admin_override: update.admin,
            reason,
        })
    }

    /// Update descriptive metadata (`title`, `notes`, `tags`) on a registered
    /// asset (`rpin meta <asset> ...`).
    ///
    /// # Errors
    ///
    /// Returns `UnknownAsset` (20) if `asset` is not registered, or
    /// `InvalidReference` (10) if no metadata flags are supplied or any title,
    /// notes, or tag value is invalid.
    pub fn update_metadata(
        &mut self,
        asset: &str,
        update: &MetaUpdate,
    ) -> Result<MetaOutcome, RpinError> {
        if !update.has_any() {
            return Err(RpinError::invalid(
                "rpin meta requires at least one of --title, --clear-title, --notes, --clear-notes, --tag, or --untag",
            ));
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| RpinError::invalid(format!("failed to start meta transaction: {e}")))?;
        let record = load_asset_conn(&tx, asset)?;
        let canonical_reference = preferred_canonical_reference(&tx, &record.asset_id)?;
        if let Some(title) = &update.title {
            let title = title.as_deref().map(validate_title).transpose()?;
            tx.execute(
                "UPDATE assets SET title = ?1 WHERE asset_id = ?2",
                params![title, record.asset_id],
            )
            .map_err(|e| RpinError::invalid(format!("failed to update asset title: {e}")))?;
        }
        if let Some(notes) = &update.notes {
            let notes = notes.as_deref().map(validate_notes).transpose()?;
            tx.execute(
                "UPDATE assets SET notes = ?1 WHERE asset_id = ?2",
                params![notes, record.asset_id],
            )
            .map_err(|e| RpinError::invalid(format!("failed to update asset notes: {e}")))?;
        }

        for tag in normalize_tags(&update.add_tags)? {
            tx.execute(
                "INSERT OR IGNORE INTO asset_tags (asset_id, tag) VALUES (?1, ?2)",
                params![record.asset_id, tag],
            )
            .map_err(|e| RpinError::invalid(format!("failed to add tag '{tag}': {e}")))?;
        }
        for tag in normalize_tags(&update.remove_tags)? {
            tx.execute(
                "DELETE FROM asset_tags WHERE asset_id = ?1 AND tag = ?2",
                params![record.asset_id, tag],
            )
            .map_err(|e| RpinError::invalid(format!("failed to remove tag '{tag}': {e}")))?;
        }
        let updated = load_asset_conn(&tx, &record.asset_id)?;
        tx.commit()
            .map_err(|e| RpinError::invalid(format!("failed to commit asset metadata: {e}")))?;

        let changed = updated.title != record.title
            || updated.notes != record.notes
            || updated.tags != record.tags;

        Ok(MetaOutcome {
            schema_version: 1,
            changed,
            canonical_reference,
            asset_id: updated.asset_id,
            title: updated.title,
            notes: updated.notes,
            tags: updated.tags,
            captured_at: updated.captured_at,
        })
    }
}

fn preferred_canonical_reference(conn: &Connection, asset_id: &str) -> Result<String, RpinError> {
    let (aliases, retired_aliases) = list_aliases_split_conn(conn, asset_id)?;
    let preferred = aliases
        .first()
        .or_else(|| retired_aliases.first())
        .map_or(asset_id, String::as_str);
    Ok(format!("rpin:{preferred}"))
}

fn audit_target(
    record: &AssetRecord,
    root: &Path,
    path: &Path,
) -> io::Result<(AuditStatus, &'static str, Option<String>)> {
    let metadata = fs::metadata(path)?;
    let kind_matches = match record.entry_kind {
        EntryKind::File => metadata.is_file(),
        EntryKind::Directory => metadata.is_dir(),
    };
    if !kind_matches {
        return Ok((
            AuditStatus::MissingFile,
            "filesystem entry kind does not match registered entry_kind",
            None,
        ));
    }
    let canonical_target = canonicalize_clean(path)?;
    if relative_components_within(&canonical_target, root).is_none() {
        return Ok((
            AuditStatus::MissingFile,
            "target path escapes its storage root",
            None,
        ));
    }
    if record.entry_kind == EntryKind::Directory {
        return Ok((AuditStatus::Ok, "directory present", None));
    }
    if let Some(ref expected_sha) = record.sha256 {
        let (actual_sha, _) = sha256_reader(fs::File::open(canonical_target)?)?;
        if actual_sha == *expected_sha {
            Ok((
                AuditStatus::Ok,
                "verified against recorded SHA-256",
                Some(actual_sha),
            ))
        } else {
            Ok((
                AuditStatus::HashMismatch,
                "file content differs from recorded SHA-256",
                Some(actual_sha),
            ))
        }
    } else if record.size_bytes.is_some_and(|s| s != metadata.len()) {
        Ok((
            AuditStatus::HashMismatch,
            "file size differs from recorded registration size",
            None,
        ))
    } else {
        Ok((AuditStatus::Ok, "file present (lazy SHA-256 pending)", None))
    }
}

fn check_existing_file_outcome(
    record: &AssetRecord,
    current_path: &Path,
    metadata: &fs::Metadata,
) -> Result<RepairOutcome, RpinError> {
    if let Some(ref expected_sha) = record.sha256 {
        let (actual_sha, _) = compute_file_sha256(current_path)?;
        if actual_sha == *expected_sha {
            Ok(RepairOutcome::Ok)
        } else {
            Ok(RepairOutcome::HashMismatchNeedsRevalidate)
        }
    } else if record.size_bytes.is_some_and(|s| s != metadata.len()) {
        Ok(RepairOutcome::HashMismatchNeedsRevalidate)
    } else {
        Ok(RepairOutcome::Ok)
    }
}

fn check_existing_repair_target(
    record: &AssetRecord,
    current_path: &Path,
    canonical_root: &Path,
) -> Result<RepairOutcome, RpinError> {
    let canonical_current = canonicalize_clean(current_path)
        .map_err(|_| RpinError::missing_file("failed to canonicalize repair target"))?;
    if relative_components_within(&canonical_current, canonical_root).is_none() {
        return Err(RpinError::missing_file(
            "registered repair target escapes its storage root",
        ));
    }
    let metadata = fs::metadata(&canonical_current).map_err(|e| {
        RpinError::missing_file(format!(
            "failed to inspect repair target '{}': {e}",
            canonical_current.display()
        ))
    })?;
    check_existing_file_outcome(record, &canonical_current, &metadata)
}

fn resolve_policy_update(
    update: &PolicyUpdate,
    previous: Policy,
    canonical_reference: &str,
) -> Result<Policy, RpinError> {
    if !update.admin {
        if update.unquarantine {
            return Err(RpinError::policy_denied(
                "unquarantine requires --admin with --reason",
            ));
        }
        if let Some(requested) = update.sensitivity
            && requested < previous.sensitivity
        {
            return Err(RpinError::policy_denied(format!(
                "cannot downgrade sensitivity for '{}' from '{}' to '{}'",
                canonical_reference,
                previous.sensitivity.as_str(),
                requested.as_str()
            )));
        }
        if let Some(requested) = update.license
            && requested < previous.license
        {
            return Err(RpinError::policy_denied(format!(
                "cannot downgrade license for '{}' from '{}' to '{}'",
                canonical_reference,
                previous.license.as_str(),
                requested.as_str()
            )));
        }
    }
    Ok(Policy {
        sensitivity: update.sensitivity.unwrap_or(previous.sensitivity),
        license: update.license.unwrap_or(previous.license),
        quarantine: if update.unquarantine {
            false
        } else {
            previous.quarantine || update.quarantine
        },
    })
}

fn record_policy_event_tx(
    tx: &Transaction<'_>,
    asset_id: &str,
    previous: Policy,
    new: Policy,
    admin_override: bool,
    reason: Option<&str>,
) -> Result<(), RpinError> {
    tx.execute(
        "INSERT INTO policy_events (
             asset_id, previous_sensitivity, previous_license, previous_quarantine,
             sensitivity, license, quarantine, admin_override, reason, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            asset_id,
            previous.sensitivity.as_str(),
            previous.license.as_str(),
            i64::from(previous.quarantine),
            new.sensitivity.as_str(),
            new.license.as_str(),
            i64::from(new.quarantine),
            i64::from(admin_override),
            reason,
            crate::registry::current_unix_seconds()
        ],
    )
    .map_err(|e| RpinError::invalid(format!("failed to record policy audit event: {e}")))?;
    Ok(())
}

fn make_audit_entry(
    record: AssetRecord,
    canonical_reference: String,
    status: AuditStatus,
    detail: String,
    current_sha256: Option<String>,
) -> AssetAuditEntry {
    AssetAuditEntry {
        asset_id: record.asset_id,
        canonical_reference,
        entry_kind: record.entry_kind,
        root: record.root_name,
        relative_path: record.relative_path,
        status,
        detail,
        recorded_sha256: record.sha256,
        current_sha256,
        policy: record.policy,
    }
}

fn make_repair_entry(
    record: AssetRecord,
    canonical_reference: String,
    outcome: RepairOutcome,
    matches: RelocationMatches,
) -> RepairEntry {
    RepairEntry {
        asset_id: record.asset_id,
        canonical_reference,
        root: record.root_name,
        previous_relative_path: record.relative_path,
        repaired_relative_path: None,
        outcome,
        candidates: matches.available,
        registered_matches: matches.registered,
    }
}

/// Format an [`AuditReport`] as concise human-readable text.
#[must_use]
pub fn format_audit_text(report: &AuditReport) -> String {
    let mut out = String::new();
    let health_label = if report.healthy { "HEALTHY" } else { "ISSUES" };
    let _ = writeln!(
        out,
        "audit: {health_label} (roots: {} total, {} offline; assets: {} total, {} ok, {} offline_root, {} missing_file, {} hash_mismatch, {} permission_denied, {} unreadable)",
        report.summary.total_roots,
        report.summary.offline_roots,
        report.summary.total_assets,
        report.summary.ok_assets,
        report.summary.offline_root_assets,
        report.summary.missing_file_assets,
        report.summary.hash_mismatch_assets,
        report.summary.permission_denied_assets,
        report.summary.unreadable_assets
    );
    for root in &report.roots {
        let _ = writeln!(
            out,
            "root {} [{}]: {}",
            root.root, root.status, root.local_path
        );
    }
    for asset in &report.assets {
        let _ = writeln!(
            out,
            "asset {} ({}) [{}]: {}/{} - {}",
            asset.canonical_reference,
            asset.asset_id,
            asset.status.as_str(),
            asset.root,
            asset.relative_path,
            asset.detail
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::AddOptions;
    use tempfile::TempDir;

    #[test]
    fn editing_notes_preserves_a_concurrent_title_edit() {
        use std::sync::{OnceLock, mpsc};
        use std::{thread, time::Duration};

        static WAITING: OnceLock<mpsc::Sender<()>> = OnceLock::new();

        let temp = TempDir::new().unwrap();
        let db = temp.path().join("registry.sqlite3");
        let file = temp.path().join("manual.txt");
        fs::write(&file, "manual").unwrap();
        let mut first = Registry::open(&db).unwrap();
        first.set_root("docs", temp.path()).unwrap();
        let asset = first.add_asset(&file, &AddOptions::default()).unwrap();
        let mut second = Registry::open(&db).unwrap();

        // Release the first writer only once SQLite observes the second writer waiting.
        let (sender, receiver) = mpsc::channel();
        WAITING.set(sender).unwrap();
        second
            .conn
            .busy_handler(Some(|attempt| {
                if attempt == 0 {
                    let _ = WAITING.get().unwrap().send(());
                }
                thread::sleep(Duration::from_millis(2));
                attempt < 2500
            }))
            .unwrap();
        let tx = first.conn.transaction().unwrap();
        tx.execute(
            "UPDATE assets SET title = 'New title' WHERE asset_id = ?1",
            [&asset.asset_id],
        )
        .unwrap();
        let id = asset.asset_id.clone();
        let editor = thread::spawn(move || {
            second.update_metadata(
                &id,
                &MetaUpdate {
                    notes: Some(Some("New notes".into())),
                    ..Default::default()
                },
            )
        });
        let blocked = receiver.recv_timeout(Duration::from_secs(5));
        tx.commit().unwrap();
        blocked.unwrap();
        let outcome = editor.join().unwrap().unwrap();
        assert!(outcome.changed);
        assert_eq!(outcome.title.as_deref(), Some("New title"));
        assert_eq!(outcome.notes.as_deref(), Some("New notes"));
        let persisted = first.load_asset(&asset.asset_id).unwrap();
        assert_eq!(
            (persisted.title, persisted.notes),
            (outcome.title, outcome.notes)
        );
    }

    #[test]
    fn apply_verified_repairs_aborts_when_physical_root_was_remapped() {
        let temp = TempDir::new().unwrap();
        let db_path = temp.path().join("rpin.sqlite3");
        let root_a = temp.path().join("root-a");
        let root_b = temp.path().join("root-b");
        fs::create_dir_all(&root_a).unwrap();
        fs::create_dir_all(&root_b).unwrap();
        let original = root_a.join("manual.pdf");
        fs::write(&original, b"%PDF-1.7 repair root remap").unwrap();

        let mut reg = Registry::open(&db_path).unwrap();
        reg.set_root("manuals", &root_a).unwrap();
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
        fs::rename(original, root_a.join("moved.pdf")).unwrap();
        let mut scanned_roots = HashMap::new();
        let mut entries = vec![
            reg.inspect_repair_asset(&added.asset_id, &mut scanned_roots)
                .unwrap(),
        ];
        assert_eq!(entries[0].outcome, RepairOutcome::UniqueCandidateFound);
        for name in ["moved.pdf", "duplicate.pdf"] {
            fs::copy(root_a.join("moved.pdf"), root_b.join(name)).unwrap();
        }
        reg.set_root("manuals", &root_b).unwrap();
        let verified = reg
            .verify_repair_candidates(&entries, &scanned_roots)
            .unwrap();
        let err = reg
            .apply_verified_repairs(&mut entries, verified, &scanned_roots)
            .unwrap_err();
        assert!(
            err.detail.contains("changed concurrently"),
            "{}",
            err.detail
        );
        assert_eq!(
            reg.load_asset(&added.asset_id).unwrap().relative_path,
            "manual.pdf"
        );
    }
}
