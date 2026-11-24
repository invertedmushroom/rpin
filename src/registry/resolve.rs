//! Single and batch reference resolution, folder-member matching, lazy SHA-256
//! verification, and cross-root policy propagation.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Transaction, params};
use unicode_normalization::UnicodeNormalization;

use super::fs_util::{
    canonicalize_clean, compute_file_sha256, join_relative, relative_components_within,
    validate_file_fragment,
};
use super::types::SqlResultExt;
use super::{
    AssetRecord, BatchResolveEntry, BatchResolveError, BatchResolveReport, BatchResolveSummary,
    EntryKind, LocationResolution, Policy, Registry, Resolution, RpinError, VerificationResolution,
    VerificationState,
};
use crate::fs_identity::{FileIdentity, identity};
use crate::git::resolve_git_file;
use crate::reference::{Fragment, Reference, validate_member};

struct ResolvedTarget<'a> {
    reference: &'a Reference,
    record: AssetRecord,
    aliases: Vec<String>,
    retired_aliases: Vec<String>,
    deprecated_alias: bool,
    canonical_root: &'a Path,
    asset_base: &'a Path,
}

impl Registry {
    /// Resolve a parsed `Reference` to its current filesystem path, fragment,
    /// policy, and content verification state.
    ///
    /// # Errors
    ///
    /// Returns `UnknownAsset` (20), `UnmappedRoot` (21), `MissingFile` (22), or
    /// `InvalidReference` (10).
    pub fn resolve(&mut self, reference: &Reference) -> Result<Resolution, RpinError> {
        let record = self.load_asset(&reference.asset)?;
        let (aliases, retired_aliases) = self.list_aliases_split(&record.asset_id)?;
        let deprecated_alias = retired_aliases.iter().any(|a| a == &reference.asset);
        let canonical_root = self.resolve_root_dir(&record.root_name)?;
        let asset_base = join_relative(&canonical_root, &record.relative_path);
        let entry_kind = record.entry_kind;
        let target = ResolvedTarget {
            reference,
            record,
            aliases,
            retired_aliases,
            deprecated_alias,
            canonical_root: &canonical_root,
            asset_base: &asset_base,
        };

        let mut resolution = match entry_kind {
            EntryKind::File => self.resolve_file_asset(target),
            EntryKind::Directory => Self::resolve_directory_asset(target),
        }?;
        resolution.policy = self.effective_asset_policy(&resolution)?;
        Ok(resolution)
    }

    fn effective_asset_policy(&mut self, resolution: &Resolution) -> Result<Policy, RpinError> {
        let target = Path::new(&resolution.location.resolved_path);
        let target_id = identity(target).map_err(|e| {
            RpinError::missing_file(format!(
                "failed to inspect resolved target '{}': {e}",
                target.display()
            ))
        })?;
        let mut directories = target
            .ancestors()
            .skip(1)
            .map(|dir| {
                identity(dir).map_err(|e| {
                    RpinError::policy_denied(format!(
                        "cannot verify enclosing folder policy at '{}': {e}",
                        dir.display()
                    ))
                })
            })
            .collect::<Result<Vec<_>, _>>()?;

        let tx = self
            .conn
            .transaction()
            .sql_err("failed to read asset policies")?;
        let mut policy = super::store::load_policy_tx(&tx, &resolution.asset_id)?;
        if resolution.entry_kind == EntryKind::File {
            policy = merge_stricter_policies_tx(
                &tx,
                EntryKind::File,
                policy,
                std::slice::from_ref(&target_id),
            )?;
        } else {
            directories.push(target_id);
        }
        merge_stricter_policies_tx(&tx, EntryKind::Directory, policy, &directories)
    }

