//! Capture outcomes, reverse lookup (`of`), read-only registry auditing
//! (`audit`), guided relocation candidate inspection (`repair`), and explicit
//! in-place content revalidation (`revalidate`).

use std::fmt::Write as _;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde::Serialize;

use crate::reference::{Fragment, Reference, parse_alias};
use crate::registry::{
    AssetRecord, CaptureOptions, CaptureRevision, EntryKind, License, Policy, Registry, RpinError,
    Sensitivity, canonicalize_clean, compute_file_sha256, extract_mtime_ns, join_relative,
    normalize_tags, relative_components_within, resolve_git_head, scan_directory_for_hash,
    validate_file_fragment, validate_notes, validate_title, verify_git_revision,
};
use crate::{CaptureOutputFlags, application::CaptureSource};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CaptureOutcome {
    pub schema_version: u32,
    pub canonical_reference: String,
    pub markdown_link: String,
    pub asset_id: String,
    pub entry_kind: EntryKind,
    pub root: String,
    pub relative_path: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    pub fragment: Option<Fragment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<u64>,
    pub created: bool,
}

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

struct CaptureContent {
    entry_kind: EntryKind,
    revision: Option<String>,
    fingerprint: Option<(String, u64)>,
}

impl CaptureContent {
    fn verify(root: &Path, path: &Path, options: &CaptureOptions) -> Result<Self, RpinError> {
        let metadata = fs::metadata(path).map_err(|e| {
            RpinError::missing_file(format!(
                "cannot inspect capture path '{}': {e}",
                path.display()
            ))
        })?;
        let entry_kind = if metadata.is_file() {
            EntryKind::File
        } else if metadata.is_dir() {
            EntryKind::Directory
        } else {
            return Err(RpinError::invalid(
                "capture path must be a regular file or directory",
            ));
        };
        if options.fragment.is_some() && entry_kind != EntryKind::File {
            return Err(RpinError::invalid(
                "fragment selector requires a regular file target",
            ));
        }
        validate_file_fragment(path, options.fragment.as_ref())?;
        if let Some(revision) = &options.revision {
            if entry_kind != EntryKind::File {
                return Err(RpinError::invalid(
                    "git revision pinning requires a regular file target",
                ));
            }
            let revision = match revision {
                CaptureRevision::Head => resolve_git_head(root, path)?,
                CaptureRevision::Commit(rev) => rev.clone(),
            };
            let (commit, sha, size) = verify_git_revision(root, path, &revision, true)?;
            return Ok(Self {
                entry_kind,
                revision: Some(commit),
                fingerprint: Some((sha, size)),
            });
        }
        let fingerprint = (entry_kind == EntryKind::File && !options.folder_member)
            .then(|| compute_file_sha256(path))
            .transpose()?;
        Ok(Self {
            entry_kind,
            revision: None,
            fingerprint,
        })
    }
}

impl Registry {
    /// Capture a structured [`CaptureOutcome`] for `path`, validating any
    /// requested Git revision or fragment selector before writing to the
    /// registry.
    ///
    /// # Errors
    ///
    /// Returns a typed [`RpinError`] if `path` is missing, outside configured
    /// roots, fails Git revision verification, or has an out-of-bounds line
    /// range.
    pub fn capture_outcome(
        &mut self,
        path: &Path,
        options: &CaptureOptions,
    ) -> Result<CaptureOutcome, RpinError> {
        self.capture_with_history(path, options, None)
    }

