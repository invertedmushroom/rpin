//! Typed application workflows shared by the CLI, GUI, and future interactive
//! adapters.

use std::path::{Path, PathBuf};

use crate::CaptureOutputFlags;
use crate::audit::{CaptureOutcome, copy_to_clipboard};
use crate::registry::{
    CaptureOptions, HistoryFilter, Registry, RpinError, StoredCapture, canonicalize_clean,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureSource {
    Cli,
    Windowless,
    Vscode,
    SumatraPdf,
    Explorer,
    Tui,
    Desktop,
}

impl CaptureSource {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Windowless => "windowless",
            Self::Vscode => "vscode",
            Self::SumatraPdf => "sumatrapdf",
            Self::Explorer => "explorer",
            Self::Tui => "tui",
            Self::Desktop => "desktop",
        }
    }

    #[must_use]
    pub fn from_env(default: Self) -> Self {
        let Some(raw) = std::env::var("RPIN_CAPTURE_SOURCE").ok() else {
            return default;
        };
        match raw.as_str() {
            "cli" => Self::Cli,
            "windowless" => Self::Windowless,
            "vscode" => Self::Vscode,
            "sumatrapdf" => Self::SumatraPdf,
            "explorer" => Self::Explorer,
            "tui" => Self::Tui,
            "desktop" => Self::Desktop,
            _ => default,
        }
    }
}

/// Adapter-facing application workflow over one machine-local registry.
pub struct Application {
    db_path: PathBuf,
}

impl Application {
    #[must_use]
    pub fn new(db_path: impl Into<PathBuf>) -> Self {
        Self {
            db_path: db_path.into(),
        }
    }

    /// Capture a reference, persist the durable history event, then copy the
    /// requested representation to the clipboard.
    ///
    /// The history write deliberately precedes the clipboard side effect. A
    /// clipboard failure therefore leaves the successful capture observable.
    ///
    /// # Errors
    ///
    /// Returns a typed error if capture, history persistence, or clipboard
    /// writing fails.
    pub fn capture(
        &self,
        target_path: &Path,
        options: &CaptureOptions,
        out_flags: CaptureOutputFlags,
        source: CaptureSource,
    ) -> Result<(CaptureOutcome, CaptureOutputFlags), RpinError> {
        let mut registry = Registry::open(&self.db_path)?;
        let outcome = registry.capture_outcome(target_path, options)?;
        registry.record_capture_history(&outcome, source, out_flags)?;

        if out_flags.copy {
            let copy_text = if out_flags.markdown {
                &outcome.markdown_link
            } else {
                &outcome.canonical_reference
            };
            copy_to_clipboard(copy_text)?;
        }
        Ok((outcome, out_flags))
    }

    /// Read recent capture history, newest first.
    ///
    /// # Errors
    ///
    /// Returns a typed error if the filter or registry query is invalid.
    pub fn history(&self, filter: &HistoryFilter) -> Result<Vec<StoredCapture>, RpinError> {
        Registry::open(&self.db_path)?.list_capture_history(filter)
    }

    /// Register a root from an interactive adapter without silently remapping an
    /// existing logical root name to another directory.
    ///
    /// # Errors
    ///
    /// Returns a typed error when the path is invalid or the root name already
    /// points to a different directory.
    pub fn track_root(
        &self,
        name: &str,
        path: &Path,
        tags: &[String],
    ) -> Result<PathBuf, RpinError> {
        let mut registry = Registry::open(&self.db_path)?;
        let canonical = canonicalize_clean(path).map_err(|e| {
            RpinError::missing_file(format!(
                "failed to canonicalize tracked folder '{}': {e}",
                path.display()
            ))
        })?;
        registry.track_root_with_tags(name, &canonical, tags)
    }
}
