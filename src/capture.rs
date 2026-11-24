//! Capture a reference and record its registration, content verification, and history atomically.

use rusqlite::{Transaction, params};
use serde::Serialize;
use std::{fs, path::Path, time::SystemTime};

use crate::pdf::MatchedAnnotation;
use crate::reference::{Fragment, Reference, parse_alias};
use crate::registry::{
    AddOptions, AssetRecord, EntryKind, Registry, RpinError, canonicalize_clean,
    compute_file_sha256, current_unix_seconds, extract_mtime_ns,
    find_enclosing_directory_asset_conn, list_aliases_split_conn, load_asset_conn,
    map_path_to_root_conn, register_asset_tx, resolve_git_head, resolve_root_dir_conn,
    validate_file_fragment, verify_git_revision,
};
use crate::{CaptureOutputFlags, CopiedForm, application::CaptureSource};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureRevision {
    Head,
    Commit(String),
}

#[derive(Debug, Clone, Default)]
pub struct CaptureOptions {
    pub confirm_changes: bool,
    pub add: AddOptions,
    pub revision: Option<CaptureRevision>,
    pub fragment: Option<Fragment>,
    pub folder_member: bool,
}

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

impl CaptureOutcome {
    fn record_history(
        &self,
        tx: &Transaction<'_>,
        source: CaptureSource,
        output: CaptureOutputFlags,
    ) -> Result<(), RpinError> {
        let members_json = serde_json::to_string(&self.members)
            .map_err(|e| RpinError::invalid(format!("failed to serialize capture members: {e}")))?;
        let fragment_json = self
            .fragment
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| {
                RpinError::invalid(format!("failed to serialize capture fragment: {e}"))
            })?;
        let copied_form = output.effective_copied_form().map(CopiedForm::as_str);
        tx.execute(
            "INSERT INTO capture_history (
                     created_at, asset_id, canonical_reference, markdown_link,
                     root_name, relative_path, members_json, fragment_json, source,
                     copy_requested, copied_form, asset_created
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                current_unix_seconds(),
                self.asset_id,
                self.canonical_reference,
                self.markdown_link,
                self.root,
                self.relative_path,
                members_json,
                fragment_json,
                source.as_str(),
                i32::from(output.copy_requested()),
                copied_form,
                i32::from(self.created),
            ],
        )
        .map_err(|e| RpinError::invalid(format!("failed to record capture history: {e}")))?;
        Ok(())
    }
}

enum CapturedBytes {
    WorkingFile {
        sha256: String,
        size_bytes: u64,
        modified: Option<SystemTime>,
    },
    GitBlob {
        commit: String,
        sha256: String,
        size_bytes: u64,
        modified: Option<SystemTime>,
    },
}

struct InspectedTarget {
    entry_kind: EntryKind,
    bytes: Option<CapturedBytes>,
    annotation: Option<MatchedAnnotation>,
}

