//! Domain types, policy enums, and response payloads for the asset registry.

use std::{
    fmt,
    path::{Path, PathBuf},
};

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use serde::{Deserialize, Serialize};

use crate::reference::{ErrorKind, Fragment, ParseError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentChange {
    pub(crate) asset_id: String,
    pub(crate) path: PathBuf,
    pub(crate) previous_sha256: String,
    pub(crate) observed_sha256: String,
    matched_annotation_page: Option<u32>,
}

impl ContentChange {
    /// The verified local path to display when requesting approval.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Physical page of the unique mark verified in the revision awaiting approval.
    #[must_use]
    pub fn matched_annotation_page(&self) -> Option<u32> {
        self.matched_annotation_page
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpinError {
    pub kind: ErrorKind,
    pub detail: String,
    pub content_change: Option<Box<ContentChange>>,
}

impl RpinError {
    #[must_use]
    pub fn usage(detail: impl Into<String>) -> Self {
        Self::new(ErrorKind::Usage, detail)
    }

    #[must_use]
    pub fn new(kind: ErrorKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
            content_change: None,
        }
    }

    #[must_use]
    pub fn invalid(detail: impl Into<String>) -> Self {
        Self::new(ErrorKind::InvalidReference, detail)
    }

    #[must_use]
    pub fn storage(detail: impl Into<String>) -> Self {
        Self::new(ErrorKind::StorageError, detail)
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

    pub(crate) fn content_changed(
        record: &AssetRecord,
        path: &Path,
        previous: &str,
        observed: &str,
        matched_annotation_page: Option<u32>,
    ) -> Self {
        let mut error = Self::missing_file(format!(
            "The file {:?} has changed since its SHA-256 was recorded. If this edit was intentional, run `rpin revalidate {}` to accept this version for existing unpinned links.",
            record.relative_path, record.asset_id
        ));
        error.content_change = Some(Box::new(ContentChange {
            asset_id: record.asset_id.clone(),
            path: path.to_owned(),
            previous_sha256: previous.to_owned(),
            observed_sha256: observed.to_owned(),
            matched_annotation_page,
        }));
        error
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
        Self::new(error.kind, error.detail)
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

impl FromSql for Sensitivity {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        Self::parse_str(value.as_str()?).map_err(|err| FromSqlError::Other(Box::new(err)))
    }
}

impl ToSql for Sensitivity {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.as_str()))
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

impl FromSql for License {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        Self::parse_str(value.as_str()?).map_err(|err| FromSqlError::Other(Box::new(err)))
    }
}

impl ToSql for License {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.as_str()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    pub sensitivity: Sensitivity,
    pub license: License,
    pub quarantine: bool,
}

impl Policy {
    pub(crate) fn allow_git_pin(self) -> Result<(), RpinError> {
        if self.quarantine {
            return Err(RpinError::policy_denied(
                "Git pins are unavailable for quarantined files. Use an unpinned reference to reveal the file.",
            ));
        }
        Ok(())
    }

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
            _ => Err(RpinError::storage("corrupt entry_kind in registry")),
        }
    }
}

impl FromSql for EntryKind {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        Self::from_db(value.as_str()?).map_err(|err| FromSqlError::Other(Box::new(err)))
    }
}

impl ToSql for EntryKind {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.as_str()))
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

impl AssetRecord {
    pub(crate) fn check_registered_size(&self, observed: u64) -> Result<(), RpinError> {
        if let Some(registered) = self.size_bytes
            && observed != registered
        {
            return Err(RpinError::missing_file(format!(
                "file size changed since registration for {:?} ({registered} to {observed} bytes). If intentional, run `rpin revalidate {}` to accept this version.",
                self.relative_path, self.asset_id
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationState {
    GitBlob,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository_path: Option<PathBuf>,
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

pub(crate) trait SqlResultExt<T> {
    fn sql_err(self, context: impl fmt::Display) -> Result<T, RpinError>;
}

impl<T> SqlResultExt<T> for rusqlite::Result<T> {
    fn sql_err(self, context: impl fmt::Display) -> Result<T, RpinError> {
        self.map_err(|e| RpinError::storage(format!("{context}: {e}")))
    }
}
