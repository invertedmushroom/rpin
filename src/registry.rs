//! Machine-local SQLite asset registry and reference resolver.
//!
//! `Registry` owns asset identity, aliases, root prefix mappings, policy
//! attributes, lazy SHA-256 verification, Git revision verification, and
//! resolution of `rpin:` references to local filesystem locations. Asset files
//! on disk are strictly read-only.

use std::fmt;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

pub use crate::capture::{CaptureOptions, CaptureRevision};
use crate::reference::{
    ErrorKind, Fragment, ParseError, Reference, generate_asset_id, is_asset_id, parse_alias,
    parse_asset_ident, validate_member,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpinError {
    pub kind: ErrorKind,
    pub detail: String,
}

impl RpinError {
    #[must_use]
    pub fn new(kind: ErrorKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
        }
    }

    #[must_use]
    pub fn invalid(detail: impl Into<String>) -> Self {
        Self::new(ErrorKind::InvalidReference, detail)
    }

    #[must_use]
    pub fn unsupported(detail: impl Into<String>) -> Self {
        Self::new(ErrorKind::UnsupportedFragment, detail)
    }

    #[must_use]
    pub fn unknown_asset(detail: impl Into<String>) -> Self {
        Self::new(ErrorKind::UnknownAsset, detail)
    }

    #[must_use]
    pub fn unmapped_root(detail: impl Into<String>) -> Self {
        Self::new(ErrorKind::UnmappedRoot, detail)
    }

    #[must_use]
    pub fn missing_file(detail: impl Into<String>) -> Self {
        Self::new(ErrorKind::MissingFile, detail)
    }

    #[must_use]
    pub fn ambiguous_relocation(detail: impl Into<String>) -> Self {
        Self::new(ErrorKind::AmbiguousRelocation, detail)
    }

    #[must_use]
    pub fn handler_unavailable(detail: impl Into<String>) -> Self {
        Self::new(ErrorKind::HandlerUnavailable, detail)
    }

    #[must_use]
    pub fn policy_denied(detail: impl Into<String>) -> Self {
        Self::new(ErrorKind::PolicyDenied, detail)
    }
}

impl From<ParseError> for RpinError {
    fn from(error: ParseError) -> Self {
        Self {
            kind: error.kind,
            detail: error.detail.to_owned(),
        }
    }
}

impl fmt::Display for RpinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind.name(), self.detail)
    }
}

impl std::error::Error for RpinError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sensitivity {
    Public,
    Internal,
    Confidential,
}

