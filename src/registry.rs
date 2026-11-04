//! Machine-local SQLite asset registry and reference resolver.
//!
//! `Registry` owns asset identity, aliases, root prefix mappings, policy
//! attributes, lazy SHA-256 verification, and resolution of `kref:` references
//! to local filesystem locations. Asset files on disk are strictly read-only.

use std::fmt;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

use crate::reference::{
    ErrorKind, Fragment, ParseError, Reference, generate_asset_id, is_asset_id, parse_alias,
    parse_asset_ident, validate_member,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KrefError {
    pub kind: ErrorKind,
    pub detail: String,
}

impl KrefError {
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

impl From<ParseError> for KrefError {
    fn from(error: ParseError) -> Self {
        Self {
            kind: error.kind,
            detail: error.detail.to_owned(),
        }
    }
}

impl fmt::Display for KrefError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind.name(), self.detail)
    }
}

impl std::error::Error for KrefError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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
    pub fn parse_str(raw: &str) -> Result<Self, KrefError> {
        match raw {
            "public" => Ok(Self::Public),
            "internal" => Ok(Self::Internal),
            "confidential" => Ok(Self::Confidential),
            _ => Err(KrefError::invalid(
                "sensitivity must be public, internal, or confidential",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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
    pub fn parse_str(raw: &str) -> Result<Self, KrefError> {
        match raw {
            "unrestricted" => Ok(Self::Unrestricted),
            "restricted" => Ok(Self::Restricted),
            _ => Err(KrefError::invalid(
                "license must be unrestricted or restricted",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Policy {
    pub sensitivity: Sensitivity,
    pub license: License,
    pub quarantine: bool,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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

    fn from_db(raw: &str) -> Result<Self, KrefError> {
        match raw {
            "file" => Ok(Self::File),
            "directory" => Ok(Self::Directory),
            _ => Err(KrefError::invalid("corrupt entry_kind in registry")),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct AddOptions {
    pub alias: Option<String>,
    pub policy: Policy,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum VerificationState {
    Verified,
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Resolution {
    pub schema_version: u32,
    pub canonical_reference: String,
    pub asset_id: String,
    pub aliases: Vec<String>,
    pub entry_kind: EntryKind,
    pub location: LocationResolution,
    pub verification: VerificationResolution,
    pub policy: Policy,
    pub fragment: Option<Fragment>,
}

pub struct Registry {
    conn: Connection,
}

impl Registry {
    /// Open or initialize the machine-local SQLite registry at `db_path`.
    ///
    /// # Errors
    ///
    /// Returns an error if the database directory cannot be created or SQLite
    /// initialization fails.
    pub fn open(db_path: &Path) -> Result<Self, KrefError> {
        if let Some(parent) = db_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| {
                KrefError::invalid(format!("failed to create registry directory: {e}"))
            })?;
        }
        let conn = Connection::open(db_path)
            .map_err(|e| KrefError::invalid(format!("failed to open registry database: {e}")))?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             CREATE TABLE IF NOT EXISTS roots (
                 name TEXT PRIMARY KEY,
                 local_path TEXT NOT NULL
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
                 UNIQUE(root_name, relative_path)
             ) STRICT;
             CREATE TABLE IF NOT EXISTS aliases (
                 alias TEXT PRIMARY KEY,
                 asset_id TEXT NOT NULL REFERENCES assets(asset_id),
                 retired INTEGER NOT NULL DEFAULT 0 CHECK (retired IN (0, 1))
             ) STRICT;",
        )
        .map_err(|e| KrefError::invalid(format!("failed to initialize registry schema: {e}")))?;
        Ok(Self { conn })
    }

    /// Resolve the default machine-local SQLite registry path, honoring
    /// `KREF_DB` when set in the environment.
    ///
    /// # Errors
    ///
    /// Returns an error if no user local-data directory can be determined.
    pub fn default_db_path() -> Result<PathBuf, KrefError> {
        if let Some(custom) = std::env::var_os("KREF_DB")
            && !custom.is_empty()
        {
            return Ok(PathBuf::from(custom));
        }
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA")
            && !local_app_data.is_empty()
        {
            return Ok(PathBuf::from(local_app_data)
                .join("kref")
                .join("registry.sqlite3"));
        }
        if let Some(xdg_data) = std::env::var_os("XDG_DATA_HOME")
            && !xdg_data.is_empty()
        {
            return Ok(PathBuf::from(xdg_data)
                .join("kref")
                .join("registry.sqlite3"));
        }
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
            && !home.is_empty()
        {
            return Ok(PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("kref")
                .join("registry.sqlite3"));
        }
        Err(KrefError::invalid(
            "unable to determine default registry path; set KREF_DB",
        ))
    }

    /// Register or update a named machine-local storage root.
    ///
    /// # Errors
    ///
    /// Returns `InvalidReference` for an invalid root name, or `MissingFile`
    /// if `path` is not an existing directory.
    pub fn set_root(&mut self, name: &str, path: &Path) -> Result<PathBuf, KrefError> {
        let root_name = parse_alias(name)?;
        let metadata = fs::metadata(path).map_err(|_| {
            KrefError::missing_file(format!(
                "storage root directory not found: {}",
                path.display()
            ))
        })?;
        if !metadata.is_dir() {
            return Err(KrefError::invalid(format!(
                "storage root path is not a directory: {}",
                path.display()
            )));
        }
        let canonical = canonicalize_clean(path).map_err(|e| {
            KrefError::missing_file(format!("failed to canonicalize storage root: {e}"))
        })?;
        let canonical_str = canonical.to_string_lossy().into_owned();
        self.conn
            .execute(
                "INSERT INTO roots (name, local_path) VALUES (?1, ?2)
                 ON CONFLICT(name) DO UPDATE SET local_path = excluded.local_path",
                params![root_name, canonical_str],
            )
            .map_err(|e| KrefError::invalid(format!("failed to save storage root: {e}")))?;
        Ok(canonical)
    }

    /// Register a file or directory asset located inside a configured storage root.
    ///
    /// Size and modification time are recorded immediately; the full SHA-256 is
    /// marked pending (`None`) and computed lazily on resolve or relocation.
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
    ) -> Result<AssetRecord, KrefError> {
        let validated_alias = options.alias.as_deref().map(parse_alias).transpose()?;
        let metadata = fs::metadata(path).map_err(|_| {
            KrefError::missing_file(format!("asset path does not exist: {}", path.display()))
        })?;
        let entry_kind = if metadata.is_file() {
            EntryKind::File
        } else if metadata.is_dir() {
            EntryKind::Directory
        } else {
            return Err(KrefError::invalid(
                "asset path must be a regular file or directory",
            ));
        };

        let canonical_target = canonicalize_clean(path).map_err(|e| {
            KrefError::missing_file(format!("failed to canonicalize asset path: {e}"))
        })?;
        let (root_name, relative_path) = self.map_path_to_root(&canonical_target)?;

        let size_bytes = (entry_kind == EntryKind::File).then_some(metadata.len());
        let mtime_ns = (entry_kind == EntryKind::File)
            .then(|| extract_mtime_ns(&metadata))
            .flatten();

        let tx = self
            .conn
            .transaction()
            .map_err(|e| KrefError::invalid(format!("failed to start transaction: {e}")))?;

        let existing_id: Option<String> = tx
            .query_row(
                "SELECT asset_id FROM assets WHERE root_name = ?1 AND relative_path = ?2",
                params![root_name, relative_path],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| KrefError::invalid(format!("failed to query existing asset: {e}")))?;

        let asset_id = if let Some(existing_id) = existing_id {
            if let Some(ref alias) = validated_alias {
                bind_alias_tx(&tx, &existing_id, alias)?;
            }
            tx.execute(
                "UPDATE assets
                 SET sensitivity = ?1, license = ?2, quarantine = ?3
                 WHERE asset_id = ?4",
                params![
                    options.policy.sensitivity.as_str(),
                    options.policy.license.as_str(),
                    i32::from(options.policy.quarantine),
                    existing_id
                ],
            )
            .map_err(|e| KrefError::invalid(format!("failed to update asset policy: {e}")))?;
            existing_id
        } else {
            if let Some(ref alias) = validated_alias {
                let owner: Option<String> = tx
                    .query_row(
                        "SELECT asset_id FROM aliases WHERE alias = ?1",
                        params![alias],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(|e| KrefError::invalid(format!("failed to check alias: {e}")))?;
                if owner.is_some() {
                    return Err(KrefError::invalid(
                        "alias has already been issued to another asset",
                    ));
                }
            }
            let new_id = generate_asset_id().map_err(KrefError::invalid)?;
            let size_db = size_bytes
                .map(i64::try_from)
                .transpose()
                .map_err(|_| KrefError::invalid("file size exceeds SQLite integer range"))?;
            tx.execute(
                "INSERT INTO assets (
                    asset_id, entry_kind, root_name, relative_path,
                    size_bytes, mtime_ns, sha256,
                    sensitivity, license, quarantine
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8, ?9)",
                params![
                    new_id,
                    entry_kind.as_str(),
                    root_name,
                    relative_path,
                    size_db,
                    mtime_ns,
                    options.policy.sensitivity.as_str(),
                    options.policy.license.as_str(),
                    i32::from(options.policy.quarantine),
                ],
            )
            .map_err(|e| KrefError::invalid(format!("failed to insert asset: {e}")))?;

            if let Some(ref alias) = validated_alias {
                bind_alias_tx(&tx, &new_id, alias)?;
            }
            new_id
        };

        tx.commit()
            .map_err(|e| KrefError::invalid(format!("failed to commit asset: {e}")))?;

        self.load_asset(&asset_id)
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
    pub fn add_alias(&mut self, asset: &str, alias: &str) -> Result<String, KrefError> {
        let ident = parse_asset_ident(asset)?;
        let canonical_alias = parse_alias(alias)?;
        let record = self.load_asset(&ident)?;

        let tx = self
            .conn
            .transaction()
            .map_err(|e| KrefError::invalid(format!("failed to start transaction: {e}")))?;
        bind_alias_tx(&tx, &record.asset_id, &canonical_alias)?;
        tx.commit()
            .map_err(|e| KrefError::invalid(format!("failed to commit alias: {e}")))?;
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
    pub fn relink(&mut self, asset: &str, new_path: &Path) -> Result<AssetRecord, KrefError> {
        let ident = parse_asset_ident(asset)?;
        let record = self.load_asset(&ident)?;

        let metadata = fs::metadata(new_path).map_err(|_| {
            KrefError::missing_file(format!(
                "relink target does not exist: {}",
                new_path.display()
            ))
        })?;
        let new_kind = if metadata.is_file() {
            EntryKind::File
        } else if metadata.is_dir() {
            EntryKind::Directory
        } else {
            return Err(KrefError::invalid(
                "relink target must be a regular file or directory",
            ));
        };
        if new_kind != record.entry_kind {
            return Err(KrefError::invalid(
                "relink target kind does not match registered asset kind",
            ));
        }

        let canonical_target = canonicalize_clean(new_path).map_err(|e| {
            KrefError::missing_file(format!("failed to canonicalize relink target: {e}"))
        })?;
        let (new_root, new_rel) = self.map_path_to_root(&canonical_target)?;

        if record.entry_kind == EntryKind::File {
            let (sha256, size) = compute_file_sha256(&canonical_target)?;
            if let Some(ref expected) = record.sha256
                && *expected != sha256
            {
                return Err(KrefError::invalid(
                    "relink target SHA-256 does not match recorded asset content",
                ));
            }
            let size_db = i64::try_from(size)
                .map_err(|_| KrefError::invalid("file size exceeds SQLite integer range"))?;
            let mtime_ns = extract_mtime_ns(&metadata);
            self.conn
                .execute(
                    "UPDATE assets
                     SET root_name = ?1, relative_path = ?2, size_bytes = ?3, mtime_ns = ?4, sha256 = ?5
                     WHERE asset_id = ?6",
                    params![new_root, new_rel, size_db, mtime_ns, sha256, record.asset_id],
                )
                .map_err(|e| KrefError::invalid(format!("failed to update asset location: {e}")))?;
        } else {
            self.conn
                .execute(
                    "UPDATE assets SET root_name = ?1, relative_path = ?2 WHERE asset_id = ?3",
                    params![new_root, new_rel, record.asset_id],
                )
                .map_err(|e| KrefError::invalid(format!("failed to update asset location: {e}")))?;
        }

        self.load_asset(&record.asset_id)
    }

    /// Scan the asset's registered storage root for a moved file by full
    /// SHA-256 match.
    ///
    /// Size equality is used only as a pre-filter; only a unique full SHA-256
    /// match updates the location. If multiple files in the root match the
    /// SHA-256, `AmbiguousRelocation` (exit code 23) is returned and the
    /// stored location is left unchanged.
    ///
    /// # Errors
    ///
    /// Returns `UnknownAsset`, `UnmappedRoot`, `MissingFile`, or
    /// `AmbiguousRelocation`.
    pub fn relink_scan(&mut self, asset: &str) -> Result<AssetRecord, KrefError> {
        let ident = parse_asset_ident(asset)?;
        let record = self.load_asset(&ident)?;
        if record.entry_kind != EntryKind::File {
            return Err(KrefError::invalid(
                "hash-based scan relocation only applies to file assets",
            ));
        }

        let root_path = self.resolve_root_dir(&record.root_name)?;
        let (expected_sha, expected_size) = if let (Some(sha), Some(size)) =
            (record.sha256.clone(), record.size_bytes)
        {
            (sha, size)
        } else {
            let current_path = join_relative(&root_path, &record.relative_path);
            if current_path.is_file() {
                let (sha, size) = compute_file_sha256(&current_path)?;
                let size_db = i64::try_from(size)
                    .map_err(|_| KrefError::invalid("file size exceeds SQLite integer range"))?;
                self.conn
                    .execute(
                        "UPDATE assets SET sha256 = ?1, size_bytes = ?2 WHERE asset_id = ?3",
                        params![sha, size_db, record.asset_id],
                    )
                    .map_err(|e| KrefError::invalid(format!("failed to record SHA-256: {e}")))?;
                (sha, size)
            } else {
                return Err(KrefError::missing_file(
                    "asset has no recorded SHA-256 and is missing from its registered path",
                ));
            }
        };

        let mut matches = Vec::new();
        scan_directory_for_hash(
            &root_path,
            &root_path,
            expected_size,
            &expected_sha,
            &mut matches,
        )?;

        match matches.as_slice() {
            [] => Err(KrefError::missing_file(
                "no file matching asset SHA-256 found in storage root",
            )),
            [(new_rel, mtime_ns)] => {
                self.conn
                    .execute(
                        "UPDATE assets SET relative_path = ?1, mtime_ns = ?2 WHERE asset_id = ?3",
                        params![new_rel, mtime_ns, record.asset_id],
                    )
                    .map_err(|e| {
                        KrefError::invalid(format!("failed to update relocated path: {e}"))
                    })?;
                self.load_asset(&record.asset_id)
            }
            _ => Err(KrefError::ambiguous_relocation(format!(
                "found {} identical copies matching SHA-256 in root '{}'",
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
    pub fn resolve(&mut self, reference: &Reference) -> Result<Resolution, KrefError> {
        if reference.revision.is_some() {
            return Err(KrefError::invalid(
                "git revision pinning is not supported for unchanging file assets",
            ));
        }

        let record = self.load_asset(&reference.asset)?;
        let aliases = self.list_aliases(&record.asset_id)?;
        let canonical_root = self.resolve_root_dir(&record.root_name)?;
        let asset_base = join_relative(&canonical_root, &record.relative_path);

        match record.entry_kind {
            EntryKind::File => {
                self.resolve_file_asset(reference, record, aliases, &canonical_root, &asset_base)
            }
            EntryKind::Directory => Self::resolve_directory_asset(
                reference,
                record,
                aliases,
                &canonical_root,
                &asset_base,
            ),
        }
    }

    fn resolve_file_asset(
        &mut self,
        reference: &Reference,
        record: AssetRecord,
        aliases: Vec<String>,
        canonical_root: &Path,
        asset_base: &Path,
    ) -> Result<Resolution, KrefError> {
        if !reference.members.is_empty() {
            return Err(KrefError::invalid(
                "file asset cannot be addressed with folder member segments",
            ));
        }
        let metadata = fs::metadata(asset_base).map_err(|_| {
            KrefError::missing_file(format!(
                "asset file is missing at {}/{}",
                record.root_name, record.relative_path
            ))
        })?;
        if !metadata.is_file() {
            return Err(KrefError::missing_file(
                "expected regular file at asset path",
            ));
        }
        let canonical_file = canonicalize_clean(asset_base)
            .map_err(|_| KrefError::missing_file("failed to canonicalize resolved file path"))?;
        if relative_components_within(&canonical_file, canonical_root).is_none() {
            return Err(KrefError::missing_file(
                "resolved asset escapes its storage root",
            ));
        }

        let (computed_sha, computed_size) = compute_file_sha256(&canonical_file)?;
        if let Some(ref expected_sha) = record.sha256 {
            if *expected_sha != computed_sha {
                return Err(KrefError::missing_file(
                    "file at registered path does not match recorded SHA-256",
                ));
            }
        } else {
            let size_db = i64::try_from(computed_size)
                .map_err(|_| KrefError::invalid("file size exceeds SQLite integer range"))?;
            self.conn
                .execute(
                    "UPDATE assets SET sha256 = ?1, size_bytes = ?2 WHERE asset_id = ?3",
                    params![computed_sha, size_db, record.asset_id],
                )
                .map_err(|e| KrefError::invalid(format!("failed to store lazy SHA-256: {e}")))?;
        }

        Ok(Resolution {
            schema_version: 1,
            canonical_reference: reference.to_string(),
            asset_id: record.asset_id,
            aliases,
            entry_kind: EntryKind::File,
            location: LocationResolution {
                status: "resolved",
                root: record.root_name,
                relative_path: record.relative_path,
                resolved_path: canonical_file.to_string_lossy().into_owned(),
            },
            verification: VerificationResolution {
                state: VerificationState::Verified,
                sha256: Some(computed_sha),
                size_bytes: Some(computed_size),
            },
            policy: record.policy,
            fragment: reference.fragment.clone(),
        })
    }

    fn resolve_directory_asset(
        reference: &Reference,
        record: AssetRecord,
        aliases: Vec<String>,
        canonical_root: &Path,
        asset_base: &Path,
    ) -> Result<Resolution, KrefError> {
        let dir_meta = fs::metadata(asset_base).map_err(|_| {
            KrefError::missing_file(format!(
                "folder asset is missing at {}/{}",
                record.root_name, record.relative_path
            ))
        })?;
        if !dir_meta.is_dir() {
            return Err(KrefError::missing_file(
                "expected directory at folder asset path",
            ));
        }
        let canonical_asset_dir = canonicalize_clean(asset_base)
            .map_err(|_| KrefError::missing_file("failed to canonicalize folder asset path"))?;
        if relative_components_within(&canonical_asset_dir, canonical_root).is_none() {
            return Err(KrefError::missing_file(
                "folder asset escapes its storage root",
            ));
        }

        let mut current_path = canonical_asset_dir.clone();
        let mut resolved_members = Vec::with_capacity(reference.members.len());
        for (index, segment) in reference.members.iter().enumerate() {
            let matched_name = match_member_in_dir(&current_path, segment)?;
            validate_member(&matched_name)?;
            let next_path = current_path.join(&matched_name);
            let canonical_next = canonicalize_clean(&next_path).map_err(|_| {
                KrefError::missing_file(format!("member '{segment}' cannot be resolved"))
            })?;
            if relative_components_within(&canonical_next, &canonical_asset_dir).is_none() {
                return Err(KrefError::missing_file(
                    "member path escapes folder asset boundary",
                ));
            }
            if index + 1 < reference.members.len() && !canonical_next.is_dir() {
                return Err(KrefError::missing_file(format!(
                    "intermediate member '{matched_name}' is not a directory"
                )));
            }
            resolved_members.push(matched_name);
            current_path = canonical_next;
        }

        let canonical_ref = Reference {
            asset: reference.asset.clone(),
            revision: reference.revision.clone(),
            members: resolved_members.clone(),
            fragment: reference.fragment.clone(),
        };
        let full_relative = if resolved_members.is_empty() {
            record.relative_path.clone()
        } else {
            format!("{}/{}", record.relative_path, resolved_members.join("/"))
        };

        let target_meta = fs::metadata(&current_path)
            .map_err(|_| KrefError::missing_file("resolved member target does not exist"))?;
        let (entry_kind, verification) = if target_meta.is_file() {
            let (sha256, size_bytes) = compute_file_sha256(&current_path)?;
            (
                EntryKind::File,
                VerificationResolution {
                    state: VerificationState::Verified,
                    sha256: Some(sha256),
                    size_bytes: Some(size_bytes),
                },
            )
        } else {
            (
                EntryKind::Directory,
                VerificationResolution {
                    state: VerificationState::Directory,
                    sha256: None,
                    size_bytes: None,
                },
            )
        };

        Ok(Resolution {
            schema_version: 1,
            canonical_reference: canonical_ref.to_string(),
            asset_id: record.asset_id,
            aliases,
            entry_kind,
            location: LocationResolution {
                status: "resolved",
                root: record.root_name,
                relative_path: full_relative,
                resolved_path: current_path.to_string_lossy().into_owned(),
            },
            verification,
            policy: record.policy,
            fragment: reference.fragment.clone(),
        })
    }

    /// Look up an asset record by alias or 26-character Crockford Base32 ID.
    ///
    /// # Errors
    ///
    /// Returns `UnknownAsset` if no matching asset exists in the registry.
    pub fn load_asset(&self, asset_or_alias: &str) -> Result<AssetRecord, KrefError> {
        let ident = parse_asset_ident(asset_or_alias)?;
        let asset_id = if is_asset_id(&ident) {
            ident
        } else {
            self.conn
                .query_row(
                    "SELECT asset_id FROM aliases WHERE alias = ?1",
                    params![ident],
                    |row| row.get::<_, String>(0),
                )
                .optional()
                .map_err(|e| KrefError::invalid(format!("failed to query alias: {e}")))?
                .ok_or_else(|| {
                    KrefError::unknown_asset(format!("unknown asset alias '{asset_or_alias}'"))
                })?
        };

        self.conn
            .query_row(
                "SELECT asset_id, entry_kind, root_name, relative_path,
                        size_bytes, mtime_ns, sha256,
                        sensitivity, license, quarantine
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
                    ))
                },
            )
            .optional()
            .map_err(|e| KrefError::invalid(format!("failed to query asset: {e}")))?
            .ok_or_else(|| KrefError::unknown_asset(format!("unknown asset ID '{asset_id}'")))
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
                )| {
                    let size_bytes = size_db
                        .map(u64::try_from)
                        .transpose()
                        .map_err(|_| KrefError::invalid("negative size_bytes in registry"))?;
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
                    })
                },
            )
    }

    fn list_aliases(&self, asset_id: &str) -> Result<Vec<String>, KrefError> {
        let mut stmt = self
            .conn
            .prepare("SELECT alias FROM aliases WHERE asset_id = ?1 AND retired = 0 ORDER BY alias")
            .map_err(|e| KrefError::invalid(format!("failed to prepare alias query: {e}")))?;
        let rows = stmt
            .query_map(params![asset_id], |row| row.get::<_, String>(0))
            .map_err(|e| KrefError::invalid(format!("failed to query aliases: {e}")))?;
        let mut aliases = Vec::new();
        for row in rows {
            aliases.push(row.map_err(|e| KrefError::invalid(format!("alias row error: {e}")))?);
        }
        Ok(aliases)
    }

    fn resolve_root_dir(&self, root_name: &str) -> Result<PathBuf, KrefError> {
        let local_path: String = self
            .conn
            .query_row(
                "SELECT local_path FROM roots WHERE name = ?1",
                params![root_name],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| KrefError::invalid(format!("failed to query root '{root_name}': {e}")))?
            .ok_or_else(|| {
                KrefError::unmapped_root(format!("storage root '{root_name}' is not mapped"))
            })?;

        let path = PathBuf::from(&local_path);
        let meta = fs::metadata(&path).map_err(|_| {
            KrefError::unmapped_root(format!(
                "storage root '{root_name}' directory does not exist at {local_path}"
            ))
        })?;
        if !meta.is_dir() {
            return Err(KrefError::unmapped_root(format!(
                "storage root '{root_name}' is not a directory at {local_path}"
            )));
        }
        canonicalize_clean(&path).map_err(|_| {
            KrefError::unmapped_root(format!(
                "failed to canonicalize storage root '{root_name}' at {local_path}"
            ))
        })
    }

    fn map_path_to_root(&self, canonical_target: &Path) -> Result<(String, String), KrefError> {
        let mut stmt = self
            .conn
            .prepare("SELECT name, local_path FROM roots ORDER BY name")
            .map_err(|e| KrefError::invalid(format!("failed to query roots: {e}")))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| KrefError::invalid(format!("failed to read roots: {e}")))?;

        let mut best_match: Option<(usize, String, String)> = None;
        for row in rows {
            let (name, local_path) =
                row.map_err(|e| KrefError::invalid(format!("root row error: {e}")))?;
            let root_path = PathBuf::from(&local_path);
            let canonical_root = canonicalize_clean(&root_path).unwrap_or(root_path);
            let root_depth = canonical_root.components().count();
            if let Some(rel_parts) = relative_components_within(canonical_target, &canonical_root) {
                if rel_parts.is_empty() {
                    return Err(KrefError::invalid(
                        "cannot register a storage root directory itself as an asset",
                    ));
                }
                let rel_joined = rel_parts.join("/");
                if best_match
                    .as_ref()
                    .is_none_or(|(best_depth, _, _)| root_depth > *best_depth)
                {
                    best_match = Some((root_depth, name, rel_joined));
                }
            }
        }

        best_match.map(|(_, name, rel)| (name, rel)).ok_or_else(|| {
            KrefError::unmapped_root(format!(
                "path '{}' is not inside any registered storage root",
                canonical_target.display()
            ))
        })
    }
}

fn bind_alias_tx(
    tx: &rusqlite::Transaction<'_>,
    asset_id: &str,
    alias: &str,
) -> Result<(), KrefError> {
    let existing: Option<(String, i32)> = tx
        .query_row(
            "SELECT asset_id, retired FROM aliases WHERE alias = ?1",
            params![alias],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| KrefError::invalid(format!("failed to query alias '{alias}': {e}")))?;

    match existing {
        Some((owner_id, 0)) if owner_id == asset_id => Ok(()),
        Some(_) => Err(KrefError::invalid(format!(
            "alias '{alias}' has already been issued and cannot be reassigned"
        ))),
        None => {
            tx.execute(
                "INSERT INTO aliases (alias, asset_id, retired) VALUES (?1, ?2, 0)",
                params![alias, asset_id],
            )
            .map_err(|e| KrefError::invalid(format!("failed to insert alias '{alias}': {e}")))?;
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

fn relative_components_within(target: &Path, root: &Path) -> Option<Vec<String>> {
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

fn join_relative(root: &Path, relative_path: &str) -> PathBuf {
    let mut full = root.to_path_buf();
    for segment in relative_path.split('/') {
        if !segment.is_empty() {
            full.push(segment);
        }
    }
    full
}

fn match_member_in_dir(dir: &Path, requested: &str) -> Result<String, KrefError> {
    let requested_nfc: String = requested.nfc().collect();
    let requested_lower = requested_nfc.to_lowercase();

    let entries = fs::read_dir(dir).map_err(|_| {
        KrefError::missing_file(format!("cannot read directory '{}'", dir.display()))
    })?;

    let mut exact_match: Option<String> = None;
    let mut folded_matches: Vec<String> = Vec::new();

    for entry_res in entries {
        let entry =
            entry_res.map_err(|_| KrefError::missing_file("error reading directory entry"))?;
        let Some(name_str) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let name_nfc: String = name_str.nfc().collect();
        if name_nfc == requested_nfc {
            exact_match = Some(name_str);
            break;
        }
        if cfg!(windows) && name_nfc.to_lowercase() == requested_lower {
            folded_matches.push(name_str);
        }
    }

    if let Some(exact) = exact_match {
        return Ok(exact);
    }
    match folded_matches.as_slice() {
        [single] => Ok(single.clone()),
        [] => Err(KrefError::missing_file(format!(
            "member '{requested}' not found"
        ))),
        _ => Err(KrefError::missing_file(format!(
            "ambiguous case-insensitive member match for '{requested}'"
        ))),
    }
}

fn compute_file_sha256(path: &Path) -> Result<(String, u64), KrefError> {
    let mut file = File::open(path).map_err(|_| {
        KrefError::missing_file(format!("unable to open file '{}'", path.display()))
    })?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 8192];
    let mut total_bytes: u64 = 0;
    loop {
        let count = file.read(&mut buffer).map_err(|e| {
            KrefError::missing_file(format!("error reading '{}': {e}", path.display()))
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

fn extract_mtime_ns(metadata: &fs::Metadata) -> Option<i64> {
    let modified = metadata.modified().ok()?;
    let duration = modified.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(duration.as_nanos()).ok()
}

fn scan_directory_for_hash(
    canonical_root: &Path,
    current_dir: &Path,
    expected_size: u64,
    expected_sha: &str,
    matches: &mut Vec<(String, Option<i64>)>,
) -> Result<(), KrefError> {
    let entries = fs::read_dir(current_dir).map_err(|e| {
        KrefError::missing_file(format!(
            "failed to scan directory '{}': {e}",
            current_dir.display()
        ))
    })?;

    for entry_res in entries {
        let Ok(entry) = entry_res else {
            continue;
        };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        let Ok(canonical_entry) = canonicalize_clean(&path) else {
            continue;
        };
        let Some(rel_parts) = relative_components_within(&canonical_entry, canonical_root) else {
            continue;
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
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if metadata.len() != expected_size {
                continue;
            }
            if let Ok((sha, _)) = compute_file_sha256(&canonical_entry)
                && sha == expected_sha
            {
                matches.push((rel_parts.join("/"), extract_mtime_ns(&metadata)));
            }
        }
    }
    Ok(())
}