    /// Resolve a batch of raw `rpin:` reference strings in a single call,
    /// recording per-entry outcomes and summary counts.
    pub fn resolve_batch(&mut self, raw_references: &[String]) -> BatchResolveReport {
        let mut results = Vec::with_capacity(raw_references.len());
        let mut resolved = 0usize;
        let mut failed = 0usize;

        for raw in raw_references {
            let outcome = crate::reference::parse(raw)
                .map_err(RpinError::from)
                .and_then(|parsed| self.resolve(&parsed));
            match outcome {
                Ok(resolution) => {
                    resolved += 1;
                    results.push(BatchResolveEntry::Ok {
                        input: raw.clone(),
                        resolution: Box::new(resolution),
                    });
                }
                Err(error) => {
                    failed += 1;
                    results.push(BatchResolveEntry::Error {
                        input: raw.clone(),
                        error: BatchResolveError {
                            kind: error.kind.name(),
                            code: error.kind.code(),
                            detail: error.detail,
                        },
                    });
                }
            }
        }

        BatchResolveReport {
            schema_version: 1,
            ok: failed == 0,
            summary: BatchResolveSummary {
                total: raw_references.len(),
                resolved,
                failed,
            },
            results,
        }
    }

    fn resolve_file_asset(&mut self, target: ResolvedTarget<'_>) -> Result<Resolution, RpinError> {
        let ResolvedTarget {
            reference,
            record,
            aliases,
            retired_aliases,
            deprecated_alias,
            canonical_root,
            asset_base,
        } = target;

        if !reference.members.is_empty() {
            return Err(RpinError::invalid(
                "file asset cannot be addressed with folder member segments",
            ));
        }
        let metadata = fs::metadata(asset_base).map_err(|_| {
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
        let canonical_file = canonicalize_clean(asset_base)
            .map_err(|_| RpinError::missing_file("failed to canonicalize resolved file path"))?;
        if relative_components_within(&canonical_file, canonical_root).is_none() {
            return Err(RpinError::missing_file(
                "resolved asset escapes its storage root",
            ));
        }

        let verification = if let Some(rev) = &reference.revision {
            resolve_git_file(
                canonical_root,
                &canonical_file,
                rev,
                reference.fragment.as_ref(),
            )?
        } else {
            let (sha, size) =
                self.verify_file_content(&record, &canonical_file, reference.fragment.as_ref())?;
            VerificationResolution {
                state: VerificationState::Verified,
                sha256: Some(sha),
                size_bytes: Some(size),
                revision: None,
                repository_path: None,
            }
        };

        let canonical_ref = Reference {
            asset: reference.asset.clone(),
            revision: verification.revision.clone(),
            members: Vec::new(),
            fragment: reference.fragment.clone(),
        };
        let resolved_path = canonical_file.to_string_lossy().into_owned();
        let mime = crate::opener::detect_mime_type(EntryKind::File, &resolved_path);

        Ok(Resolution {
            schema_version: 1,
            canonical_reference: canonical_ref.to_string(),
            asset_id: record.asset_id,
            aliases,
            retired_aliases,
            deprecated_alias,
            entry_kind: EntryKind::File,
            mime,
            location: LocationResolution {
                status: "resolved",
                root: record.root_name,
                relative_path: record.relative_path,
                resolved_path,
            },
            verification,
            policy: record.policy,
            title: record.title,
            notes: record.notes,
            tags: record.tags,
            captured_at: record.captured_at,
            fragment: reference.fragment.clone(),
        })
    }

    fn verify_file_content(
        &mut self,
        record: &AssetRecord,
        canonical_file: &Path,
        fragment: Option<&Fragment>,
    ) -> Result<(String, u64), RpinError> {
        let (sha, size, matched_page) =
            if let Some(Fragment::PdfAnnotation { page, fingerprint }) = fragment {
                let matched = crate::pdf::inspect_annotation(canonical_file, *page, fingerprint)?;
                (matched.sha256, matched.size_bytes, Some(*page))
            } else {
                let (sha, size) = compute_file_sha256(canonical_file)?;
                (sha, size, None)
            };
        if let Some(ref expected_sha) = record.sha256 {
            if *expected_sha != sha {
                return Err(RpinError::content_changed(
                    record,
                    canonical_file,
                    expected_sha,
                    &sha,
                    matched_page,
                ));
            }
        } else {
            let size_db = i64::try_from(size)
                .map_err(|_| RpinError::invalid("file size exceeds SQLite integer range"))?;
            let changed = self
                .conn
                .execute(
                    "UPDATE assets SET sha256 = ?1, size_bytes = ?2
                     WHERE asset_id = ?3 AND sha256 IS NULL",
                    params![sha, size_db, record.asset_id],
                )
                .sql_err("failed to store lazy SHA-256")?;
            if changed == 0 {
                let current = self.load_asset(&record.asset_id)?;
                if current.sha256.as_deref() != Some(&sha) || current.size_bytes != Some(size) {
                    return Err(RpinError::missing_file(
                        "file fingerprint changed concurrently during resolution",
                    ));
                }
            }
        }
        if matched_page.is_none() {
            validate_file_fragment(canonical_file, fragment)?;
        }
        Ok((sha, size))
    }

    fn resolve_directory_asset(target: ResolvedTarget<'_>) -> Result<Resolution, RpinError> {
        let ResolvedTarget {
            reference,
            record,
            aliases,
            retired_aliases,
            deprecated_alias,
            canonical_root,
            asset_base,
        } = target;

        let dir_meta = fs::metadata(asset_base).map_err(|_| {
            RpinError::missing_file(format!(
                "folder asset is missing at {}/{}",
                record.root_name, record.relative_path
            ))
        })?;
        if !dir_meta.is_dir() {
            return Err(RpinError::missing_file(
                "expected directory at folder asset path",
            ));
        }
        let canonical_asset_dir = canonicalize_clean(asset_base)
            .map_err(|_| RpinError::missing_file("failed to canonicalize folder asset path"))?;
        if relative_components_within(&canonical_asset_dir, canonical_root).is_none() {
            return Err(RpinError::missing_file(
                "folder asset escapes its storage root",
            ));
        }

        let (current_path, resolved_members) =
            resolve_member_chain(&canonical_asset_dir, &reference.members)?;

        let full_relative = if resolved_members.is_empty() {
            record.relative_path.clone()
        } else {
            format!("{}/{}", record.relative_path, resolved_members.join("/"))
        };

        let target_meta = fs::metadata(&current_path)
            .map_err(|_| RpinError::missing_file("resolved member target does not exist"))?;
        let (entry_kind, verification) = verify_directory_member_target(
            reference,
            canonical_root,
            &current_path,
            target_meta.is_file(),
        )?;

        let canonical_ref = Reference {
            asset: reference.asset.clone(),
            revision: verification.revision.clone(),
            members: resolved_members,
            fragment: reference.fragment.clone(),
        };
        let resolved_path = current_path.to_string_lossy().into_owned();
        let mime = crate::opener::detect_mime_type(entry_kind, &resolved_path);

        Ok(Resolution {
            schema_version: 1,
            canonical_reference: canonical_ref.to_string(),
            asset_id: record.asset_id,
            aliases,
            retired_aliases,
            deprecated_alias,
            entry_kind,
            mime,
            location: LocationResolution {
                status: "resolved",
                root: record.root_name,
                relative_path: full_relative,
                resolved_path,
            },
            verification,
            policy: record.policy,
            title: record.title,
            notes: record.notes,
            tags: record.tags,
            captured_at: record.captured_at,
            fragment: reference.fragment.clone(),
        })
    }
}

fn merge_stricter_policies_tx(
    tx: &Transaction<'_>,
    entry_kind: EntryKind,
    mut policy: Policy,
    targets: &[FileIdentity],
) -> Result<Policy, RpinError> {
    let kind_name = entry_kind.as_str();
    let mut stmt = tx
        .prepare(
            "SELECT r.local_path, a.relative_path,
                    a.sensitivity, a.license, a.quarantine
             FROM assets a
             JOIN roots r ON r.name = a.root_name
             WHERE a.entry_kind = ?1
               AND (a.quarantine > ?2
                    OR (a.license = 'restricted' AND a.license != ?3)
                    OR (a.sensitivity = 'confidential' AND a.sensitivity != ?4)
                    OR (a.sensitivity = 'internal' AND ?4 = 'public'))",
        )
        .map_err(|e| {
            RpinError::invalid(format!("failed to prepare {kind_name} policy lookup: {e}"))
        })?;

    let rows = stmt
        .query_map(
            params![
                entry_kind,
                policy.quarantine,
                policy.license,
                policy.sensitivity
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    Policy {
                        sensitivity: row.get(2)?,
                        license: row.get(3)?,
                        quarantine: row.get(4)?,
                    },
                ))
            },
        )
        .map_err(|e| RpinError::invalid(format!("failed to query {kind_name} policies: {e}")))?;