impl Sensitivity {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Internal => "internal",
            Self::Confidential => "confidential",
        }
    }

    /// Parse a sensitivity attribute value.
    ///
    /// # Errors
    ///
    /// Returns `InvalidReference` for unknown sensitivity values.
    pub fn parse_str(raw: &str) -> Result<Self, RpinError> {
        match raw {
            "public" => Ok(Self::Public),
            "internal" => Ok(Self::Internal),
            "confidential" => Ok(Self::Confidential),
            _ => Err(RpinError::invalid(
                "sensitivity must be public, internal, or confidential",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum License {
    Unrestricted,
    Restricted,
}

impl License {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unrestricted => "unrestricted",
            Self::Restricted => "restricted",
        }
    }

    /// Parse a license attribute value.
    ///
    /// # Errors
    ///
    /// Returns `InvalidReference` for unknown license values.
    pub fn parse_str(raw: &str) -> Result<Self, RpinError> {
        match raw {
            "unrestricted" => Ok(Self::Unrestricted),
            "restricted" => Ok(Self::Restricted),
            _ => Err(RpinError::invalid(
                "license must be unrestricted or restricted",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    pub sensitivity: Sensitivity,
    pub license: License,
    pub quarantine: bool,
}

impl Policy {
    /// Merge two policies monotonically so sensitivity, license restriction,
    /// and quarantine are never downgraded.
    #[must_use]
    pub fn merge_restrictive(self, other: Self) -> Self {
        Self {
            sensitivity: self.sensitivity.max(other.sensitivity),
            license: self.license.max(other.license),
            quarantine: self.quarantine || other.quarantine,
        }
    }
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            sensitivity: Sensitivity::Internal,
            license: License::Unrestricted,
            quarantine: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    File,
    Directory,
}

impl EntryKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Directory => "directory",
        }
    }

    fn from_db(raw: &str) -> Result<Self, RpinError> {
        match raw {
            "file" => Ok(Self::File),
            "directory" => Ok(Self::Directory),
            _ => Err(RpinError::invalid("corrupt entry_kind in registry")),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct AddOptions {
    pub alias: Option<String>,
    pub sensitivity: Option<Sensitivity>,
    pub license: Option<License>,
    pub quarantine: Option<bool>,
    pub title: Option<String>,
    pub notes: Option<String>,
    pub tags: Vec<String>,
}

impl AddOptions {
    #[must_use]
    pub fn has_explicit_policy(&self) -> bool {
        self.sensitivity.is_some() || self.license.is_some() || self.quarantine.is_some()
    }

    #[must_use]
    pub fn resolved_policy(&self, base: Policy) -> Policy {
        Policy {
            sensitivity: self.sensitivity.unwrap_or(base.sensitivity),
            license: self.license.unwrap_or(base.license),
            quarantine: self.quarantine.unwrap_or(base.quarantine),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListFilter {
    pub root: Option<String>,
    pub tags: Vec<String>,
    pub query: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RootSummary {
    pub root: String,
    pub local_path: String,
    pub exists: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryFilter {
    pub limit: usize,
    pub asset: Option<String>,
}

impl Default for HistoryFilter {
    fn default() -> Self {
        Self {
            limit: 50,
            asset: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StoredCapture {
    pub schema_version: u32,
    pub event_id: i64,
    pub created_at: i64,
    pub asset_id: String,
    pub canonical_reference: String,
    pub markdown_link: String,
    pub root: String,
    pub relative_path: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<String>,
    pub fragment: Option<Fragment>,
    pub source: String,
    pub copy_requested: bool,
    pub copied_form: Option<String>,
    pub asset_created: bool,
}

type CaptureHistoryRow = (
    i64,
    i64,
    String,
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    String,
    bool,
    Option<String>,
    bool,
);

fn capture_history_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<CaptureHistoryRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
        row.get(9)?,
        row.get::<_, i32>(10)? != 0,
        row.get(11)?,
        row.get::<_, i32>(12)? != 0,
    ))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AssetSummary {
    pub asset_id: String,
    pub canonical_reference: String,
    pub aliases: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub retired_aliases: Vec<String>,
    pub entry_kind: EntryKind,
    pub root: String,
    pub relative_path: String,
    pub sha256: Option<String>,
    pub size_bytes: Option<u64>,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetRecord {
    pub asset_id: String,
    pub entry_kind: EntryKind,
    pub root_name: String,
    pub relative_path: String,
    pub size_bytes: Option<u64>,
    pub mtime_ns: Option<i64>,
    pub sha256: Option<String>,
    pub policy: Policy,
    pub title: Option<String>,
    pub notes: Option<String>,
    pub tags: Vec<String>,
    pub captured_at: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationState {
    Verified,
    FolderMember,
    Directory,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LocationResolution {
    pub status: &'static str,
    pub root: String,
    pub relative_path: String,
    pub resolved_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VerificationResolution {
    pub state: VerificationState,
    pub sha256: Option<String>,
    pub size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Resolution {
    pub schema_version: u32,
    pub canonical_reference: String,
    pub asset_id: String,
    pub aliases: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub retired_aliases: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub deprecated_alias: bool,
    pub entry_kind: EntryKind,
    pub mime: &'static str,
    pub location: LocationResolution,
    pub verification: VerificationResolution,
    pub policy: Policy,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<u64>,
    pub fragment: Option<Fragment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BatchResolveSummary {
    pub total: usize,
    pub resolved: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BatchResolveError {
    pub kind: &'static str,
    pub code: u8,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BatchResolveEntry {
    Ok {
        input: String,
        #[serde(flatten)]
        resolution: Box<Resolution>,
    },
    Error {
        input: String,
        error: BatchResolveError,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BatchResolveReport {
    pub schema_version: u32,
    pub ok: bool,
    pub summary: BatchResolveSummary,
    pub results: Vec<BatchResolveEntry>,
}

pub struct Registry {
    pub(crate) conn: Connection,
}

impl Registry {
    /// Open an existing registry without creating or migrating it.
    ///
    /// This mode is intended for read-only diagnostics.
    ///
    /// # Errors
    ///
    /// Returns `MissingFile` when the registry does not exist, or
    /// `InvalidReference` when SQLite cannot open it read-only.
    pub fn open_readonly(db_path: &Path) -> Result<Self, RpinError> {
        let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(
            |e| {
                if e.sqlite_error_code() == Some(rusqlite::ErrorCode::CannotOpen) {
                    RpinError::missing_file(format!(
                        "registry database does not exist at '{}'",
                        db_path.display()
                    ))
                } else {
                    RpinError::invalid(format!("failed to open registry read-only: {e}"))
                }
            },
        )?;
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA query_only = ON;")
            .map_err(|e| RpinError::invalid(format!("failed to configure read-only audit: {e}")))?;
        Ok(Self { conn })
    }
    /// Open or initialize the machine-local SQLite registry at `db_path`.
    ///
    /// # Errors
    ///
    /// Returns an error if the database directory cannot be created or SQLite
    /// initialization fails.
    pub fn open(db_path: &Path) -> Result<Self, RpinError> {
        if let Some(parent) = db_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| {
                RpinError::invalid(format!("failed to create registry directory: {e}"))
            })?;
        }
        let conn = Connection::open(db_path)
            .map_err(|e| RpinError::invalid(format!("failed to open registry database: {e}")))?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             CREATE TABLE IF NOT EXISTS roots (
                 name TEXT PRIMARY KEY,
                 local_path TEXT NOT NULL
             ) STRICT;
             CREATE TABLE IF NOT EXISTS root_tags (
                 root_name TEXT NOT NULL REFERENCES roots(name) ON DELETE CASCADE,
                 tag TEXT NOT NULL CHECK (length(tag) > 0),
                 PRIMARY KEY (root_name, tag)
             ) STRICT;
             CREATE TABLE IF NOT EXISTS assets (
                 asset_id TEXT PRIMARY KEY,
                 entry_kind TEXT NOT NULL CHECK (entry_kind IN ('file', 'directory')),
                 root_name TEXT NOT NULL REFERENCES roots(name),
                 relative_path TEXT NOT NULL CHECK (
                     length(relative_path) > 0
                     AND relative_path NOT LIKE '/%'
                     AND relative_path NOT LIKE '\\%'
                     AND relative_path NOT LIKE '_:%'
                 ),
                 size_bytes INTEGER,
                 mtime_ns INTEGER,
                 sha256 TEXT,
                 sensitivity TEXT NOT NULL CHECK (sensitivity IN ('public', 'internal', 'confidential')),
                 license TEXT NOT NULL CHECK (license IN ('unrestricted', 'restricted')),
                 quarantine INTEGER NOT NULL CHECK (quarantine IN (0, 1)),
                 title TEXT,
                 notes TEXT,
                 captured_at INTEGER,
                 UNIQUE(root_name, relative_path)
             ) STRICT;
             CREATE TABLE IF NOT EXISTS aliases (
                 alias TEXT PRIMARY KEY,
                 asset_id TEXT NOT NULL REFERENCES assets(asset_id),
                 retired INTEGER NOT NULL DEFAULT 0 CHECK (retired IN (0, 1))
             ) STRICT;
             CREATE TABLE IF NOT EXISTS asset_tags (
                 asset_id TEXT NOT NULL REFERENCES assets(asset_id) ON DELETE CASCADE,
                 tag TEXT NOT NULL CHECK (length(tag) > 0),
                 PRIMARY KEY (asset_id, tag)
             ) STRICT;
             CREATE TABLE IF NOT EXISTS policy_events (
                 event_id INTEGER PRIMARY KEY,
                 asset_id TEXT NOT NULL REFERENCES assets(asset_id),
                 previous_sensitivity TEXT NOT NULL,
                 previous_license TEXT NOT NULL,
                 previous_quarantine INTEGER NOT NULL CHECK (previous_quarantine IN (0, 1)),
                 sensitivity TEXT NOT NULL,
                 license TEXT NOT NULL,
                 quarantine INTEGER NOT NULL CHECK (quarantine IN (0, 1)),
                 admin_override INTEGER NOT NULL CHECK (admin_override IN (0, 1)),
                 reason TEXT,
                 created_at INTEGER NOT NULL
             ) STRICT;
             CREATE TABLE IF NOT EXISTS capture_history (
                 event_id INTEGER PRIMARY KEY,
                 created_at INTEGER NOT NULL,
                 asset_id TEXT NOT NULL REFERENCES assets(asset_id),
                 canonical_reference TEXT NOT NULL,
                 markdown_link TEXT NOT NULL,
                 root_name TEXT NOT NULL,
                 relative_path TEXT NOT NULL,
                 members_json TEXT NOT NULL,
                 fragment_json TEXT,
                 source TEXT NOT NULL,
                 copy_requested INTEGER NOT NULL CHECK (copy_requested IN (0, 1)),
                 copied_form TEXT CHECK (copied_form IN ('uri', 'markdown')),
                 asset_created INTEGER NOT NULL CHECK (asset_created IN (0, 1))
             ) STRICT;
             CREATE INDEX IF NOT EXISTS capture_history_asset_event
             ON capture_history(asset_id, event_id DESC);",
        )
        .map_err(|e| RpinError::invalid(format!("failed to initialize registry schema: {e}")))?;
        Ok(Self { conn })
    }

    /// List durable capture history, newest first.
    ///
    /// # Errors
    ///
    /// Returns `InvalidReference` for an invalid limit or asset identifier and
    /// on corrupt stored history.
    pub fn list_capture_history(
        &self,
        filter: &HistoryFilter,
    ) -> Result<Vec<StoredCapture>, RpinError> {
        if filter.limit == 0 || filter.limit > 500 {
            return Err(RpinError::invalid(
                "capture history limit must be between 1 and 500",
            ));
        }
        let asset_id = filter
            .asset
            .as_deref()
            .map(|asset| self.load_asset(asset).map(|record| record.asset_id))
            .transpose()?;

        let limit = i64::try_from(filter.limit)
            .map_err(|_| RpinError::invalid("capture history limit is too large"))?;
        let columns = "event_id, created_at, asset_id, canonical_reference, markdown_link,
                       root_name, relative_path, members_json, fragment_json, source,
                       copy_requested, copied_form, asset_created";
        let rows: Vec<CaptureHistoryRow> = if let Some(asset_id) = asset_id {
            let mut stmt = self
                .conn
                .prepare(&format!(
                    "SELECT {columns} FROM capture_history
                     WHERE asset_id = ?1 ORDER BY event_id DESC LIMIT ?2"
                ))
                .map_err(|e| {
                    RpinError::invalid(format!("failed to prepare asset capture history: {e}"))
                })?;
            stmt.query_map(params![asset_id, limit], capture_history_row)
                .map_err(|e| RpinError::invalid(format!("failed to query capture history: {e}")))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| RpinError::invalid(format!("capture history row error: {e}")))?
        } else {
            let mut stmt = self
                .conn
                .prepare(&format!(
                    "SELECT {columns} FROM capture_history
                     ORDER BY event_id DESC LIMIT ?1"
                ))
                .map_err(|e| {
                    RpinError::invalid(format!("failed to prepare capture history: {e}"))
                })?;
            stmt.query_map(params![limit], capture_history_row)
                .map_err(|e| RpinError::invalid(format!("failed to query capture history: {e}")))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| RpinError::invalid(format!("capture history row error: {e}")))?
        };

        let mut captures = Vec::new();
        for row in rows {
            let (
                event_id,
                created_at,
                asset_id,
                canonical_reference,
                markdown_link,
                root,
                relative_path,
                members_json,
                fragment_json,
                source,
                copy_requested,
                copied_form,
                asset_created,
            ) = row;
            let members = serde_json::from_str(&members_json)
                .map_err(|_| RpinError::invalid("corrupt capture history members"))?;
            let fragment = fragment_json
                .map(|raw| serde_json::from_str(&raw))
                .transpose()
                .map_err(|_| RpinError::invalid("corrupt capture history fragment"))?;
            captures.push(StoredCapture {
                schema_version: 1,
                event_id,
                created_at,
                asset_id,
                canonical_reference,
                markdown_link,
                root,
                relative_path,
                members,
                fragment,
                source,
                copy_requested,
                copied_form,
                asset_created,
            });
        }
        Ok(captures)
    }

    pub(crate) fn history_clipboard_text(&self, event_id: i64) -> Result<String, RpinError> {
        self.conn
            .query_row(
                "SELECT CASE copied_form WHEN 'markdown' THEN markdown_link ELSE canonical_reference END
                 FROM capture_history WHERE event_id = ?1",
                [event_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| RpinError::invalid(format!("failed to read capture event {event_id}: {e}")))?
            .ok_or_else(|| RpinError::invalid(format!("capture history event {event_id} does not exist")))
    }

    /// Resolve the default machine-local SQLite registry path, honoring
    /// `RPIN_DB` when set in the environment.
    ///
    /// # Errors
    ///
    /// Returns an error if no user local-data directory can be determined.
    pub fn default_db_path() -> Result<PathBuf, RpinError> {
        if let Some(custom) = std::env::var_os("RPIN_DB")
            && !custom.is_empty()
        {
            return Ok(PathBuf::from(custom));
        }
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA")
            && !local_app_data.is_empty()
        {
            return Ok(PathBuf::from(local_app_data)
                .join("rpin")
                .join("registry.sqlite3"));
        }
        if let Some(xdg_data) = std::env::var_os("XDG_DATA_HOME")
            && !xdg_data.is_empty()
        {
            return Ok(PathBuf::from(xdg_data)
                .join("rpin")
                .join("registry.sqlite3"));
        }
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
            && !home.is_empty()
        {
            return Ok(PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("rpin")
                .join("registry.sqlite3"));
        }
        Err(RpinError::invalid(
            "unable to determine default registry path; set RPIN_DB",
        ))
    }

    /// Register or update a named machine-local storage root.
    ///
    /// # Errors
    ///
    /// Returns `InvalidReference` for an invalid root name, or `MissingFile`
    /// if `path` is not an existing directory.
    pub fn set_root(&mut self, name: &str, path: &Path) -> Result<PathBuf, RpinError> {
        self.set_root_with_tags(name, path, &[])
    }

    /// Register or update a named machine-local storage root and attach default
    /// inherited tags (`rpin root add <name> <path> [--tag <tag>]...`).
    ///
    /// # Errors
    ///
    /// Returns `InvalidReference` for an invalid root name or tag, or
    /// `MissingFile` if `path` is not an existing directory.
    pub fn set_root_with_tags(
        &mut self,
        name: &str,
        path: &Path,
        tags: &[String],
    ) -> Result<PathBuf, RpinError> {
        let root_name = parse_alias(name)?;
        let normalized_tags = normalize_tags(tags)?;
        let metadata = fs::metadata(path).map_err(|_| {
            RpinError::missing_file(format!(
                "storage root directory not found: {}",
                path.display()
            ))
        })?;
        if !metadata.is_dir() {
            return Err(RpinError::invalid(format!(
                "storage root path is not a directory: {}",
                path.display()
            )));
        }
        let canonical = canonicalize_clean(path).map_err(|e| {
            RpinError::missing_file(format!("failed to canonicalize storage root: {e}"))
        })?;
        let canonical_str = canonical.to_string_lossy().into_owned();
        let tx = self
            .conn
            .transaction()
            .map_err(|e| RpinError::invalid(format!("failed to start root transaction: {e}")))?;
        tx.execute(
            "INSERT INTO roots (name, local_path) VALUES (?1, ?2)
             ON CONFLICT(name) DO UPDATE SET local_path = excluded.local_path",
            params![root_name, canonical_str],
        )
        .map_err(|e| RpinError::invalid(format!("failed to save storage root: {e}")))?;
        for tag in &normalized_tags {
            tx.execute(
                "INSERT OR IGNORE INTO root_tags (root_name, tag) VALUES (?1, ?2)",
                params![root_name, tag],
            )
            .map_err(|e| RpinError::invalid(format!("failed to save root tag '{tag}': {e}")))?;
        }
        tx.commit()
            .map_err(|e| RpinError::invalid(format!("failed to commit storage root: {e}")))?;
        Ok(canonical)
    }

    /// Interactively track a root without ever remapping an existing name.
    ///
    /// The existence check and mutation share one immediate transaction. The
    /// same canonical path is idempotent and may receive additional tags.
    ///
    /// # Errors
    ///
    /// Returns `PolicyDenied` when `name` already maps to another directory,
    /// or `InvalidReference` when the name or tags are invalid.
    pub(crate) fn track_root_with_tags(
        &mut self,
        name: &str,
        canonical: &Path,
        tags: &[String],
    ) -> Result<PathBuf, RpinError> {
        let root_name = parse_alias(name)?;
        let normalized_tags = normalize_tags(tags)?;
        let canonical_str = canonical.to_string_lossy().into_owned();
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| RpinError::invalid(format!("failed to start root transaction: {e}")))?;
        let existing: Option<String> = tx
            .query_row(
                "SELECT local_path FROM roots WHERE name = ?1",
                params![root_name],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| RpinError::invalid(format!("failed to query root '{root_name}': {e}")))?;
        match existing {
            Some(existing_path) if !paths_equal_platform(Path::new(&existing_path), canonical) => {
                return Err(RpinError::policy_denied(format!(
                    "root name '{root_name}' is already mapped to another folder; choose another name"
                )));
            }
            Some(_) => {}
            None => {
                tx.execute(
                    "INSERT INTO roots (name, local_path) VALUES (?1, ?2)",
                    params![root_name, canonical_str],
                )
                .map_err(|e| RpinError::invalid(format!("failed to save storage root: {e}")))?;
            }
        }
        for tag in normalized_tags {
            tx.execute(
                "INSERT OR IGNORE INTO root_tags (root_name, tag) VALUES (?1, ?2)",
                params![root_name, tag],
            )
            .map_err(|e| RpinError::invalid(format!("failed to save root tag '{tag}': {e}")))?;
        }
        tx.commit()
            .map_err(|e| RpinError::invalid(format!("failed to commit tracked root: {e}")))?;
        Ok(canonical.to_path_buf())
    }

    /// List all configured storage roots in alphabetical order.
    ///
    /// # Errors
    ///
    /// Returns an error if the database query fails.
    pub fn list_roots(&self) -> Result<Vec<RootSummary>, RpinError> {
        let mut stmt = self
            .conn
            .prepare("SELECT name, local_path FROM roots ORDER BY name")
            .map_err(|e| RpinError::invalid(format!("failed to prepare root list query: {e}")))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| RpinError::invalid(format!("failed to query roots: {e}")))?;

        let mut roots = Vec::new();
        for row in rows {
            let (root, local_path) =
                row.map_err(|e| RpinError::invalid(format!("root row error: {e}")))?;
            let exists = Path::new(&local_path).is_dir();
            let tags = self.list_root_tags(&root)?;
            roots.push(RootSummary {
                root,
                local_path,
                exists,
                tags,
            });
        }
        Ok(roots)
    }

    /// List all registered assets in the registry.
    ///
    /// # Errors
    ///
    /// Returns an error if the database query fails.
    pub fn list_assets(&self) -> Result<Vec<AssetSummary>, RpinError> {
        self.list_assets_filtered(&ListFilter::default())
    }

    /// List registered assets matching the optional root, tag, and substring
    /// query filter (`rpin list [--root <name>] [--tag <tag>]... [--query <text>]`).
    ///
    /// # Errors
    ///
    /// Returns `InvalidReference` if a filter root or tag is syntactically
    /// invalid, or if the database query fails.
    pub fn list_assets_filtered(
        &self,
        filter: &ListFilter,
    ) -> Result<Vec<AssetSummary>, RpinError> {
        let root_filter = filter.root.as_deref().map(parse_alias).transpose()?;
        let required_tags = normalize_tags(&filter.tags)?;
        let query_lower = filter
            .query
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase);

        let mut stmt = self
            .conn
            .prepare("SELECT asset_id FROM assets ORDER BY root_name, relative_path")
            .map_err(|e| RpinError::invalid(format!("failed to prepare asset list query: {e}")))?;
        let ids: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| RpinError::invalid(format!("failed to query asset IDs: {e}")))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| RpinError::invalid(format!("asset row error: {e}")))?;

        let mut summaries = Vec::with_capacity(ids.len());
        for id in ids {
            let record = self.load_asset(&id)?;
            if let Some(ref root_expected) = root_filter
                && &record.root_name != root_expected
            {
                continue;
            }
            if !required_tags.iter().all(|req| record.tags.contains(req)) {
                continue;
            }
            let (aliases, retired_aliases) = self.list_aliases_split(&record.asset_id)?;
            if let Some(ref needle) = query_lower
                && !asset_matches_query(&record, &aliases, &retired_aliases, needle)
            {
                continue;
            }
            let preferred = aliases
                .first()
                .or_else(|| retired_aliases.first())
                .unwrap_or(&record.asset_id);
            summaries.push(AssetSummary {
                canonical_reference: format!("rpin:{preferred}"),
                asset_id: record.asset_id,
                aliases,
                retired_aliases,
                entry_kind: record.entry_kind,
                root: record.root_name,
                relative_path: record.relative_path,
                sha256: record.sha256,
                size_bytes: record.size_bytes,
                policy: record.policy,
                title: record.title,
                notes: record.notes,
                tags: record.tags,
                captured_at: record.captured_at,
            });
        }
        Ok(summaries)
    }

    /// Register a file or directory asset located inside a configured storage root.
    ///
    /// Size and modification time are recorded immediately; the full SHA-256 is
    /// marked pending (`None`) and computed lazily on resolve or relocation.
    /// When the `(root_name, relative_path)` is already registered, its existing
    /// `asset_id` and policy attributes are preserved unless explicit policy
    /// flags are supplied in `options`.
    ///
    /// # Errors
    ///
    /// Returns `MissingFile` if `path` does not exist, `UnmappedRoot` if `path`
    /// is outside all registered roots, or `InvalidReference` if the requested
    /// alias is invalid or already assigned to a different asset.
    pub fn add_asset(
        &mut self,
        path: &Path,
        options: &AddOptions,
    ) -> Result<AssetRecord, RpinError> {
        let tx = self.registration_transaction()?;
        let (record, _) = register_asset_tx(&tx, path, options)?;
        tx.commit()
            .map_err(|e| RpinError::invalid(format!("failed to commit asset: {e}")))?;
        Ok(record)
    }

    pub(crate) fn registration_transaction(&mut self) -> Result<Transaction<'_>, RpinError> {
        self.conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| RpinError::invalid(format!("failed to start registration: {e}")))
    }

    /// Issue a human-readable alias for an existing asset.
    ///
    /// Once issued, an alias never points to a different asset.
    ///
    /// # Errors
    ///
    /// Returns `UnknownAsset` if `asset` is not registered, or
    /// `InvalidReference` if `alias` is invalid or already bound to a different
    /// asset.
    pub fn add_alias(&mut self, asset: &str, alias: &str) -> Result<String, RpinError> {
        let ident = parse_asset_ident(asset)?;
        let canonical_alias = parse_alias(alias)?;
        let record = self.load_asset(&ident)?;

        let tx = self
            .conn
            .transaction()
            .map_err(|e| RpinError::invalid(format!("failed to start transaction: {e}")))?;
        bind_alias_tx(&tx, &record.asset_id, &canonical_alias)?;
        tx.commit()
            .map_err(|e| RpinError::invalid(format!("failed to commit alias: {e}")))?;
        Ok(canonical_alias)
    }

    /// Retire an issued alias so it remains permanently bound to its asset and
    /// resolves with `deprecated_alias: true`.
    ///
    /// # Errors
    ///
    /// Returns `InvalidReference` if `alias` is not a valid alias syntax, or
    /// `UnknownAsset` if `alias` has not been issued.
    pub fn retire_alias(&mut self, alias: &str) -> Result<String, RpinError> {
        let canonical_alias = parse_alias(alias)?;
        let changed = self
            .conn
            .execute(
                "UPDATE aliases SET retired = 1 WHERE alias = ?1",
                params![canonical_alias],
            )
            .map_err(|e| RpinError::invalid(format!("failed to retire alias: {e}")))?;
        if changed == 0 {
            return Err(RpinError::unknown_asset(format!(
                "unknown alias '{canonical_alias}'"
            )));
        }
        Ok(canonical_alias)
    }

    /// Explicitly update an asset's location to `new_path`.
    ///
    /// If the asset already has a verified SHA-256, `new_path` must have the
    /// exact same SHA-256 content hash.
    ///
    /// # Errors
    ///
    /// Returns `UnknownAsset`, `MissingFile`, `UnmappedRoot`, or
    /// `InvalidReference` when the relink target is invalid or its content hash
    /// mismatches.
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
        let (root_name, relative_path) = self.map_path_to_root(&canonical_target)?;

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

        self.conn
            .execute(
                "UPDATE assets
                 SET root_name = ?1, relative_path = ?2, size_bytes = ?3, mtime_ns = ?4, sha256 = ?5
                 WHERE asset_id = ?6",
                params![
                    root_name,
                    relative_path,
                    size_db,
                    mtime_ns,
                    sha256,
                    record.asset_id
                ],
            )
            .map_err(|e| RpinError::invalid(format!("failed to update asset location: {e}")))?;

        self.load_asset(&record.asset_id)
    }

    /// Scan the asset's registered storage root for a unique file matching its
    /// recorded SHA-256 hash.
    ///
    /// # Errors
    ///
    /// Returns `AmbiguousRelocation` (23) if multiple files in the root match
    /// the asset's SHA-256, `MissingFile` (22) if none match, or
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

        let canonical_root = self.resolve_root_dir(&record.root_name)?;
        let mut matches = Vec::new();
        scan_directory_for_hash(
            &canonical_root,
            &canonical_root,
            expected_size,
            expected_sha,
            &mut matches,
        )?;

        match matches.as_slice() {
            [] => Err(RpinError::missing_file(format!(
                "no file matching SHA-256 found in storage root '{}'",
                record.root_name
            ))),
            [(relative_path, _)] => {
                let candidate = join_relative(&canonical_root, relative_path);
                let canonical_candidate = canonicalize_clean(&candidate)
                    .map_err(|_| RpinError::missing_file("relink candidate changed during scan"))?;
                if relative_components_within(&canonical_candidate, &canonical_root).is_none() {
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
                let tx = self
                    .conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(|e| {
                        RpinError::invalid(format!("failed to start relink transaction: {e}"))
                    })?;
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
                    .map_err(|e| {
                        RpinError::invalid(format!("failed to update relinked path: {e}"))
                    })?;
                if changed != 1 {
                    return Err(RpinError::invalid(format!(
                        "asset '{}' changed concurrently during relink",
                        record.asset_id
                    )));
                }
                tx.commit().map_err(|e| {
                    RpinError::invalid(format!("failed to commit relink transaction: {e}"))
                })?;
                self.load_asset(&record.asset_id)
            }
            _ => Err(RpinError::ambiguous_relocation(format!(
                "found {} identical copies in storage root '{}'; location unchanged",
                matches.len(),
                record.root_name
            ))),
        }
    }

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

        let mut resolution = match record.entry_kind {
            EntryKind::File => self.resolve_file_asset(
                reference,
                record,
                aliases,
                retired_aliases,
                deprecated_alias,
                &canonical_root,
                &asset_base,
            ),
            EntryKind::Directory => Self::resolve_directory_asset(
                reference,
                record,
                aliases,
                retired_aliases,
                deprecated_alias,
                &canonical_root,
                &asset_base,
            ),
        }?;
        resolution.policy = self.effective_asset_policy(&resolution)?;
        Ok(resolution)
    }

    fn effective_asset_policy(&mut self, resolution: &Resolution) -> Result<Policy, RpinError> {
        let target = Path::new(&resolution.location.resolved_path);
        let tx = self
            .conn
            .transaction()
            .map_err(|e| RpinError::invalid(format!("failed to read asset policies: {e}")))?;
        let mut policy = crate::audit::load_policy_tx(&tx, &resolution.asset_id)?;
        let matching_roots = matching_root_locations_conn(&tx, target)?;

        if resolution.entry_kind == EntryKind::File {
            policy = merge_matching_file_policies_tx(&tx, target, &matching_roots, policy)?;
        }
        policy = merge_enclosing_directory_policies_tx(&tx, target, &matching_roots, policy)?;
        Ok(policy)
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

    #[allow(clippy::too_many_arguments)]
    fn resolve_file_asset(
        &mut self,
        reference: &Reference,
        record: AssetRecord,
        aliases: Vec<String>,
        retired_aliases: Vec<String>,
        deprecated_alias: bool,
        canonical_root: &Path,
        asset_base: &Path,
    ) -> Result<Resolution, RpinError> {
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

        let (computed_sha, computed_size, resolved_revision) = if let Some(ref rev_prefix) =
            reference.revision
        {
            let (full_commit, blob_sha, blob_size) =
                verify_git_revision(canonical_root, &canonical_file, rev_prefix)?;
            (blob_sha, blob_size, Some(full_commit))
        } else {
            let (sha, size) = compute_file_sha256(&canonical_file)?;
            if let Some(ref expected_sha) = record.sha256 {
                if *expected_sha != sha {
                    return Err(RpinError::missing_file(
                        "file at registered path does not match recorded SHA-256",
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
                    .map_err(|e| {
                        RpinError::invalid(format!("failed to store lazy SHA-256: {e}"))
                    })?;
                if changed == 0 {
                    let current = self.load_asset(&record.asset_id)?;
                    if current.sha256.as_deref() != Some(&sha) || current.size_bytes != Some(size) {
                        return Err(RpinError::missing_file(
                            "file fingerprint changed concurrently during resolution",
                        ));
                    }
                }
            }
            (sha, size, None)
        };

        validate_file_fragment(&canonical_file, reference.fragment.as_ref())?;

        let canonical_ref = Reference {
            asset: reference.asset.clone(),
            revision: resolved_revision.clone(),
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
            verification: VerificationResolution {
                state: VerificationState::Verified,
                sha256: Some(computed_sha),
                size_bytes: Some(computed_size),
                revision: resolved_revision,
            },
            policy: record.policy,
            title: record.title,
            notes: record.notes,
            tags: record.tags,
            captured_at: record.captured_at,
            fragment: reference.fragment.clone(),
        })
    }

    fn resolve_directory_asset(
        reference: &Reference,
        record: AssetRecord,
        aliases: Vec<String>,
        retired_aliases: Vec<String>,
        deprecated_alias: bool,
        canonical_root: &Path,
        asset_base: &Path,
    ) -> Result<Resolution, RpinError> {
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
        let (entry_kind, verification, resolved_revision) = verify_directory_member_target(
            reference,
            canonical_root,
            &current_path,
            target_meta.is_file(),
        )?;

        let canonical_ref = Reference {
            asset: reference.asset.clone(),
            revision: resolved_revision,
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

    /// Look up an asset record by alias or 26-character Crockford Base32 ID.
    ///
    /// # Errors
    ///
    /// Returns `UnknownAsset` if no matching asset exists in the registry.
    pub fn load_asset(&self, asset_or_alias: &str) -> Result<AssetRecord, RpinError> {
        load_asset_conn(&self.conn, asset_or_alias)
    }

    pub(crate) fn list_root_tags(&self, root_name: &str) -> Result<Vec<String>, RpinError> {
        list_root_tags_conn(&self.conn, root_name)
    }

    pub(crate) fn find_asset_by_location(
        &self,
        root_name: &str,
        relative_path: &str,
    ) -> Result<Option<String>, RpinError> {
        find_asset_by_location_conn(&self.conn, root_name, relative_path)
    }

    pub(crate) fn find_enclosing_directory_asset(
        &self,
        root_name: &str,
        relative_path: &str,
    ) -> Result<Option<(String, Vec<String>)>, RpinError> {
        find_enclosing_directory_asset_conn(&self.conn, root_name, relative_path)
    }

    pub(crate) fn list_aliases_split(
        &self,
        asset_id: &str,
    ) -> Result<(Vec<String>, Vec<String>), RpinError> {
        list_aliases_split_conn(&self.conn, asset_id)
    }

    pub(crate) fn resolve_root_dir(&self, root_name: &str) -> Result<PathBuf, RpinError> {
        resolve_root_dir_conn(&self.conn, root_name)
    }

    /// Check whether a registered storage root contains this canonical path.
    ///
    /// # Errors
    ///
    /// Returns a registry error if the configured roots cannot be read.
    pub fn has_storage_root(&self, canonical_target: &Path) -> Result<bool, RpinError> {
        Ok(!matching_root_locations_conn(&self.conn, canonical_target)?.is_empty())
    }

    pub(crate) fn map_path_to_root(
        &self,
        canonical_target: &Path,
    ) -> Result<(String, String), RpinError> {
        map_path_to_root_conn(&self.conn, canonical_target)
    }
}

pub(crate) fn register_asset_tx(
    tx: &Transaction<'_>,
    path: &Path,
    options: &AddOptions,
) -> Result<(AssetRecord, bool), RpinError> {
    let validated_alias = options.alias.as_deref().map(parse_alias).transpose()?;
    let validated_title = options.title.as_deref().map(validate_title).transpose()?;
    let validated_notes = options.notes.as_deref().map(validate_notes).transpose()?;
    let explicit_tags = normalize_tags(&options.tags)?;
    let metadata = fs::metadata(path).map_err(|_| {
        RpinError::missing_file(format!("asset path does not exist: {}", path.display()))
    })?;
    let entry_kind = if metadata.is_file() {
        EntryKind::File
    } else if metadata.is_dir() {
        EntryKind::Directory
    } else {
        return Err(RpinError::invalid(
            "asset path must be a regular file or directory",
        ));
    };

    let canonical_target = canonicalize_clean(path)
        .map_err(|e| RpinError::missing_file(format!("failed to canonicalize asset path: {e}")))?;
    let (root_name, relative_path) = map_path_to_root_conn(tx, &canonical_target)?;
    let root_default_tags = list_root_tags_conn(tx, &root_name)?;
    let (fm_title, fm_tags) = if entry_kind == EntryKind::File {
        extract_markdown_frontmatter(&canonical_target)
    } else {
        (None, Vec::new())
    };
    let all_new_tags = merge_tag_lists(&root_default_tags, &fm_tags, &explicit_tags);

    let size_bytes = (entry_kind == EntryKind::File).then_some(metadata.len());
    let mtime_ns = (entry_kind == EntryKind::File)
        .then(|| extract_mtime_ns(&metadata))
        .flatten();

    let existing_record = find_asset_by_location_conn(tx, &root_name, &relative_path)?
        .map(|id| load_asset_conn(tx, &id))
        .transpose()?;

    let created = existing_record.is_none();
    let asset_id = if let Some(existing) = existing_record {
        apply_existing_asset_updates_tx(
            tx,
            &existing,
            validated_alias.as_deref(),
            options,
            validated_title.as_deref().or(fm_title.as_deref()),
            validated_notes.as_deref(),
            &all_new_tags,
        )?;
        existing.asset_id
    } else {
        insert_new_asset_tx(
            tx,
            entry_kind,
            &root_name,
            &relative_path,
            size_bytes,
            mtime_ns,
            validated_alias.as_deref(),
            options,
            validated_title.as_deref().or(fm_title.as_deref()),
            validated_notes.as_deref(),
            &all_new_tags,
        )?
    };

    Ok((load_asset_conn(tx, &asset_id)?, created))
}

pub(crate) fn load_asset_conn(
    conn: &Connection,
    asset_or_alias: &str,
) -> Result<AssetRecord, RpinError> {
    let ident = parse_asset_ident(asset_or_alias)?;
    let asset_id = if is_asset_id(&ident) {
        ident
    } else {
        conn.query_row(
            "SELECT asset_id FROM aliases WHERE alias = ?1",
            params![ident],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|e| RpinError::invalid(format!("failed to query alias: {e}")))?
        .ok_or_else(|| {
            RpinError::unknown_asset(format!("unknown asset alias '{asset_or_alias}'"))
        })?
    };
    let tags = list_asset_tags_conn(conn, &asset_id)?;

    conn.query_row(
        "SELECT asset_id, entry_kind, root_name, relative_path,
                size_bytes, mtime_ns, sha256,
                sensitivity, license, quarantine,
                title, notes, captured_at
         FROM assets
         WHERE asset_id = ?1",
        params![asset_id],
        |row| {
            let entry_kind_raw: String = row.get(1)?;
            let size_db: Option<i64> = row.get(4)?;
            let sensitivity_raw: String = row.get(7)?;
            let license_raw: String = row.get(8)?;
            let quarantine_int: i32 = row.get(9)?;
            Ok((
                row.get::<_, String>(0)?,
                entry_kind_raw,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                size_db,
                row.get::<_, Option<i64>>(5)?,
                row.get::<_, Option<String>>(6)?,
                sensitivity_raw,
                license_raw,
                quarantine_int != 0,
                row.get::<_, Option<String>>(10)?,
                row.get::<_, Option<String>>(11)?,
                row.get::<_, Option<i64>>(12)?,
            ))
        },
    )
    .optional()
    .map_err(|e| RpinError::invalid(format!("failed to query asset: {e}")))?
    .ok_or_else(|| RpinError::unknown_asset(format!("unknown asset ID '{asset_id}'")))
    .and_then(
        |(
            id,
            kind_raw,
            root_name,
            relative_path,
            size_db,
            mtime_ns,
            sha256,
            sens_raw,
            lic_raw,
            quarantine,
            title,
            notes,
            captured_at_db,
        )| {
            let size_bytes = size_db
                .map(u64::try_from)
                .transpose()
                .map_err(|_| RpinError::invalid("negative size_bytes in registry"))?;
            let captured_at = captured_at_db
                .filter(|v| *v > 0)
                .map(u64::try_from)
                .transpose()
                .map_err(|_| RpinError::invalid("negative captured_at in registry"))?;
            Ok(AssetRecord {
                asset_id: id,
                entry_kind: EntryKind::from_db(&kind_raw)?,
                root_name,
                relative_path,
                size_bytes,
                mtime_ns,
                sha256,
                policy: Policy {
                    sensitivity: Sensitivity::parse_str(&sens_raw)?,
                    license: License::parse_str(&lic_raw)?,
                    quarantine,
                },
                title,
                notes,
                tags,
                captured_at,
            })
        },
    )
}

pub(crate) fn list_root_tags_conn(
    conn: &Connection,
    root_name: &str,
) -> Result<Vec<String>, RpinError> {
    let mut stmt = conn
        .prepare("SELECT tag FROM root_tags WHERE root_name = ?1 ORDER BY tag")
        .map_err(|e| RpinError::invalid(format!("failed to query root tags: {e}")))?;
    stmt.query_map(params![root_name], |row| row.get::<_, String>(0))
        .map_err(|e| RpinError::invalid(format!("failed to read root tags: {e}")))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| RpinError::invalid(format!("root tag row error: {e}")))
}

fn list_asset_tags_conn(conn: &Connection, asset_id: &str) -> Result<Vec<String>, RpinError> {
    let mut stmt = conn
        .prepare("SELECT tag FROM asset_tags WHERE asset_id = ?1 ORDER BY tag")
        .map_err(|e| RpinError::invalid(format!("failed to query asset tags: {e}")))?;
    stmt.query_map(params![asset_id], |row| row.get::<_, String>(0))
        .map_err(|e| RpinError::invalid(format!("failed to read asset tags: {e}")))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| RpinError::invalid(format!("asset tag row error: {e}")))
}

pub(crate) fn find_asset_by_location_conn(
    conn: &Connection,
    root_name: &str,
    relative_path: &str,
) -> Result<Option<String>, RpinError> {
    conn.query_row(
        "SELECT asset_id FROM assets WHERE root_name = ?1 AND relative_path = ?2",
        params![root_name, relative_path],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .map_err(|e| RpinError::invalid(format!("failed to query existing asset: {e}")))
}

pub(crate) fn find_enclosing_directory_asset_conn(
    conn: &Connection,
    root_name: &str,
    relative_path: &str,
) -> Result<Option<(String, Vec<String>)>, RpinError> {
    let mut stmt = conn
        .prepare(
            "SELECT asset_id, relative_path
             FROM assets
             WHERE root_name = ?1 AND entry_kind = 'directory'
             ORDER BY length(relative_path) DESC",
        )
        .map_err(|e| RpinError::invalid(format!("failed to query directory assets: {e}")))?;
    let rows = stmt
        .query_map(params![root_name], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|e| RpinError::invalid(format!("failed to iterate directory assets: {e}")))?;

    for row in rows {
        let (asset_id, dir_rel) =
            row.map_err(|e| RpinError::invalid(format!("directory row error: {e}")))?;
        let prefix = format!("{dir_rel}/");
        if let Some(remainder) = relative_path.strip_prefix(&prefix)
            && !remainder.is_empty()
        {
            let segments: Vec<String> = remainder.split('/').map(str::to_owned).collect();
            if segments.iter().all(|s| validate_member(s).is_ok()) {
                return Ok(Some((asset_id, segments)));
            }
        }
    }
    Ok(None)
}

pub(crate) fn list_aliases_split_conn(
    conn: &Connection,
    asset_id: &str,
) -> Result<(Vec<String>, Vec<String>), RpinError> {
    let mut stmt = conn
        .prepare("SELECT alias, retired FROM aliases WHERE asset_id = ?1 ORDER BY alias")
        .map_err(|e| RpinError::invalid(format!("failed to prepare alias query: {e}")))?;
    let rows = stmt
        .query_map(params![asset_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i32>(1)? != 0))
        })
        .map_err(|e| RpinError::invalid(format!("failed to query aliases: {e}")))?;
    let mut active = Vec::new();
    let mut retired = Vec::new();
    for row in rows {
        let (alias, is_retired) =
            row.map_err(|e| RpinError::invalid(format!("alias row error: {e}")))?;
        if is_retired {
            retired.push(alias);
        } else {
            active.push(alias);
        }
    }
    Ok((active, retired))
}

pub(crate) fn resolve_root_dir_conn(
    conn: &Connection,
    root_name: &str,
) -> Result<PathBuf, RpinError> {
    let local_path: String = conn
        .query_row(
            "SELECT local_path FROM roots WHERE name = ?1",
            params![root_name],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| RpinError::invalid(format!("failed to query root '{root_name}': {e}")))?
        .ok_or_else(|| {
            RpinError::unmapped_root(format!("storage root '{root_name}' is not mapped"))
        })?;

    let path = PathBuf::from(&local_path);
    let meta = fs::metadata(&path).map_err(|_| {
        RpinError::unmapped_root(format!(
            "storage root '{root_name}' directory does not exist at {local_path}"
        ))
    })?;
    if !meta.is_dir() {
        return Err(RpinError::unmapped_root(format!(
            "storage root '{root_name}' is not a directory at {local_path}"
        )));
    }
    canonicalize_clean(&path).map_err(|_| {
        RpinError::unmapped_root(format!(
            "failed to canonicalize storage root '{root_name}' at {local_path}"
        ))
    })
}

pub(crate) fn map_path_to_root_conn(
    conn: &Connection,
    canonical_target: &Path,
) -> Result<(String, String), RpinError> {
    let matches = matching_root_locations_conn(conn, canonical_target)?;
    // Roots are ordered by name. Keep the first name on equal depth.
    let (_, name, relative) = matches
        .into_iter()
        .rev()
        .max_by_key(|(root, _, _)| root.components().count())
        .ok_or_else(|| {
            RpinError::unmapped_root(format!(
                "path '{}' is not inside any registered storage root",
                canonical_target.display()
            ))
        })?;
    if relative.is_empty() {
        return Err(RpinError::invalid(
            "cannot register a storage root directory itself as an asset",
        ));
    }
    Ok((name, relative))
}

fn matching_root_locations_conn(
    conn: &Connection,
    canonical_target: &Path,
) -> Result<Vec<(PathBuf, String, String)>, RpinError> {
    let mut stmt = conn
        .prepare("SELECT name, local_path FROM roots ORDER BY name")
        .map_err(|e| RpinError::invalid(format!("failed to query roots: {e}")))?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|e| RpinError::invalid(format!("failed to read roots: {e}")))?;

    let mut matches = Vec::new();
    for row in rows {
        let (name, local_path) =
            row.map_err(|e| RpinError::invalid(format!("root row error: {e}")))?;
        let root_path = PathBuf::from(&local_path);
        let canonical_root = canonicalize_clean(&root_path).unwrap_or(root_path);
        if let Some(rel_parts) = relative_components_within(canonical_target, &canonical_root) {
            matches.push((canonical_root, name, rel_parts.join("/")));
        }
    }

    Ok(matches)
}

/// Validate and trim a single-line asset display title.
///
/// # Errors
///
/// Returns `InvalidReference` if the title is empty after trimming or contains
/// newline characters.
pub fn validate_title(raw: &str) -> Result<String, RpinError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(RpinError::invalid("title must not be empty"));
    }
    if trimmed.contains('\n') || trimmed.contains('\r') || trimmed.chars().any(char::is_control) {
        return Err(RpinError::invalid(
            "title must be a single line without control characters",
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validate and trim asset provenance/context notes.
///
/// # Errors
///
/// Returns `InvalidReference` if the notes string is empty after trimming.
pub fn validate_notes(raw: &str) -> Result<String, RpinError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(RpinError::invalid("notes must not be empty"));
    }
    Ok(trimmed.to_owned())
}

/// Validate and normalize a single tag token to lowercase ASCII (`a-z`, `0-9`,
/// `-`, `_`, `.`, `/`).
///
/// # Errors
///
/// Returns `InvalidReference` if the tag is empty, longer than 64 characters,
/// starts/ends with punctuation, or contains unsupported characters.
pub fn parse_tag(raw: &str) -> Result<String, RpinError> {
    let normalized = raw.trim().to_ascii_lowercase();
    if normalized.is_empty() || normalized.len() > 64 {
        return Err(RpinError::invalid(
            "tag must be 1..=64 characters after trimming",
        ));
    }
    let bytes = normalized.as_bytes();
    if !bytes[0].is_ascii_alphanumeric() || !bytes[bytes.len() - 1].is_ascii_alphanumeric() {
        return Err(RpinError::invalid(format!(
            "tag '{raw}' must start and end with an ASCII letter or digit"
        )));
    }
    if normalized.contains("..") || normalized.contains("//") {
        return Err(RpinError::invalid(format!(
            "tag '{raw}' must not contain '..' or '//'"
        )));
    }
    if !bytes.iter().all(|b| {
        b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.' | b'/')
    }) {
        return Err(RpinError::invalid(format!(
            "tag '{raw}' contains unsupported characters (allowed: a-z, 0-9, -, _, ., /)"
        )));
    }
    Ok(normalized)
}

/// Parse a tag argument that may contain a single tag or a comma/semicolon-separated
/// list of tags (e.g. `okuma` or `plc;okuma,atc`).
///
/// # Errors
///
/// Returns `InvalidReference` if no tags are present or any tag is invalid.
pub fn parse_tag_list(raw: &str) -> Result<Vec<String>, RpinError> {
    let parts: Vec<&str> = raw
        .split([',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return Err(RpinError::invalid("tag value must not be empty"));
    }
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        let tag = parse_tag(part)?;
        if !out.contains(&tag) {
            out.push(tag);
        }
    }
    Ok(out)
}

pub(crate) fn normalize_tags(raw_tags: &[String]) -> Result<Vec<String>, RpinError> {
    let mut set = std::collections::BTreeSet::new();
    for raw in raw_tags {
        for tag in parse_tag_list(raw)? {
            set.insert(tag);
        }
    }
    Ok(set.into_iter().collect())
}

fn merge_tag_lists(a: &[String], b: &[String], c: &[String]) -> Vec<String> {
    let mut set = std::collections::BTreeSet::new();
    for item in a.iter().chain(b.iter()).chain(c.iter()) {
        set.insert(item.clone());
    }
    set.into_iter().collect()
}

/// Read-only extraction of `title` and `tags` from Markdown YAML frontmatter
/// (`---\ntitle: ...\ntags: [a, b]\n---`) at the top of `.md` / `.markdown` files.
#[must_use]
pub fn extract_markdown_frontmatter(path: &Path) -> (Option<String>, Vec<String>) {
    let is_md = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown"));
    if !is_md {
        return (None, Vec::new());
    }
    let Ok(file) = File::open(path) else {
        return (None, Vec::new());
    };
    let mut buf = Vec::with_capacity(4096);
    if file.take(4096).read_to_end(&mut buf).is_err() {
        return (None, Vec::new());
    }
    // Decode the longest valid UTF-8 prefix so a 4 KB window that ends in the
    // middle of a multi-byte character still yields the frontmatter above it.
    let text = match std::str::from_utf8(&buf) {
        Ok(text) => text,
        Err(partial) => std::str::from_utf8(&buf[..partial.valid_up_to()]).unwrap_or(""),
    };
    parse_yaml_frontmatter_block(text)
}

fn parse_yaml_frontmatter_block(text: &str) -> (Option<String>, Vec<String>) {
    let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = stripped.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (None, Vec::new());
    }
    let mut title: Option<String> = None;
    let mut tags = std::collections::BTreeSet::new();
    for line in lines {
        let trimmed = line.trim();
        if trimmed == "---" || trimmed == "..." {
            return (title, tags.into_iter().collect());
        }
        if let Some(rest) = trimmed.strip_prefix("title:") {
            let unquoted = rest.trim().trim_matches(['"', '\'']);
            if let Ok(valid) = validate_title(unquoted) {
                title = Some(valid);
            }
        } else if let Some(rest) = trimmed.strip_prefix("tags:") {
            let bracket_trimmed = rest.trim().trim_start_matches('[').trim_end_matches(']');
            for token in bracket_trimmed.split([',', ';']) {
                let candidate = token.trim().trim_matches(['"', '\'']);
                if let Ok(valid_tag) = parse_tag(candidate) {
                    tags.insert(valid_tag);
                }
            }
        }
    }
    (None, Vec::new())
}

fn asset_matches_query(
    record: &AssetRecord,
    aliases: &[String],
    retired_aliases: &[String],
    needle_lower: &str,
) -> bool {
    record.asset_id.to_lowercase().contains(needle_lower)
        || record.root_name.to_lowercase().contains(needle_lower)
        || record.relative_path.to_lowercase().contains(needle_lower)
        || aliases
            .iter()
            .any(|a| a.to_lowercase().contains(needle_lower))
        || retired_aliases
            .iter()
            .any(|a| a.to_lowercase().contains(needle_lower))
        || record
            .title
            .as_ref()
            .is_some_and(|t| t.to_lowercase().contains(needle_lower))
        || record
            .notes
            .as_ref()
            .is_some_and(|n| n.to_lowercase().contains(needle_lower))
        || record.tags.iter().any(|t| t.contains(needle_lower))
}

pub(crate) fn current_unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

fn apply_existing_asset_updates_tx(
    tx: &rusqlite::Transaction<'_>,
    existing: &AssetRecord,
    validated_alias: Option<&str>,
    options: &AddOptions,
    new_title: Option<&str>,
    new_notes: Option<&str>,
    new_tags: &[String],
) -> Result<(), RpinError> {
    if let Some(alias) = validated_alias {
        bind_alias_tx(tx, &existing.asset_id, alias)?;
    }
    if options.has_explicit_policy() {
        let requested = options.resolved_policy(existing.policy);
        tx.execute(
            "UPDATE assets
             SET sensitivity = CASE
                     WHEN (CASE sensitivity
                         WHEN 'public' THEN 0 WHEN 'internal' THEN 1 ELSE 2 END)
                       < (CASE ?1
                         WHEN 'public' THEN 0 WHEN 'internal' THEN 1 ELSE 2 END)
                     THEN ?1 ELSE sensitivity END,
                 license = CASE
                     WHEN (CASE license WHEN 'unrestricted' THEN 0 ELSE 1 END)
                       < (CASE ?2 WHEN 'unrestricted' THEN 0 ELSE 1 END)
                     THEN ?2 ELSE license END,
                 quarantine = MAX(quarantine, ?3)
             WHERE asset_id = ?4",
            params![
                requested.sensitivity.as_str(),
                requested.license.as_str(),
                i32::from(requested.quarantine),
                existing.asset_id
            ],
        )
        .map_err(|e| RpinError::invalid(format!("failed to update asset policy: {e}")))?;
    }
    if let Some(title) = new_title
        && (options.title.is_some() || existing.title.is_none())
    {
        tx.execute(
            "UPDATE assets SET title = ?1 WHERE asset_id = ?2",
            params![title, existing.asset_id],
        )
        .map_err(|e| RpinError::invalid(format!("failed to update asset title: {e}")))?;
    }
    if let Some(notes) = new_notes {
        tx.execute(
            "UPDATE assets SET notes = ?1 WHERE asset_id = ?2",
            params![notes, existing.asset_id],
        )
        .map_err(|e| RpinError::invalid(format!("failed to update asset notes: {e}")))?;
    }
    for tag in new_tags {
        tx.execute(
            "INSERT OR IGNORE INTO asset_tags (asset_id, tag) VALUES (?1, ?2)",
            params![existing.asset_id, tag],
        )
        .map_err(|e| RpinError::invalid(format!("failed to insert asset tag '{tag}': {e}")))?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn insert_new_asset_tx(
    tx: &rusqlite::Transaction<'_>,
    entry_kind: EntryKind,
    root_name: &str,
    relative_path: &str,
    size_bytes: Option<u64>,
    mtime_ns: Option<i64>,
    validated_alias: Option<&str>,
    options: &AddOptions,
    title: Option<&str>,
    notes: Option<&str>,
    tags: &[String],
) -> Result<String, RpinError> {
    if let Some(alias) = validated_alias {
        let owner: Option<String> = tx
            .query_row(
                "SELECT asset_id FROM aliases WHERE alias = ?1",
                params![alias],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| RpinError::invalid(format!("failed to check alias: {e}")))?;
        if owner.is_some() {
            return Err(RpinError::invalid(
                "alias has already been issued to another asset",
            ));
        }
    }
    let new_id = generate_asset_id().map_err(RpinError::invalid)?;
    let size_db = size_bytes
        .map(i64::try_from)
        .transpose()
        .map_err(|_| RpinError::invalid("file size exceeds SQLite integer range"))?;
    let policy = options.resolved_policy(Policy::default());
    let captured_at = current_unix_seconds();
    tx.execute(
        "INSERT INTO assets (
            asset_id, entry_kind, root_name, relative_path,
            size_bytes, mtime_ns, sha256,
            sensitivity, license, quarantine,
            title, notes, captured_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            new_id,
            entry_kind.as_str(),
            root_name,
            relative_path,
            size_db,
            mtime_ns,
            policy.sensitivity.as_str(),
            policy.license.as_str(),
            i32::from(policy.quarantine),
            title,
            notes,
            captured_at,
        ],
    )
    .map_err(|e| RpinError::invalid(format!("failed to insert asset: {e}")))?;

    if let Some(alias) = validated_alias {
        bind_alias_tx(tx, &new_id, alias)?;
    }
    for tag in tags {
        tx.execute(
            "INSERT OR IGNORE INTO asset_tags (asset_id, tag) VALUES (?1, ?2)",
            params![new_id, tag],
        )
        .map_err(|e| RpinError::invalid(format!("failed to insert asset tag '{tag}': {e}")))?;
    }
    Ok(new_id)
}

fn bind_alias_tx(
    tx: &rusqlite::Transaction<'_>,
    asset_id: &str,
    alias: &str,
) -> Result<(), RpinError> {
    let existing: Option<(String, i32)> = tx
        .query_row(
            "SELECT asset_id, retired FROM aliases WHERE alias = ?1",
            params![alias],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| RpinError::invalid(format!("failed to query alias '{alias}': {e}")))?;

    match existing {
        Some((owner_id, 0)) if owner_id == asset_id => Ok(()),
        Some(_) => Err(RpinError::invalid(format!(
            "alias '{alias}' has already been issued and cannot be reassigned"
        ))),
        None => {
            tx.execute(
                "INSERT INTO aliases (alias, asset_id, retired) VALUES (?1, ?2, 0)",
                params![alias, asset_id],
            )
            .map_err(|e| RpinError::invalid(format!("failed to insert alias '{alias}': {e}")))?;
            Ok(())
        }
    }
}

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

/// Check whether `target` lies inside (or equals) `root`, comparing path
/// components case-insensitively on Windows.
#[must_use]
pub fn path_is_within(target: &Path, root: &Path) -> bool {
    relative_components_within(target, root).is_some()
}

fn paths_equal_platform(left: &Path, right: &Path) -> bool {
    let mut left_iter = left.components();
    let mut right_iter = right.components();
    loop {
        match (left_iter.next(), right_iter.next()) {
            (Some(l), Some(r)) if components_equal(l, r) => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

fn relative_paths_equal_platform(left: &str, right: &str) -> bool {
    if cfg!(windows) {
        left.to_lowercase() == right.to_lowercase()
    } else {
        left == right
    }
}

fn is_ancestor_relative_platform(dir_rel: &str, target_rel: &str) -> bool {
    if relative_paths_equal_platform(dir_rel, target_rel) {
        return true;
    }
    if cfg!(windows) {
        let dir_lower = dir_rel.to_lowercase();
        let target_lower = target_rel.to_lowercase();
        target_lower
            .strip_prefix(&dir_lower)
            .is_some_and(|rest| rest.starts_with('/'))
    } else {
        target_rel
            .strip_prefix(dir_rel)
            .is_some_and(|rest| rest.starts_with('/'))
    }
}

fn path_has_symlink_component(root_path: &Path, relative_path: &str) -> bool {
    let mut current = root_path.to_path_buf();
    for segment in relative_path.split('/') {
        if segment.is_empty() {
            continue;
        }
        current.push(segment);
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    false
}

fn merge_matching_file_policies_tx(
    tx: &Transaction<'_>,
    target: &Path,
    matching_roots: &[(PathBuf, String, String)],
    mut policy: Policy,
) -> Result<Policy, RpinError> {
    let mut stmt = tx
        .prepare(
            "SELECT relative_path, sensitivity, license, quarantine FROM assets
             WHERE root_name = ?1 AND entry_kind = 'file'
               AND (quarantine > ?2 OR (license = 'restricted' AND license != ?3)
                    OR (sensitivity = 'confidential' AND sensitivity != ?4)
                    OR (sensitivity = 'internal' AND ?4 = 'public'))",
        )
        .map_err(|e| RpinError::invalid(format!("failed to prepare file policy lookup: {e}")))?;

    for (root_path, name, relative) in matching_roots {
        let rows = stmt
            .query_map(
                params![
                    name,
                    policy.quarantine,
                    policy.license.as_str(),
                    policy.sensitivity.as_str()
                ],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, bool>(3)?,
                    ))
                },
            )
            .map_err(|e| RpinError::invalid(format!("failed to query file policies: {e}")))?;
        for row in rows {
            let (stored, sensitivity, license, quarantine) =
                row.map_err(|e| RpinError::invalid(format!("failed to read file policy: {e}")))?;
            let matches_target = if stored == *relative {
                true
            } else if relative_paths_equal_platform(&stored, relative) {
                canonicalize_clean(&join_relative(root_path, &stored))
                    .is_ok_and(|path| paths_equal_platform(&path, target))
            } else if path_has_symlink_component(root_path, &stored) {
                canonicalize_clean(&join_relative(root_path, &stored))
                    .is_ok_and(|path| paths_equal_platform(&path, target))
            } else {
                false
            };
            if matches_target {
                policy = policy.merge_restrictive(Policy {
                    sensitivity: Sensitivity::parse_str(&sensitivity)?,
                    license: License::parse_str(&license)?,
                    quarantine,
                });
            }
        }
    }
    Ok(policy)
}

fn merge_enclosing_directory_policies_tx(
    tx: &Transaction<'_>,
    target: &Path,
    matching_roots: &[(PathBuf, String, String)],
    mut policy: Policy,
) -> Result<Policy, RpinError> {
    let mut stmt = tx
        .prepare(
            "SELECT relative_path, sensitivity, license, quarantine FROM assets
             WHERE root_name = ?1 AND entry_kind = 'directory'
               AND (quarantine > ?2 OR (license = 'restricted' AND license != ?3)
                    OR (sensitivity = 'confidential' AND sensitivity != ?4)
                    OR (sensitivity = 'internal' AND ?4 = 'public'))",
        )
        .map_err(|e| {
            RpinError::invalid(format!("failed to prepare directory policy lookup: {e}"))
        })?;

    for (root_path, name, relative) in matching_roots {
        let rows = stmt
            .query_map(
                params![
                    name,
                    policy.quarantine,
                    policy.license.as_str(),
                    policy.sensitivity.as_str()
                ],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, bool>(3)?,
                    ))
                },
            )
            .map_err(|e| RpinError::invalid(format!("failed to query directory policies: {e}")))?;
        for row in rows {
            let (stored_dir, sensitivity, license, quarantine) = row
                .map_err(|e| RpinError::invalid(format!("failed to read directory policy: {e}")))?;
            let encloses_target = if is_ancestor_relative_platform(&stored_dir, relative) {
                true
            } else if path_has_symlink_component(root_path, &stored_dir) {
                canonicalize_clean(&join_relative(root_path, &stored_dir))
                    .is_ok_and(|dir| relative_components_within(target, &dir).is_some())
            } else {
                false
            };
            if encloses_target {
                policy = policy.merge_restrictive(Policy {
                    sensitivity: Sensitivity::parse_str(&sensitivity)?,
                    license: License::parse_str(&license)?,
                    quarantine,
                });
            }
        }
    }
    Ok(policy)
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

fn compute_bytes_sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        write!(&mut hex, "{byte:02x}").expect("writing to String cannot fail");
    }
    hex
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
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        write!(&mut hex, "{byte:02x}").expect("writing to String cannot fail");
    }
    Ok((hex, total_bytes))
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
) -> Result<(EntryKind, VerificationResolution, Option<String>), RpinError> {
    if is_file {
        let (state, (sha256, size_bytes), rev) = if let Some(ref rev_prefix) = reference.revision {
            let (full_commit, blob_sha, blob_size) =
                verify_git_revision(canonical_root, current_path, rev_prefix)?;
            (
                VerificationState::Verified,
                (blob_sha, blob_size),
                Some(full_commit),
            )
        } else {
            let sha_size = compute_file_sha256(current_path)?;
            (VerificationState::FolderMember, sha_size, None)
        };
        validate_file_fragment(current_path, reference.fragment.as_ref())?;
        Ok((
            EntryKind::File,
            VerificationResolution {
                state,
                sha256: Some(sha256),
                size_bytes: Some(size_bytes),
                revision: rev.clone(),
            },
            rev,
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
                sha256: None,
                size_bytes: None,
                revision: None,
            },
            None,
        ))
    }
}

pub(crate) fn validate_file_fragment(
    path: &Path,
    fragment: Option<&Fragment>,
) -> Result<(), RpinError> {
    match fragment {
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

pub(crate) fn validate_line_fragment(path: &Path, start: u32, end: u32) -> Result<(), RpinError> {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
    {
        return Err(RpinError::unsupported(
            "PDF assets only support #page=N fragments",
        ));
    }
    let mut file = File::open(path).map_err(|_| {
        RpinError::missing_file(format!("unable to open file '{}'", path.display()))
    })?;
    let mut buffer = [0u8; 8192];
    let mut total_bytes: u64 = 0;
    let mut newlines: u64 = 0;
    let mut last_byte: u8 = b'\n';
    loop {
        let count = file.read(&mut buffer).map_err(|e| {
            RpinError::missing_file(format!("error reading '{}': {e}", path.display()))
        })?;
        if count == 0 {
            break;
        }
        total_bytes += u64::try_from(count).unwrap_or(0);
        for &b in &buffer[..count] {
            if b == b'\n' {
                newlines += 1;
            }
        }
        last_byte = buffer[count - 1];
    }
    let line_count = if total_bytes == 0 {
        0
    } else if last_byte == b'\n' {
        newlines
    } else {
        newlines + 1
    };
    if u64::from(end) > line_count {
        return Err(RpinError::missing_file(format!(
            "line range L{start}-L{end} exceeds file length ({line_count} lines)"
        )));
    }
    Ok(())
}

fn run_git_command(dir: &Path, args: &[&str]) -> Result<std::process::Output, RpinError> {
    let mut cmd = Command::new("git");
    crate::hide_console_window(cmd.arg("-C").arg(dir).args(args))
        .output()
        .map_err(|e| RpinError::handler_unavailable(format!("failed to invoke git: {e}")))
}

fn locate_enclosing_git_repo(
    canonical_root: &Path,
    target_file: &Path,
) -> Result<(PathBuf, String), RpinError> {
    let parent_dir = target_file
        .parent()
        .ok_or_else(|| RpinError::missing_file("target file has no parent directory"))?;
    let toplevel_out = run_git_command(parent_dir, &["rev-parse", "--show-toplevel"])?;
    if !toplevel_out.status.success() {
        return Err(RpinError::missing_file(format!(
            "file '{}' is not inside a git repository",
            target_file.display()
        )));
    }
    let toplevel_str = String::from_utf8_lossy(&toplevel_out.stdout)
        .trim()
        .to_owned();
    let canonical_repo = canonicalize_clean(Path::new(&toplevel_str)).map_err(|e| {
        RpinError::missing_file(format!("failed to canonicalize git repository root: {e}"))
    })?;
    if relative_components_within(&canonical_repo, canonical_root).is_none() {
        return Err(RpinError::missing_file(
            "enclosing git repository is outside the asset's storage root",
        ));
    }
    let repo_rel_parts = relative_components_within(target_file, &canonical_repo)
        .ok_or_else(|| RpinError::missing_file("target file escapes its git repository root"))?;
    if repo_rel_parts.is_empty() {
        return Err(RpinError::invalid(
            "git target cannot be the repository root",
        ));
    }
    Ok((canonical_repo, repo_rel_parts.join("/")))
}

pub(crate) fn resolve_git_head(
    canonical_root: &Path,
    target_file: &Path,
) -> Result<String, RpinError> {
    let (canonical_repo, _) = locate_enclosing_git_repo(canonical_root, target_file)?;
    let output = run_git_command(&canonical_repo, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    if !output.status.success() {
        return Err(RpinError::missing_file("git repository has no HEAD commit"));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .trim()
        .to_ascii_lowercase())
}

pub(crate) fn verify_git_revision(
    canonical_root: &Path,
    target_file: &Path,
    rev_prefix: &str,
) -> Result<(String, String, u64), RpinError> {
    let normalized_prefix = rev_prefix.to_ascii_lowercase();
    if !(7..=64).contains(&normalized_prefix.len())
        || !normalized_prefix.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(RpinError::invalid(
            "git revision must be 7 to 64 hexadecimal characters",
        ));
    }

    let (canonical_repo, repo_rel_path) = locate_enclosing_git_repo(canonical_root, target_file)?;

    // Expand the hex prefix strictly against object IDs (never branches or tags).
    let disambig_arg = format!("--disambiguate={normalized_prefix}");
    let disambig_out = run_git_command(&canonical_repo, &["rev-parse", &disambig_arg])?;
    if !disambig_out.status.success() {
        return Err(RpinError::missing_file(format!(
            "git revision '{normalized_prefix}' could not be queried"
        )));
    }

    let candidates: Vec<String> = String::from_utf8_lossy(&disambig_out.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();

    let mut matching_commits = Vec::new();
    for oid in candidates {
        if !oid.starts_with(&normalized_prefix) {
            continue;
        }
        let type_out = run_git_command(&canonical_repo, &["cat-file", "-t", &oid])?;
        if type_out.status.success() && String::from_utf8_lossy(&type_out.stdout).trim() == "commit"
        {
            matching_commits.push(oid);
        }
    }

    let full_commit = match matching_commits.as_slice() {
        [] => {
            return Err(RpinError::missing_file(format!(
                "git commit '{normalized_prefix}' not found in repository"
            )));
        }
        [single] => single.clone(),
        _ => {
            return Err(RpinError::invalid(format!(
                "ambiguous git revision prefix '{normalized_prefix}' ({} matching commits)",
                matching_commits.len()
            )));
        }
    };

    let object_spec = format!("{full_commit}:{repo_rel_path}");
    let type_out = run_git_command(&canonical_repo, &["cat-file", "-t", &object_spec])?;
    if !type_out.status.success() || String::from_utf8_lossy(&type_out.stdout).trim() != "blob" {
        return Err(RpinError::missing_file(format!(
            "'{repo_rel_path}' does not exist as a file in git commit {full_commit}"
        )));
    }

    let blob_out = run_git_command(&canonical_repo, &["cat-file", "blob", &object_spec])?;
    if !blob_out.status.success() {
        return Err(RpinError::missing_file(format!(
            "failed to read git blob '{object_spec}'"
        )));
    }

    let blob_sha = compute_bytes_sha256(&blob_out.stdout);
    let blob_size = u64::try_from(blob_out.stdout.len()).unwrap_or(0);

    let (disk_sha, disk_size) = compute_file_sha256(target_file)?;
    if disk_sha != blob_sha || disk_size != blob_size {
        return Err(RpinError::missing_file(format!(
            "working tree file '{repo_rel_path}' does not match pinned git commit {full_commit}"
        )));
    }

    Ok((full_commit, blob_sha, blob_size))
}

pub(crate) fn extract_mtime_ns(metadata: &fs::Metadata) -> Option<i64> {
    let modified = metadata.modified().ok()?;
    let duration = modified.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(duration.as_nanos()).ok()
}

pub(crate) fn scan_directory_for_hash(
    canonical_root: &Path,
    current_dir: &Path,
    expected_size: u64,
    expected_sha: &str,
    matches: &mut Vec<(String, Option<i64>)>,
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
                matches.push((rel_parts.join("/"), extract_mtime_ns(&metadata)));
            }
        }
    }
    Ok(())
}