    pub(crate) fn capture_with_history(
        &self,
        path: &Path,
        options: &CaptureOptions,
        history: Option<(CaptureSource, CaptureOutputFlags)>,
    ) -> Result<CaptureOutcome, RpinError> {
        let canonical_target = canonicalize_clean(path).map_err(|e| {
            RpinError::missing_file(format!("failed to canonicalize capture path: {e}"))
        })?;
        let (root_name, relative_path) = self.map_path_to_root(&canonical_target)?;
        let canonical_root = self.resolve_root_dir(&root_name)?;

        let CaptureContent {
            entry_kind,
            revision,
            fingerprint,
        } = CaptureContent::verify(&canonical_root, &canonical_target, options)?;
        let tx = self.registration_transaction()?;
        if self.map_path_to_root(&canonical_target)? != (root_name.clone(), relative_path.clone())
            || self.resolve_root_dir(&root_name)? != canonical_root
        {
            return Err(RpinError::invalid("storage root changed during capture"));
        }
        let (record, members, created) = self.resolve_or_register_capture_target(
            &tx,
            &canonical_target,
            &root_name,
            &relative_path,
            options,
        )?;
        if !options.folder_member && record.entry_kind != entry_kind {
            return Err(RpinError::missing_file(
                "capture target differs from the registered entry kind",
            ));
        }
        if !options.folder_member
            && let Some((expected_sha, expected_size)) = fingerprint
        {
            Self::persist_capture_fingerprint(
                &tx,
                &record,
                &canonical_target,
                &expected_sha,
                expected_size,
                revision.is_some(),
            )?;
        }

        let asset_ident = if let Some(ref explicit_alias) = options.add.alias {
            parse_alias(explicit_alias)?
        } else {
            let (active_aliases, _) = self.list_aliases_split(&record.asset_id)?;
            active_aliases
                .into_iter()
                .next()
                .unwrap_or_else(|| record.asset_id.clone())
        };

        let reference = Reference {
            asset: asset_ident,
            revision: revision.clone(),
            members: members.clone(),
            fragment: options.fragment.clone(),
        };
        let canonical_reference = reference.to_string();
        crate::reference::parse(&canonical_reference)?;
        let label = if members.is_empty()
            && let Some(ref title) = record.title
        {
            title.as_str()
        } else {
            path.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&reference.asset)
        };
        let markdown_link = format!("[{label}]({canonical_reference})");

