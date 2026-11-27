//! SQLite schema management, storage roots, asset registration, alias
//! lifecycle, and typed row queries.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Row, Transaction, TransactionBehavior, params,
};

use super::fs_util::{
    canonicalize_clean, current_unix_seconds, external_path, extract_mtime_ns,
    relative_components_within, same_filesystem_entry,
};
use super::types::SqlResultExt;
use super::{
    AddOptions, AssetRecord, AssetSummary, EntryKind, ListFilter, Policy, Registry, RootSummary,
    RpinError,
};
use crate::metadata::{
    extract_markdown_frontmatter, merge_tag_lists, normalize_tags, validate_notes, validate_title,
};
use crate::reference::{
    generate_asset_id, is_asset_id, parse_alias, parse_asset_ident, validate_member,
};

struct RawAssetRow {
    asset_id: String,
    entry_kind: EntryKind,
    root_name: String,
    relative_path: String,
    size_bytes: Option<i64>,
    mtime_ns: Option<i64>,
    sha256: Option<String>,
    policy: Policy,
    title: Option<String>,
    notes: Option<String>,
    captured_at: Option<i64>,
}

impl RawAssetRow {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            asset_id: row.get(0)?,
            entry_kind: row.get(1)?,
            root_name: row.get(2)?,
            relative_path: row.get(3)?,
            size_bytes: row.get(4)?,
            mtime_ns: row.get(5)?,
            sha256: row.get(6)?,
            policy: Policy {
                sensitivity: row.get(7)?,
                license: row.get(8)?,
                quarantine: row.get::<_, i32>(9)? != 0,
            },
            title: row.get(10)?,
            notes: row.get(11)?,
            captured_at: row.get(12)?,
        })
    }

    fn into_record(self, tags: Vec<String>) -> Result<AssetRecord, RpinError> {
        let size_bytes = self
            .size_bytes
            .map(u64::try_from)
            .transpose()
            .map_err(|_| RpinError::storage("negative size_bytes in registry"))?;
        let captured_at = self
            .captured_at
            .filter(|v| *v > 0)
            .map(u64::try_from)
            .transpose()
            .map_err(|_| RpinError::storage("negative captured_at in registry"))?;
        Ok(AssetRecord {
            asset_id: self.asset_id,
            entry_kind: self.entry_kind,
            root_name: self.root_name,
            relative_path: self.relative_path,
            size_bytes,
            mtime_ns: self.mtime_ns,
            sha256: self.sha256,
            policy: self.policy,
            title: self.title,
            notes: self.notes,
            tags,
            captured_at,
        })
    }
}

struct NewAsset<'a> {
    entry_kind: EntryKind,
    root_name: &'a str,
    relative_path: &'a str,
    size_bytes: Option<u64>,
    mtime_ns: Option<i64>,
    validated_alias: Option<&'a str>,
    options: &'a AddOptions,
    title: Option<&'a str>,
    notes: Option<&'a str>,
    tags: &'a [String],
}

impl Registry {
    /// Open an existing registry for inspection without initializing its schema.
    ///
    /// # Errors
    ///
    /// Returns `MissingFile` when the registry does not exist, or
    /// `StorageError` when SQLite cannot open it read-only.
    pub fn open_readonly(db_path: &Path) -> Result<Self, RpinError> {
        let registry = Self::open_existing_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        registry
            .conn
            .execute_batch("PRAGMA query_only = ON;")
            .sql_err("failed to configure read-only registry")?;
        Ok(registry)
    }