    for row in rows {
        let (local_path, stored, row_policy) =
            row.map_err(|e| RpinError::invalid(format!("failed to read {kind_name} policy: {e}")))?;
        let candidate = join_relative(Path::new(&local_path), &stored);
        if identity(&candidate).is_ok_and(|id| targets.contains(&id)) {
            policy = policy.merge_restrictive(row_policy);
        }
    }
    Ok(policy)
}

fn match_member_in_dir(dir: &Path, requested: &str) -> Result<String, RpinError> {
    let requested_nfc: String = requested.nfc().collect();
    let requested_lower = requested_nfc.to_lowercase();

    let entries = fs::read_dir(dir).map_err(|_| {
        RpinError::missing_file(format!("cannot read directory '{}'", dir.display()))
    })?;

    let mut raw_exact_matches = Vec::new();
    let mut folded_matches = Vec::new();

    for entry_res in entries {
        let entry =
            entry_res.map_err(|_| RpinError::missing_file("error reading directory entry"))?;
        let Some(name_str) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let name_nfc: String = name_str.nfc().collect();
        if name_str == requested {
            raw_exact_matches.push(name_str.clone());
        }
        if name_nfc == requested_nfc {
            folded_matches.push(name_str.clone());
            continue;
        }
        if cfg!(windows) && name_nfc.to_lowercase() == requested_lower {
            folded_matches.push(name_str);
        }
    }

    if let Some(exact) = raw_exact_matches.into_iter().next() {
        return Ok(exact);
    }
    match folded_matches.as_slice() {
        [single] => Ok(single.clone()),
        [] => Err(RpinError::missing_file(format!(
            "member '{requested}' not found"
        ))),
        _ => Err(RpinError::missing_file(format!(
            "ambiguous member match for '{requested}'"
        ))),
    }
}