impl InspectedTarget {
    fn inspect(root: &Path, path: &Path, options: &CaptureOptions) -> Result<Self, RpinError> {
        let metadata_before = fs::metadata(path).map_err(|e| {
            RpinError::missing_file(format!(
                "cannot inspect capture path '{}': {e}",
                path.display()
            ))
        })?;
        let entry_kind = if metadata_before.is_file() {
            EntryKind::File
        } else if metadata_before.is_dir() {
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
        let annotation = validate_file_fragment(path, options.fragment.as_ref())?;
        let size_before = metadata_before.len();
        let modified_before = metadata_before.modified().ok();
        let bytes = if let Some(revision) = &options.revision {
            if entry_kind != EntryKind::File {
                return Err(RpinError::invalid(
                    "git revision pinning requires a regular file target",
                ));
            }
            let revision = match revision {
                CaptureRevision::Head => resolve_git_head(root, path)?,
                CaptureRevision::Commit(rev) => rev.clone(),
            };
            let (commit, sha256, size_bytes) = verify_git_revision(root, path, &revision)?;
            if size_bytes != size_before
                || annotation
                    .as_ref()
                    .is_some_and(|mark| mark.sha256 != sha256)
            {
                return Err(RpinError::missing_file(
                    "captured file changed while its reference was being created",
                ));
            }
            Some(CapturedBytes::GitBlob {
                commit,
                sha256,
                size_bytes,
                modified: modified_before,
            })
        } else if entry_kind == EntryKind::File && !options.folder_member {
            let (sha256, size_bytes) = match &annotation {
                Some(mark) => (mark.sha256.clone(), mark.size_bytes),
                None => compute_file_sha256(path)?,
            };
            if size_bytes != size_before {
                return Err(RpinError::missing_file(
                    "captured file changed while its reference was being created",
                ));
            }
            Some(CapturedBytes::WorkingFile {
                sha256,
                size_bytes,
                modified: modified_before,
            })
        } else {
            None
        };
        Ok(Self {
            entry_kind,
            bytes,
            annotation,
        })
    }
}

impl CapturedBytes {
    /// Verify `(size_bytes, modified)` inside `BEGIN IMMEDIATE` without
    /// re-hashing the file under the SQLite write lock, then establish an
    /// absent unpinned baseline.
    fn accept_standalone(
        &self,
        tx: &Transaction<'_>,
        record: &AssetRecord,
        canonical_file: &Path,
        matched_page: Option<u32>,
    ) -> Result<(), RpinError> {
        let (expected_sha256, expected_size_bytes, expected_modified) = match self {
            Self::WorkingFile {
                sha256,
                size_bytes,
                modified,
            }
            | Self::GitBlob {
                sha256,
                size_bytes,
                modified,
                ..
            } => (sha256, *size_bytes, *modified),
        };
        let metadata = fs::metadata(canonical_file).map_err(|e| {
            RpinError::missing_file(format!(
                "failed to inspect captured file '{}': {e}",
                canonical_file.display()
            ))
        })?;
        let current_modified = metadata.modified().ok();
        if !metadata.is_file()
            || metadata.len() != expected_size_bytes
            || expected_modified.is_none()
            || current_modified != expected_modified
        {
            return Err(RpinError::missing_file(
                "captured file changed while its reference was being created",
            ));
        }
        if let Some(expected) = &record.sha256 {
            if matches!(self, Self::WorkingFile { .. }) && expected != expected_sha256 {
                return Err(RpinError::content_changed(
                    record,
                    canonical_file,
                    expected,
                    expected_sha256,
                    matched_page,
                ));
            }
            return Ok(());
        }
        record.check_registered_size(expected_size_bytes)?;
        let size_db = i64::try_from(expected_size_bytes)
            .map_err(|_| RpinError::invalid("file size exceeds SQLite integer range"))?;
        let current_mtime_ns = extract_mtime_ns(&metadata);
        tx.execute(
            "UPDATE assets SET sha256 = ?1, size_bytes = ?2, mtime_ns = ?3
                 WHERE asset_id = ?4 AND sha256 IS NULL",
            params![expected_sha256, size_db, current_mtime_ns, record.asset_id],
        )
        .map_err(|e| RpinError::invalid(format!("failed to persist capture hash: {e}")))?;
        Ok(())
    }
}

impl Registry {
    pub(crate) fn capture(
        &mut self,
        path: &Path,
        options: &CaptureOptions,
        source: CaptureSource,
        output: CaptureOutputFlags,
    ) -> Result<(CaptureOutcome, i64), RpinError> {
        let canonical_target = canonicalize_clean(path).map_err(|e| {
            RpinError::missing_file(format!("failed to canonicalize capture path: {e}"))
        })?;
        let (root_name, relative_path) = self.map_path_to_root(&canonical_target)?;
        let canonical_root = self.resolve_root_dir(&root_name)?;
        let root_id = crate::fs_identity::identity(&canonical_root).map_err(|e| {
            RpinError::unmapped_root(format!("cannot inspect storage root '{root_name}': {e}"))
        })?;

        let InspectedTarget {
            entry_kind,
            bytes,
            annotation,
        } = InspectedTarget::inspect(&canonical_root, &canonical_target, options)?;
        let tx = self.registration_transaction()?;
        if map_path_to_root_conn(&tx, &canonical_target)?
            != (root_name.clone(), relative_path.clone())
            || !crate::fs_identity::identity(&resolve_root_dir_conn(&tx, &root_name)?)
                .is_ok_and(|current| current == root_id)
        {
            return Err(RpinError::invalid("storage root changed during capture"));
        }
        let (record, members, created) = resolve_or_register_capture_target(
            &tx,
            &canonical_target,
            &root_name,
            &relative_path,
            options,
        )?;
        if !options.folder_member {
            if record.entry_kind != entry_kind {
                return Err(RpinError::missing_file(
                    "capture target differs from the registered entry kind",
                ));
            }
            if let Some(bytes) = &bytes {
                bytes.accept_standalone(
                    &tx,
                    &record,
                    &canonical_target,
                    annotation.as_ref().map(|a| a.page),
                )?;
            }
        }
        let revision = match bytes {
            Some(CapturedBytes::GitBlob { commit, .. }) => Some(commit),
            _ => None,
        };

        let asset_ident = if let Some(ref explicit_alias) = options.add.alias {
            parse_alias(explicit_alias)?
        } else {
            let (active_aliases, _) = list_aliases_split_conn(&tx, &record.asset_id)?;
            active_aliases
                .into_iter()
                .next()
                .unwrap_or_else(|| record.asset_id.clone())
        };

        let reference = Reference {
            asset: asset_ident,
            revision,
            members,
            fragment: options.fragment.clone(),
        };
        let canonical_reference = reference.to_string();
        crate::reference::parse(&canonical_reference)?;
        let label = if reference.members.is_empty()
            && let Some(ref title) = record.title
        {
            title.as_str()
        } else {
            path.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&reference.asset)
        };
        let markdown_link = format_markdown_link(label, &canonical_reference, annotation.as_ref());

        let outcome = CaptureOutcome {
            schema_version: 1,
            canonical_reference,
            markdown_link,
            asset_id: record.asset_id,
            entry_kind,
            root: root_name,
            relative_path,
            members: reference.members,
            revision: reference.revision,
            fragment: reference.fragment,
            title: record.title,
            notes: record.notes,
            tags: record.tags,
            captured_at: record.captured_at,
            created,
        };
        outcome.record_history(&tx, source, output)?;
        let event_id = tx.last_insert_rowid();
        tx.commit()
            .map_err(|e| RpinError::invalid(format!("failed to commit capture: {e}")))?;
        Ok((outcome, event_id))
    }
}

fn format_markdown_link(label: &str, uri: &str, annotation: Option<&MatchedAnnotation>) -> String {
    match annotation {
        Some(mark) => format!("[{label} · p. {} · {}]({uri})", mark.page, mark.kind),
        None => format!("[{label}]({uri})"),
    }
}

fn resolve_or_register_capture_target(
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
            find_enclosing_directory_asset_conn(tx, root_name, relative_path)?
        {
            Ok((load_asset_conn(tx, &dir_id)?, member_parts, false))
        } else {
            Err(RpinError::invalid(
                "--folder-member requires an enclosing registered directory asset",
            ))
        }
    } else {
        let (record, created) = register_asset_tx(tx, path, &options.add)?;
        if record.root_name != root_name || record.relative_path != relative_path {
            return Err(RpinError::missing_file(
                "capture target changed location during registration",
            ));
        }
        Ok((record, Vec::new(), created))
    }
}