    /// Open an existing registry for updates without initializing its schema.
    ///
    /// # Errors
    ///
    /// Returns `MissingFile` for an absent registry, or a registry error if SQLite cannot open it.
    pub fn open_existing(db_path: &Path) -> Result<Self, RpinError> {
        Self::open_existing_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_WRITE)
    }

    fn open_existing_with_flags(db_path: &Path, flags: OpenFlags) -> Result<Self, RpinError> {
        let conn = Connection::open_with_flags(db_path, flags).map_err(|e| {
            if e.sqlite_error_code() == Some(rusqlite::ErrorCode::CannotOpen)
                && matches!(db_path.try_exists(), Ok(false))
            {
                RpinError::missing_file(format!(
                    "registry database does not exist at '{}'",
                    db_path.display()
                ))
            } else {
                RpinError::storage(format!(
                    "failed to open registry database '{}': {e}",
                    db_path.display()
                ))
            }
        })?;
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;")
            .sql_err("failed to configure registry connection")?;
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
                RpinError::storage(format!(
                    "failed to create registry directory '{}': {e}",
                    parent.display()
                ))
            })?;
        }
        let conn = Connection::open(db_path).sql_err(format_args!(
            "failed to open registry database '{}'",
            db_path.display()
        ))?;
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
        .sql_err("failed to initialize registry schema")?;
        Ok(Self { conn })
    }

    /// Resolve the machine-local SQLite registry path: `RPIN_DB`, then `db` in
    /// the settings file, then the built-in location.
    ///
    /// # Errors
    ///
    /// Returns an error if the settings file is invalid or no user local-data
    /// directory can be determined.
    pub fn default_db_path() -> Result<PathBuf, RpinError> {
        if let Some(custom) = crate::settings::configured_path("RPIN_DB")? {
            return Ok(custom.path);
        }
        Self::builtin_db_path()
    }

    /// The registry path used when none is configured.
    ///
    /// # Errors
    ///
    /// Returns an error if no user local-data directory can be determined.
    pub fn builtin_db_path() -> Result<PathBuf, RpinError> {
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
        Err(RpinError::storage(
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

    /// Set a named root's location, allowing remapping, and merge default tags.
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
        let canonical = canonical_root_directory(path)?;
        let canonical_str = canonical.to_string_lossy().into_owned();
        let tx = self
            .conn
            .transaction()
            .sql_err("failed to start root transaction")?;
        tx.execute(
            "INSERT INTO roots (name, local_path) VALUES (?1, ?2)
             ON CONFLICT(name) DO UPDATE SET local_path = excluded.local_path",
            params![root_name, canonical_str],
        )
        .sql_err("failed to save storage root")?;
        for tag in &normalized_tags {
            tx.execute(
                "INSERT OR IGNORE INTO root_tags (root_name, tag) VALUES (?1, ?2)",
                params![root_name, tag],
            )
            .sql_err(format_args!("failed to save root tag '{tag}'"))?;
        }
        tx.commit().sql_err("failed to commit storage root")?;
        Ok(canonical)
    }

    /// Register a root or merge tags for the same physical directory.
    ///
    /// # Errors
    ///
    /// Returns `PolicyDenied` when the name is bound to another folder.
    pub fn add_root_with_tags(
        &mut self,
        name: &str,
        path: &Path,
        tags: &[String],
    ) -> Result<PathBuf, RpinError> {
        self.track_root_with_tags(name, &canonical_root_directory(path)?, tags)
    }

    /// Track a validated directory without remapping an existing name.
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
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .sql_err("failed to start root transaction")?;
        let existing: Option<String> = tx
            .query_row(
                "SELECT local_path FROM roots WHERE name = ?1",
                params![root_name],
                |row| row.get(0),
            )
            .optional()
            .sql_err(format_args!("failed to query root '{root_name}'"))?;
        let mapped_path = match existing {
            Some(existing_path) if !same_filesystem_entry(Path::new(&existing_path), canonical) => {
                let existing_path = external_path(existing_path);
                let selected = external_path(canonical_str);
                return Err(RpinError::policy_denied(format!(
                    "root '{root_name}' is mapped to '{existing_path}'. You selected '{selected}'. \
                     Choose another name or use 'rpin root add {root_name} <path> --allow-remap' to redirect existing references."
                )));
            }
            Some(existing_path) => PathBuf::from(existing_path),
            None => {
                tx.execute(
                    "INSERT INTO roots (name, local_path) VALUES (?1, ?2)",
                    params![root_name, canonical_str],
                )
                .sql_err("failed to save storage root")?;
                canonical.to_path_buf()
            }
        };
        for tag in normalized_tags {
            tx.execute(
                "INSERT OR IGNORE INTO root_tags (root_name, tag) VALUES (?1, ?2)",
                params![root_name, tag],
            )
            .sql_err(format_args!("failed to save root tag '{tag}'"))?;
        }
        tx.commit().sql_err("failed to commit tracked root")?;
        Ok(mapped_path)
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
            .sql_err("failed to prepare root list query")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .sql_err("failed to query roots")?;

        let mut roots = Vec::new();
        for row in rows {
            let (root, local_path) = row.sql_err("root row error")?;
            let exists = Path::new(&local_path).is_dir();
            let tags = self.list_root_tags(&root)?;
            roots.push(RootSummary {
                root,
                local_path: external_path(local_path),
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
    /// Returns `InvalidReference` for an invalid filter root or tag, or
    /// `StorageError` if the database query fails.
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
            .sql_err("failed to prepare asset list query")?;
        let ids: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .sql_err("failed to query asset IDs")?
            .collect::<Result<Vec<_>, _>>()
            .sql_err("asset row error")?;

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
    /// is outside all registered roots, `AmbiguousAsset` if multiple registrations
    /// claim the path, or `InvalidReference` if the requested
    /// alias is invalid or already assigned to a different asset.
    pub fn add_asset(
        &mut self,
        path: &Path,
        options: &AddOptions,
    ) -> Result<AssetRecord, RpinError> {
        let tx = self.registration_transaction()?;
        let canonical = canonicalize_clean(path).map_err(|e| {
            RpinError::missing_file(format!(
                "failed to canonicalize asset path '{}': {e}",
                path.display()
            ))
        })?;
        let location = locate_asset_path(&tx, &canonical, PathLookup::Standalone)?;
        let (record, _) = register_asset_tx(&tx, &canonical, &location, options)?;
        tx.commit().sql_err("failed to commit asset")?;
        Ok(record)
    }

    pub(crate) fn registration_transaction(&mut self) -> Result<Transaction<'_>, RpinError> {
        self.conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .sql_err("failed to start registration")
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
            .sql_err("failed to start transaction")?;
        bind_alias_tx(&tx, &record.asset_id, &canonical_alias)?;
        tx.commit().sql_err("failed to commit alias")?;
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
            .sql_err("failed to retire alias")?;
        if changed == 0 {
            return Err(RpinError::unknown_asset(format!(
                "unknown alias '{canonical_alias}'"
            )));
        }
        Ok(canonical_alias)
    }

    /// Look up an asset record by alias or 26-character Crockford Base32 ID.
    ///
    /// # Errors
    ///
    /// Returns `UnknownAsset` if no matching asset exists in the registry.
    pub fn load_asset(&self, asset_or_alias: &str) -> Result<AssetRecord, RpinError> {
        load_asset_conn(&self.conn, asset_or_alias)
    }

    pub(crate) fn store_lazy_fingerprint(
        &self,
        record: &AssetRecord,
        sha: &str,
        size: u64,
    ) -> Result<(), RpinError> {
        record.check_registered_size(size)?;
        let size_db = i64::try_from(size)
            .map_err(|_| RpinError::invalid("file size exceeds SQLite integer range"))?;
        let changed = self
            .conn
            .execute(
                "UPDATE assets SET sha256 = ?1, size_bytes = ?2
             WHERE asset_id = ?3 AND sha256 IS NULL AND (size_bytes IS NULL OR size_bytes = ?2)",
                params![sha, size_db, record.asset_id],
            )
            .sql_err("failed to store lazy SHA-256")?;
        if changed == 0 {
            let current = self.load_asset(&record.asset_id)?;
            if current.sha256.as_deref() != Some(sha) || current.size_bytes != Some(size) {
                return Err(RpinError::missing_file(
                    "file fingerprint changed concurrently",
                ));
            }
        }
        Ok(())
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

    pub(crate) fn list_aliases_split(
        &self,
        asset_id: &str,
    ) -> Result<(Vec<String>, Vec<String>), RpinError> {
        list_aliases_split_conn(&self.conn, asset_id)
    }

    pub(crate) fn resolve_root_dir(&self, root_name: &str) -> Result<PathBuf, RpinError> {
        resolve_root_dir_conn(&self.conn, root_name)
    }

    pub(crate) fn available_root_dir(&self, root_name: &str) -> Result<Option<PathBuf>, RpinError> {
        match self.resolve_root_dir(root_name) {
            Ok(path) => Ok(Some(path)),
            Err(e) if e.kind == crate::reference::ErrorKind::UnmappedRoot => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Check whether a registered storage root contains this canonical path.
    ///
    /// # Errors
    ///
    /// Returns a registry error if the configured roots cannot be read.
    pub fn has_storage_root(&self, canonical_target: &Path) -> Result<bool, RpinError> {
        Ok(!matching_root_locations_conn(&self.conn, canonical_target)?.is_empty())
    }
}

pub(crate) fn register_asset_tx(
    tx: &Transaction<'_>,
    path: &Path,
    location: &AssetPath,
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

    let root_default_tags = list_root_tags_conn(tx, &location.root)?;
    let (fm_title, fm_tags) = if entry_kind == EntryKind::File {
        extract_markdown_frontmatter(path)
    } else {
        (None, Vec::new())
    };
    let all_new_tags = merge_tag_lists(&root_default_tags, &fm_tags, &explicit_tags);

    let size_bytes = (entry_kind == EntryKind::File).then_some(metadata.len());
    let mtime_ns = (entry_kind == EntryKind::File)
        .then(|| extract_mtime_ns(&metadata))
        .flatten();

    let existing_record = location
        .registration
        .as_ref()
        .map(|found| load_asset_conn(tx, &found.asset_id))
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
            &NewAsset {
                entry_kind,
                root_name: &location.root,
                relative_path: &location.relative_path,
                size_bytes,
                mtime_ns,
                validated_alias: validated_alias.as_deref(),
                options,
                title: validated_title.as_deref().or(fm_title.as_deref()),
                notes: validated_notes.as_deref(),
                tags: &all_new_tags,
            },
        )?
    };

    Ok((load_asset_conn(tx, &asset_id)?, created))
}

pub(crate) fn load_policy_tx(tx: &Transaction<'_>, asset_id: &str) -> Result<Policy, RpinError> {
    tx.query_row(
        "SELECT sensitivity, license, quarantine FROM assets WHERE asset_id = ?1",
        params![asset_id],
        |row| {
            Ok(Policy {
                sensitivity: row.get(0)?,
                license: row.get(1)?,
                quarantine: row.get::<_, i64>(2)? != 0,
            })
        },
    )
    .sql_err("failed to reload asset policy")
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
        .sql_err("failed to query alias")?
        .ok_or_else(|| {
            RpinError::unknown_asset(format!("unknown asset alias '{asset_or_alias}'"))
        })?
    };
    find_asset_by_id_conn(conn, &asset_id)?
        .ok_or_else(|| RpinError::unknown_asset(format!("unknown asset ID '{asset_id}'")))
}

pub(crate) fn find_asset_by_id_conn(
    conn: &Connection,
    asset_id: &str,
) -> Result<Option<AssetRecord>, RpinError> {
    let row = conn
        .query_row(
            "SELECT asset_id, entry_kind, root_name, relative_path,
                size_bytes, mtime_ns, sha256,
                sensitivity, license, quarantine,
                title, notes, captured_at
         FROM assets
         WHERE asset_id = ?1",
            params![asset_id],
            RawAssetRow::from_row,
        )
        .optional()
        .sql_err("failed to query asset")?;
    row.map(|row| row.into_record(list_asset_tags_conn(conn, asset_id)?))
        .transpose()
}

fn canonical_root_directory(path: &Path) -> Result<PathBuf, RpinError> {
    let canonical = canonicalize_clean(path).map_err(|e| {
        RpinError::missing_file(format!(
            "failed to access storage root '{}': {e}",
            path.display()
        ))
    })?;
    if !canonical.is_dir() {
        return Err(RpinError::invalid(format!(
            "storage root path is not a directory: {}",
            path.display()
        )));
    }
    Ok(canonical)
}

pub(crate) fn list_root_tags_conn(
    conn: &Connection,
    root_name: &str,
) -> Result<Vec<String>, RpinError> {
    let mut stmt = conn
        .prepare("SELECT tag FROM root_tags WHERE root_name = ?1 ORDER BY tag")
        .sql_err("failed to query root tags")?;
    stmt.query_map(params![root_name], |row| row.get::<_, String>(0))
        .sql_err("failed to read root tags")?
        .collect::<Result<Vec<_>, _>>()
        .sql_err("root tag row error")
}

fn list_asset_tags_conn(conn: &Connection, asset_id: &str) -> Result<Vec<String>, RpinError> {
    let mut stmt = conn
        .prepare("SELECT tag FROM asset_tags WHERE asset_id = ?1 ORDER BY tag")
        .sql_err("failed to query asset tags")?;
    stmt.query_map(params![asset_id], |row| row.get::<_, String>(0))
        .sql_err("failed to read asset tags")?
        .collect::<Result<Vec<_>, _>>()
        .sql_err("asset tag row error")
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
    .sql_err("failed to query existing asset")
}

fn find_enclosing_directory_asset_conn(
    conn: &Connection,
    root_name: &str,
    relative_path: &str,
) -> Result<Option<RegisteredTarget>, RpinError> {
    let mut stmt = conn
        .prepare(
            "SELECT asset_id, relative_path
             FROM assets
             WHERE root_name = ?1 AND entry_kind = 'directory'
             ORDER BY length(relative_path) DESC",
        )
        .sql_err("failed to query directory assets")?;
    let rows = stmt
        .query_map(params![root_name], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .sql_err("failed to iterate directory assets")?;

    for row in rows {
        let (asset_id, dir_rel) = row.sql_err("directory row error")?;
        let prefix = format!("{dir_rel}/");
        if let Some(remainder) = relative_path.strip_prefix(&prefix)
            && !remainder.is_empty()
        {
            let segments: Vec<String> = remainder.split('/').map(str::to_owned).collect();
            if segments.iter().all(|s| validate_member(s).is_ok()) {
                return Ok(Some(RegisteredTarget {
                    asset_id,
                    members: segments,
                }));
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
        .sql_err("failed to prepare alias query")?;
    let rows = stmt
        .query_map(params![asset_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i32>(1)? != 0))
        })
        .sql_err("failed to query aliases")?;
    let mut active = Vec::new();
    let mut retired = Vec::new();
    for row in rows {
        let (alias, is_retired) = row.sql_err("alias row error")?;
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
        .sql_err(format_args!("failed to query root '{root_name}'"))?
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

pub(crate) struct AssetPath {
    pub root: String,
    pub relative_path: String,
    pub registration: Option<RegisteredTarget>,
}

pub(crate) struct RegisteredTarget {
    pub asset_id: String,
    /// Empty for an exact registration.
    pub members: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PathLookup {
    Standalone,
    FolderMember,
    ExactOrMember,
}

pub(crate) fn locate_asset_path(
    conn: &Connection,
    canonical_target: &Path,
    lookup: PathLookup,
) -> Result<AssetPath, RpinError> {
    let matches = matching_root_locations_conn(conn, canonical_target)?;
    let mut owners = Vec::new();
    for (_, root, path) in &matches {
        if let Some(id) = find_asset_by_location_conn(conn, root, path)? {
            owners.push((
                root,
                path,
                RegisteredTarget {
                    asset_id: id,
                    members: Vec::new(),
                },
            ));
        }
    }
    let use_enclosing_folder = match owners.len() {
        0 => lookup != PathLookup::Standalone,
        1 => lookup == PathLookup::FolderMember,
        _ => false,
    };
    if use_enclosing_folder {
        owners.clear();
        for (_, root, path) in &matches {
            if let Some(folder) = find_enclosing_directory_asset_conn(conn, root, path)? {
                owners.push((root, path, folder));
            }
        }
        if let Some(nearest) = owners.iter().map(|(_, _, found)| found.members.len()).min() {
            owners.retain(|(_, _, found)| found.members.len() == nearest);
        }
    }
    if owners.len() > 1 {
        let claims: Vec<_> = owners
            .iter()
            .map(|(root, path, found)| format!("rpin:{} ({root}/{path})", found.asset_id))
            .collect();
        return Err(RpinError::new(
            crate::reference::ErrorKind::AmbiguousAsset,
            format!(
                "'{}' matches multiple registered assets: {}",
                canonical_target.display(),
                claims.join(", ")
            ),
        ));
    }
    if let Some((root, relative_path, registration)) = owners.pop() {
        return Ok(AssetPath {
            root: root.clone(),
            relative_path: relative_path.clone(),
            registration: Some(registration),
        });
    }
    let (root, relative_path) = deepest_root_location(matches, canonical_target)?;
    Ok(AssetPath {
        root,
        relative_path,
        registration: None,
    })
}

fn deepest_root_location(
    matches: Vec<(PathBuf, String, String)>,
    canonical_target: &Path,
) -> Result<(String, String), RpinError> {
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
        .sql_err("failed to query roots")?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .sql_err("failed to read roots")?;

    let mut matches = Vec::new();
    for row in rows {
        let (name, local_path) = row.sql_err("root row error")?;
        let root_path = PathBuf::from(&local_path);
        let canonical_root = canonicalize_clean(&root_path).unwrap_or(root_path);
        if let Some(rel_parts) = relative_components_within(canonical_target, &canonical_root) {
            let matched_prefix: PathBuf = canonical_target
                .components()
                .take(canonical_root.components().count())
                .collect();
            if same_filesystem_entry(&matched_prefix, &canonical_root) {
                matches.push((canonical_root, name, rel_parts.join("/")));
            }
        }
    }

    Ok(matches)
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

fn apply_existing_asset_updates_tx(
    tx: &Transaction<'_>,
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
                requested.sensitivity,
                requested.license,
                i32::from(requested.quarantine),
                existing.asset_id
            ],
        )
        .sql_err("failed to update asset policy")?;
    }
    if let Some(title) = new_title
        && (options.title.is_some() || existing.title.is_none())
    {
        tx.execute(
            "UPDATE assets SET title = ?1 WHERE asset_id = ?2",
            params![title, existing.asset_id],
        )
        .sql_err("failed to update asset title")?;
    }
    if let Some(notes) = new_notes {
        tx.execute(
            "UPDATE assets SET notes = ?1 WHERE asset_id = ?2",
            params![notes, existing.asset_id],
        )
        .sql_err("failed to update asset notes")?;
    }
    for tag in new_tags {
        tx.execute(
            "INSERT OR IGNORE INTO asset_tags (asset_id, tag) VALUES (?1, ?2)",
            params![existing.asset_id, tag],
        )
        .sql_err(format_args!("failed to insert asset tag '{tag}'"))?;
    }
    Ok(())
}

fn insert_new_asset_tx(tx: &Transaction<'_>, new: &NewAsset<'_>) -> Result<String, RpinError> {
    if let Some(alias) = new.validated_alias {
        let owner: Option<String> = tx
            .query_row(
                "SELECT asset_id FROM aliases WHERE alias = ?1",
                params![alias],
                |row| row.get(0),
            )
            .optional()
            .sql_err("failed to check alias")?;
        if owner.is_some() {
            return Err(RpinError::invalid(
                "alias has already been issued to another asset",
            ));
        }
    }
    let new_id = generate_asset_id().map_err(RpinError::invalid)?;
    let size_db = new
        .size_bytes
        .map(i64::try_from)
        .transpose()
        .map_err(|_| RpinError::invalid("file size exceeds SQLite integer range"))?;
    let policy = new.options.resolved_policy(Policy::default());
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
            new.entry_kind,
            new.root_name,
            new.relative_path,
            size_db,
            new.mtime_ns,
            policy.sensitivity,
            policy.license,
            i32::from(policy.quarantine),
            new.title,
            new.notes,
            captured_at,
        ],
    )
    .sql_err("failed to insert asset")?;

    if let Some(alias) = new.validated_alias {
        bind_alias_tx(tx, &new_id, alias)?;
    }
    for tag in new.tags {
        tx.execute(
            "INSERT OR IGNORE INTO asset_tags (asset_id, tag) VALUES (?1, ?2)",
            params![new_id, tag],
        )
        .sql_err(format_args!("failed to insert asset tag '{tag}'"))?;
    }
    Ok(new_id)
}

fn bind_alias_tx(tx: &Transaction<'_>, asset_id: &str, alias: &str) -> Result<(), RpinError> {
    let existing: Option<(String, i32)> = tx
        .query_row(
            "SELECT asset_id, retired FROM aliases WHERE alias = ?1",
            params![alias],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .sql_err(format_args!("failed to query alias '{alias}'"))?;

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
            .sql_err(format_args!("failed to insert alias '{alias}'"))?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reference::ErrorKind;
    use tempfile::TempDir;

    #[test]
    fn track_root_with_tags_rejects_offline_existing_root_collision() {
        let temp = TempDir::new().unwrap();
        let db_path = temp.path().join("rpin.sqlite3");
        let original = temp.path().join("Original");
        let other = temp.path().join("Other");
        fs::create_dir_all(&original).unwrap();
        fs::create_dir_all(&other).unwrap();

        let mut reg = Registry::open(&db_path).unwrap();
        reg.set_root("work", &original).unwrap();
        fs::remove_dir(&original).unwrap();

        let err = reg
            .track_root_with_tags(
                "work",
                &canonicalize_clean(&other).unwrap(),
                &["tag".to_owned()],
            )
            .unwrap_err();
        assert_eq!(err.kind, ErrorKind::PolicyDenied);
    }
}