        let outcome = CaptureOutcome {
            schema_version: 1,
            canonical_reference,
            markdown_link,
            asset_id: record.asset_id,
            entry_kind,
            root: root_name,
            relative_path,
            members,
            revision,
            fragment: options.fragment.clone(),
            title: record.title,
            notes: record.notes,
            tags: record.tags,
            captured_at: record.captured_at,
            created,
        };
        if let Some((source, flags)) = history {
            Self::record_capture_history(&tx, &outcome, source, flags)?;
        }
        tx.commit()
            .map_err(|e| RpinError::invalid(format!("failed to commit capture: {e}")))?;
        Ok(outcome)
    }

    fn resolve_or_register_capture_target(
        &self,
        tx: &Transaction<'_>,
        path: &Path,
        root_name: &str,
        relative_path: &str,
        options: &CaptureOptions,
    ) -> Result<(AssetRecord, Vec<String>, bool), RpinError> {
        if options.folder_member {
            if options.add.alias.is_some()
                || options.add.has_explicit_policy()
                || options.add.title.is_some()
                || options.add.notes.is_some()
                || !options.add.tags.is_empty()
            {
                return Err(RpinError::invalid(
                    "--folder-member cannot be combined with --alias, policy, or metadata flags",
                ));
            }
            if let Some((dir_id, member_parts)) =
                self.find_enclosing_directory_asset(root_name, relative_path)?
            {
                Ok((self.load_asset(&dir_id)?, member_parts, false))
            } else {
                Err(RpinError::invalid(
                    "--folder-member requires an enclosing registered directory asset",
                ))
            }
        } else {
            let (record, created) = self.register_asset_tx(tx, path, &options.add)?;
            if record.root_name != root_name || record.relative_path != relative_path {
                return Err(RpinError::missing_file(
                    "capture target changed location during registration",
                ));
            }
            Ok((record, Vec::new(), created))
        }
    }

    /// Perform a read-only reverse lookup for `path` (`rpin of <path>`),
    /// returning the registered asset (or enclosing folder asset + member path)
    /// and its live verification state without modifying the registry.
    ///
    /// # Errors
    ///
    /// Returns `MissingFile` (22) if `path` does not exist, `UnmappedRoot` (21)
    /// if `path` is outside all configured storage roots, or `UnknownAsset`
    /// (20) if `path` is not registered.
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
        let (root_name, relative_path) = self.map_path_to_root(&canonical_target)?;

        let (match_kind, record, members) =
            if let Some(exact_id) = self.find_asset_by_location(&root_name, &relative_path)? {
                (
                    ReverseMatchKind::ExactAsset,
                    self.load_asset(&exact_id)?,
                    Vec::new(),
                )
            } else if let Some((dir_id, member_parts)) =
                self.find_enclosing_directory_asset(&root_name, &relative_path)?
            {
                (
                    ReverseMatchKind::FolderMember,
                    self.load_asset(&dir_id)?,
                    member_parts,
                )
            } else {
                return Err(RpinError::unknown_asset(format!(
                    "path '{relative_path}' in root '{root_name}' is not registered"
                )));
            };

        let (aliases, retired_aliases) = self.list_aliases_split(&record.asset_id)?;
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
            resolved_path: canonical_target.to_string_lossy().into_owned(),
            verification,
            policy: record.policy,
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
        let mut assets = Vec::with_capacity(ids.len());

        for id in ids {
            let entry = self.audit_single_asset(&id)?;
            match entry.status {
                AuditStatus::Ok => ok_assets += 1,
                AuditStatus::OfflineRoot => offline_root_assets += 1,
                AuditStatus::MissingFile => missing_file_assets += 1,
                AuditStatus::HashMismatch => hash_mismatch_assets += 1,
                AuditStatus::PermissionDenied => permission_denied_assets += 1,
            }
            assets.push(entry);
        }

        let healthy = offline_roots == 0
            && offline_root_assets == 0
            && missing_file_assets == 0
            && hash_mismatch_assets == 0
            && permission_denied_assets == 0;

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
            },
            roots,
            assets,
        })
    }

    fn preferred_canonical_reference(&self, asset_id: &str) -> Result<String, RpinError> {
        let (aliases, retired_aliases) = self.list_aliases_split(asset_id)?;
        let preferred = aliases
            .first()
            .or_else(|| retired_aliases.first())
            .map_or(asset_id, String::as_str);
        Ok(format!("rpin:{preferred}"))
    }

    fn audit_single_asset(&self, asset_id: &str) -> Result<AssetAuditEntry, RpinError> {
        let record = self.load_asset(asset_id)?;
        let canonical_reference = self.preferred_canonical_reference(&record.asset_id)?;

        let Ok(canonical_root) = self.resolve_root_dir(&record.root_name) else {
            let (status, detail) = self.audit_unavailable_root(&record.root_name)?;
            return Ok(make_audit_entry(
                record,
                canonical_reference,
                status,
                &detail,
                None,
            ));
        };

        let target_path = join_relative(&canonical_root, &record.relative_path);
        let metadata = match fs::metadata(&target_path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                let detail = format!("permission denied accessing '{}'", target_path.display());
                return Ok(make_audit_entry(
                    record,
                    canonical_reference,
                    AuditStatus::PermissionDenied,
                    &detail,
                    None,
                ));
            }
            Err(_) => {
                return Ok(make_audit_entry(
                    record,
                    canonical_reference,
                    AuditStatus::MissingFile,
                    "target does not exist at registered relative path",
                    None,
                ));
            }
        };

        let kind_matches = match record.entry_kind {
            EntryKind::File => metadata.is_file(),
            EntryKind::Directory => metadata.is_dir(),
        };
        if !kind_matches {
            return Ok(make_audit_entry(
                record,
                canonical_reference,
                AuditStatus::MissingFile,
                "filesystem entry kind does not match registered entry_kind",
                None,
            ));
        }

        let Ok(canonical_target) = canonicalize_clean(&target_path) else {
            return Ok(make_audit_entry(
                record,
                canonical_reference,
                AuditStatus::MissingFile,
                "failed to canonicalize target path",
                None,
            ));
        };

        if relative_components_within(&canonical_target, &canonical_root).is_none() {
            return Ok(make_audit_entry(
                record,
                canonical_reference,
                AuditStatus::MissingFile,
                "target path escapes its storage root",
                None,
            ));
        }

        let (status, detail, current_sha256) =
            audit_target_content(&record, &canonical_target, &metadata)?;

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
    /// `AmbiguousRelocation` (23) when `dry_run` is `false` and multiple
    /// identical files match.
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

        let mut entries = Vec::with_capacity(ids.len());
        for id in &ids {
            entries.push(self.repair_single_asset(id, true)?);
        }

        if dry_run {
            return Ok(RepairReport {
                schema_version: 1,
                dry_run,
                entries,
            });
        }

        if let Some(entry) = entries
            .iter()
            .find(|entry| entry.outcome == RepairOutcome::AmbiguousCandidates)
        {
            return Err(RpinError::ambiguous_relocation(format!(
                "found {} identical candidates for '{}' in root '{}': {}",
                entry.candidates.len(),
                entry.canonical_reference,
                entry.root,
                entry.candidates.join(", ")
            )));
        }

        let verified_repairs = self.verify_repair_candidates(&entries)?;
        self.apply_verified_repairs(&mut entries, verified_repairs)?;

        Ok(RepairReport {
            schema_version: 1,
            dry_run,
            entries,
        })
    }

    fn verify_repair_candidates(
        &self,
        entries: &[RepairEntry],
    ) -> Result<Vec<VerifiedRepair>, RpinError> {
        let mut verified_repairs = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            if entry.outcome != RepairOutcome::UniqueCandidateFound {
                continue;
            }
            let Some(new_rel) = entry.candidates.first() else {
                continue;
            };
            let canonical_root = self.resolve_root_dir(&entry.root)?;
            let candidate = join_relative(&canonical_root, new_rel);
            let canonical_candidate = canonicalize_clean(&candidate).map_err(|_| {
                RpinError::missing_file("repair candidate changed during preflight")
            })?;
            if relative_components_within(&canonical_candidate, &canonical_root).is_none() {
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
    ) -> Result<(), RpinError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| RpinError::invalid(format!("failed to start repair transaction: {e}")))?;
        for repair in &verified_repairs {
            let entry = &entries[repair.entry_index];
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

    fn repair_single_asset(
        &mut self,
        asset_id: &str,
        dry_run: bool,
    ) -> Result<RepairEntry, RpinError> {
        let record = self.load_asset(asset_id)?;
        if record.entry_kind != EntryKind::File {
            return Err(RpinError::invalid(
                "repair is only supported for file assets",
            ));
        }
        let canonical_reference = self.preferred_canonical_reference(&record.asset_id)?;

        let Ok(canonical_root) = self.resolve_root_dir(&record.root_name) else {
            return Ok(make_repair_entry(
                record,
                canonical_reference,
                None,
                RepairOutcome::OfflineRoot,
                Vec::new(),
            ));
        };

        let current_path = join_relative(&canonical_root, &record.relative_path);
        if current_path.is_file() {
            let outcome = check_existing_repair_target(&record, &current_path, &canonical_root)?;
            return Ok(make_repair_entry(
                record,
                canonical_reference,
                None,
                outcome,
                Vec::new(),
            ));
        }

        let (Some(expected_sha), Some(expected_size)) = (record.sha256.clone(), record.size_bytes)
        else {
            return Ok(make_repair_entry(
                record,
                canonical_reference,
                None,
                RepairOutcome::UnhashedCannotScan,
                Vec::new(),
            ));
        };

        let mut raw_matches = Vec::new();
        scan_directory_for_hash(
            &canonical_root,
            &canonical_root,
            expected_size,
            &expected_sha,
            &mut raw_matches,
        )?;
        raw_matches.sort_by(|a, b| a.0.cmp(&b.0));
        let candidates: Vec<String> = raw_matches.iter().map(|(rel, _)| rel.clone()).collect();

        match raw_matches.as_slice() {
            [] => Ok(make_repair_entry(
                record,
                canonical_reference,
                None,
                RepairOutcome::NoCandidates,
                candidates,
            )),
            [(new_rel, mtime_ns)] if dry_run => {
                let _ = (new_rel, mtime_ns);
                Ok(make_repair_entry(
                    record,
                    canonical_reference,
                    None,
                    RepairOutcome::UniqueCandidateFound,
                    candidates,
                ))
            }
            [(new_rel, mtime_ns)] => {
                self.conn
                    .execute(
                        "UPDATE assets SET relative_path = ?1, mtime_ns = ?2 WHERE asset_id = ?3",
                        params![new_rel, mtime_ns, record.asset_id],
                    )
                    .map_err(|e| {
                        RpinError::invalid(format!("failed to update repaired path: {e}"))
                    })?;
                Ok(make_repair_entry(
                    record,
                    canonical_reference,
                    Some(new_rel.clone()),
                    RepairOutcome::Repaired,
                    candidates,
                ))
            }
            _ if dry_run => Ok(make_repair_entry(
                record,
                canonical_reference,
                None,
                RepairOutcome::AmbiguousCandidates,
                candidates,
            )),
            _ => Err(RpinError::ambiguous_relocation(format!(
                "found {} identical candidates for '{}' in root '{}': {}",
                candidates.len(),
                canonical_reference,
                record.root_name,
                candidates.join(", ")
            ))),
        }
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
        let record = self.load_asset(asset)?;
        if record.entry_kind != EntryKind::File {
            return Err(RpinError::invalid(
                "revalidate is only supported for file assets",
            ));
        }
        let canonical_reference = self.preferred_canonical_reference(&record.asset_id)?;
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

        if !dry_run {
            let size_db = i64::try_from(new_size_bytes)
                .map_err(|_| RpinError::invalid("file size exceeds SQLite integer range"))?;
            let mtime_ns = extract_mtime_ns(&metadata);
            self.conn
                .execute(
                    "UPDATE assets SET sha256 = ?1, size_bytes = ?2, mtime_ns = ?3 WHERE asset_id = ?4",
                    params![new_sha256, size_db, mtime_ns, record.asset_id],
                )
                .map_err(|e| RpinError::invalid(format!("failed to revalidate asset: {e}")))?;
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
        let canonical_reference = self.preferred_canonical_reference(&record.asset_id)?;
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
        let record = self.load_asset(asset)?;
        let canonical_reference = self.preferred_canonical_reference(&record.asset_id)?;

        let new_title = match &update.title {
            Some(Some(raw)) => Some(validate_title(raw)?),
            Some(None) => None,
            None => record.title.clone(),
        };
        let new_notes = match &update.notes {
            Some(Some(raw)) => Some(validate_notes(raw)?),
            Some(None) => None,
            None => record.notes.clone(),
        };
        let add_tags = normalize_tags(&update.add_tags)?;
        let remove_tags = normalize_tags(&update.remove_tags)?;

        let tx = self
            .conn
            .transaction()
            .map_err(|e| RpinError::invalid(format!("failed to start meta transaction: {e}")))?;
        tx.execute(
            "UPDATE assets SET title = ?1, notes = ?2 WHERE asset_id = ?3",
            params![new_title, new_notes, record.asset_id],
        )
        .map_err(|e| RpinError::invalid(format!("failed to update asset metadata: {e}")))?;

        for tag in &add_tags {
            tx.execute(
                "INSERT OR IGNORE INTO asset_tags (asset_id, tag) VALUES (?1, ?2)",
                params![record.asset_id, tag],
            )
            .map_err(|e| RpinError::invalid(format!("failed to add tag '{tag}': {e}")))?;
        }
        for tag in &remove_tags {
            tx.execute(
                "DELETE FROM asset_tags WHERE asset_id = ?1 AND tag = ?2",
                params![record.asset_id, tag],
            )
            .map_err(|e| RpinError::invalid(format!("failed to remove tag '{tag}': {e}")))?;
        }
        tx.commit()
            .map_err(|e| RpinError::invalid(format!("failed to commit asset metadata: {e}")))?;

        let updated = self.load_asset(&record.asset_id)?;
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

fn audit_target_content(
    record: &AssetRecord,
    canonical_target: &Path,
    metadata: &fs::Metadata,
) -> Result<(AuditStatus, &'static str, Option<String>), RpinError> {
    if record.entry_kind == EntryKind::Directory {
        return Ok((AuditStatus::Ok, "directory present", None));
    }
    if let Some(ref expected_sha) = record.sha256 {
        let (actual_sha, _) = compute_file_sha256(canonical_target)?;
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
) -> Result<RepairOutcome, RpinError> {
    if let Some(ref expected_sha) = record.sha256 {
        let (actual_sha, _) = compute_file_sha256(current_path)?;
        if actual_sha == *expected_sha {
            Ok(RepairOutcome::Ok)
        } else {
            Ok(RepairOutcome::HashMismatchNeedsRevalidate)
        }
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
    check_existing_file_outcome(record, &canonical_current)
}

pub(crate) fn load_policy_tx(tx: &Transaction<'_>, asset_id: &str) -> Result<Policy, RpinError> {
    let (sens_raw, lic_raw, quarantine_int): (String, String, i64) = tx
        .query_row(
            "SELECT sensitivity, license, quarantine FROM assets WHERE asset_id = ?1",
            params![asset_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .map_err(|e| RpinError::invalid(format!("failed to reload asset policy: {e}")))?;
    Ok(Policy {
        sensitivity: Sensitivity::parse_str(&sens_raw)?,
        license: License::parse_str(&lic_raw)?,
        quarantine: quarantine_int != 0,
    })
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
    detail: &str,
    current_sha256: Option<String>,
) -> AssetAuditEntry {
    AssetAuditEntry {
        asset_id: record.asset_id,
        canonical_reference,
        entry_kind: record.entry_kind,
        root: record.root_name,
        relative_path: record.relative_path,
        status,
        detail: detail.to_owned(),
        recorded_sha256: record.sha256,
        current_sha256,
        policy: record.policy,
    }
}

fn make_repair_entry(
    record: AssetRecord,
    canonical_reference: String,
    repaired_relative_path: Option<String>,
    outcome: RepairOutcome,
    candidates: Vec<String>,
) -> RepairEntry {
    RepairEntry {
        asset_id: record.asset_id,
        canonical_reference,
        root: record.root_name,
        previous_relative_path: record.relative_path,
        repaired_relative_path,
        outcome,
        candidates,
    }
}

/// Format an [`AuditReport`] as concise human-readable text.
#[must_use]
pub fn format_audit_text(report: &AuditReport) -> String {
    let mut out = String::new();
    let health_label = if report.healthy { "HEALTHY" } else { "ISSUES" };
    let _ = writeln!(
        out,
        "audit: {health_label} (roots: {} total, {} offline; assets: {} total, {} ok, {} offline_root, {} missing_file, {} hash_mismatch, {} permission_denied)",
        report.summary.total_roots,
        report.summary.offline_roots,
        report.summary.total_assets,
        report.summary.ok_assets,
        report.summary.offline_root_assets,
        report.summary.missing_file_assets,
        report.summary.hash_mismatch_assets,
        report.summary.permission_denied_assets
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

/// Copy `text` to the system clipboard (or write to `RPIN_CLIPBOARD_FILE` when
/// set in the environment for isolated testing).
///
/// # Errors
///
/// Returns `HandlerUnavailable` (30) if the clipboard utility or target file
/// cannot be written.
pub fn copy_to_clipboard(text: &str) -> Result<(), RpinError> {
    if let Some(test_file) = std::env::var_os("RPIN_CLIPBOARD_FILE")
        && !test_file.is_empty()
    {
        let path = PathBuf::from(test_file);
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| {
                RpinError::handler_unavailable(format!("failed to create clipboard test dir: {e}"))
            })?;
        }
        fs::write(&path, text).map_err(|e| {
            RpinError::handler_unavailable(format!("failed to write RPIN_CLIPBOARD_FILE: {e}"))
        })?;
        return Ok(());
    }

    if cfg!(windows) {
        let system_root = std::env::var_os("SystemRoot")
            .unwrap_or_else(|| std::ffi::OsString::from(r"C:\Windows"));
        let clip_exe = PathBuf::from(system_root).join("System32").join("clip.exe");
        let mut cmd = Command::new(clip_exe);
        crate::hide_console_window(
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        );
        let mut child = cmd.spawn().map_err(|e| {
            RpinError::handler_unavailable(format!("failed to launch clip.exe: {e}"))
        })?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(text.as_bytes()).map_err(|e| {
                RpinError::handler_unavailable(format!("failed to write to clip.exe: {e}"))
            })?;
        }
        let status = child
            .wait()
            .map_err(|e| RpinError::handler_unavailable(format!("clip.exe wait failed: {e}")))?;
        if status.success() {
            return Ok(());
        }
        return Err(RpinError::handler_unavailable(
            "clip.exe exited with non-zero status",
        ));
    }

    Err(RpinError::handler_unavailable(
        "clipboard copy is not configured on this platform; set RPIN_CLIPBOARD_FILE",
    ))
}