fn resolve_member_chain(
    canonical_asset_dir: &Path,
    members: &[String],
) -> Result<(PathBuf, Vec<String>), RpinError> {
    let mut current_path = canonical_asset_dir.to_path_buf();
    let mut resolved_members = Vec::with_capacity(members.len());
    for (index, segment) in members.iter().enumerate() {
        let matched_name = match_member_in_dir(&current_path, segment)?;
        validate_member(&matched_name)?;
        let next_path = current_path.join(&matched_name);
        let canonical_next = canonicalize_clean(&next_path).map_err(|_| {
            RpinError::missing_file(format!("member '{segment}' cannot be resolved"))
        })?;
        if relative_components_within(&canonical_next, canonical_asset_dir).is_none() {
            return Err(RpinError::missing_file(
                "member path escapes folder asset boundary",
            ));
        }
        if index + 1 < members.len() && !canonical_next.is_dir() {
            return Err(RpinError::missing_file(format!(
                "intermediate member '{matched_name}' is not a directory"
            )));
        }
        resolved_members.push(matched_name);
        current_path = canonical_next;
    }
    Ok((current_path, resolved_members))
}

fn verify_directory_member_target(
    reference: &Reference,
    canonical_root: &Path,
    current_path: &Path,
    is_file: bool,
) -> Result<(EntryKind, VerificationResolution), RpinError> {
    if is_file {
        if let Some(rev) = &reference.revision {
            return Ok((
                EntryKind::File,
                resolve_git_file(
                    canonical_root,
                    current_path,
                    rev,
                    reference.fragment.as_ref(),
                )?,
            ));
        }
        let (sha256, size_bytes) = compute_file_sha256(current_path)?;
        validate_file_fragment(current_path, reference.fragment.as_ref())?;
        Ok((
            EntryKind::File,
            VerificationResolution {
                state: VerificationState::FolderMember,
                sha256: Some(sha256),
                size_bytes: Some(size_bytes),
                revision: None,
                repository_path: None,
            },
        ))
    } else {
        if reference.revision.is_some() {
            return Err(RpinError::invalid(
                "git revision pinning requires a file target, not a directory",
            ));
        }
        if reference.fragment.is_some() {
            return Err(RpinError::invalid(
                "fragment selector requires a file target, not a directory",
            ));
        }
        Ok((
            EntryKind::Directory,
            VerificationResolution {
                state: VerificationState::Directory,
                repository_path: None,
                sha256: None,
                size_bytes: None,
                revision: None,
            },
        ))
    }
}
