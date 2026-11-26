//! Machine-local SQLite asset registry and reference resolver.
//!
//! `Registry` owns asset identity, aliases, root prefix mappings, policy
//! attributes, lazy SHA-256 verification, Git revision verification, and
//! resolution of `rpin:` references to local filesystem locations. Asset files
//! on disk are strictly read-only.

mod fs_util;
mod resolve;
mod scan;
mod store;
mod types;

use rusqlite::Connection;

pub use crate::capture::{CaptureOptions, CaptureRevision};
pub(crate) use crate::git::{resolve_git_head, verify_git_revision};
pub use crate::history::{HistoryFilter, StoredCapture};
pub(crate) use crate::metadata::normalize_tags;
pub use crate::metadata::{
    extract_markdown_frontmatter, parse_tag, parse_tag_list, validate_notes, validate_title,
};

pub use fs_util::{canonicalize_clean, external_path, path_is_within};
pub(crate) use fs_util::{
    compute_bytes_sha256, compute_file_sha256, current_unix_seconds, extract_mtime_ns,
    join_relative, relative_components_within, sha256_reader, validate_file_fragment,
    validate_line_reader,
};
pub(crate) use scan::{RelocationMatches, ScannedRoot, ensure_location_available};
pub(crate) use store::{
    AssetPath, PathLookup, find_asset_by_id_conn, list_aliases_split_conn, load_asset_conn,
    load_policy_tx, locate_asset_path, register_asset_tx, resolve_root_dir_conn,
};
pub(crate) use types::SqlResultExt;
pub use types::{
    AddOptions, AssetRecord, AssetSummary, BatchResolveEntry, BatchResolveError,
    BatchResolveReport, BatchResolveSummary, ContentChange, EntryKind, License, ListFilter,
    LocationResolution, Policy, Resolution, RootSummary, RpinError, Sensitivity,
    VerificationResolution, VerificationState,
};

pub struct Registry {
    pub(crate) conn: Connection,
}
