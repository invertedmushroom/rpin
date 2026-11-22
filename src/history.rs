//! Durable capture history queries (`rpin history`, `rpin history copy`).

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::reference::Fragment;
use crate::registry::{Registry, RpinError};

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

struct RawCaptureHistoryRow {
    event_id: i64,
    created_at: i64,
    asset_id: String,
    canonical_reference: String,
    markdown_link: String,
    root: String,
    relative_path: String,
    members_json: String,
    fragment_json: Option<String>,
    source: String,
    copy_requested: bool,
    copied_form: Option<String>,
    asset_created: bool,
}

impl RawCaptureHistoryRow {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            event_id: row.get(0)?,
            created_at: row.get(1)?,
            asset_id: row.get(2)?,
            canonical_reference: row.get(3)?,
            markdown_link: row.get(4)?,
            root: row.get(5)?,
            relative_path: row.get(6)?,
            members_json: row.get(7)?,
            fragment_json: row.get(8)?,
            source: row.get(9)?,
            copy_requested: row.get::<_, i32>(10)? != 0,
            copied_form: row.get(11)?,
            asset_created: row.get::<_, i32>(12)? != 0,
        })
    }

    fn into_stored_capture(self) -> Result<StoredCapture, RpinError> {
        let members = serde_json::from_str(&self.members_json)
            .map_err(|_| RpinError::invalid("corrupt capture history members"))?;
        let fragment = self
            .fragment_json
            .map(|raw| serde_json::from_str(&raw))
            .transpose()
            .map_err(|_| RpinError::invalid("corrupt capture history fragment"))?;
        Ok(StoredCapture {
            schema_version: 1,
            event_id: self.event_id,
            created_at: self.created_at,
            asset_id: self.asset_id,
            canonical_reference: self.canonical_reference,
            markdown_link: self.markdown_link,
            root: self.root,
            relative_path: self.relative_path,
            members,
            fragment,
            source: self.source,
            copy_requested: self.copy_requested,
            copied_form: self.copied_form,
            asset_created: self.asset_created,
        })
    }
}

impl Registry {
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
        let rows: Vec<RawCaptureHistoryRow> = if let Some(asset_id) = asset_id {
            let mut stmt = self
                .conn
                .prepare(&format!(
                    "SELECT {columns} FROM capture_history
                     WHERE asset_id = ?1 ORDER BY event_id DESC LIMIT ?2"
                ))
                .map_err(|e| {
                    RpinError::invalid(format!("failed to prepare asset capture history: {e}"))
                })?;
            stmt.query_map(params![asset_id, limit], RawCaptureHistoryRow::from_row)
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
            stmt.query_map(params![limit], RawCaptureHistoryRow::from_row)
                .map_err(|e| RpinError::invalid(format!("failed to query capture history: {e}")))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| RpinError::invalid(format!("capture history row error: {e}")))?
        };

        rows.into_iter()
            .map(RawCaptureHistoryRow::into_stored_capture)
            .collect()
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
}
