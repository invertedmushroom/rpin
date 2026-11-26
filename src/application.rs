//! Typed application workflows shared by the CLI, GUI, and future interactive
//! adapters.

use std::{
    fs,
    path::{Path, PathBuf},
};
#[cfg(unix)]
use std::{
    io::Write,
    process::{Command, Stdio},
};

use crate::CaptureOutputFlags;
use crate::capture::{CaptureOptions, CaptureOutcome};
use crate::registry::{
    HistoryFilter, Registry, RpinError, StoredCapture, canonicalize_clean, path_is_within,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackRootRequest {
    pub path: PathBuf,
    pub name: String,
    pub tags: Vec<String>,
    pub must_contain: Option<PathBuf>,
}

impl TrackRootRequest {
    #[must_use]
    pub fn draft(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let name = suggested_root_name(&path);
        Self {
            path,
            name,
            tags: Vec::new(),
            must_contain: None,
        }
    }
}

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
        out_flags.validate()?;
        let db_path = std::path::absolute(&self.db_path)
            .map_err(|e| RpinError::storage(format!("failed to locate registry: {e}")))?;
        let mut registry = Registry::open(&db_path)?;
        let (outcome, event_id) = registry.capture(target_path, options, source, out_flags)?;

        if out_flags.copy {
            let copy_text = if out_flags.markdown {
                &outcome.markdown_link
            } else {
                &outcome.canonical_reference
            };
            copy_to_clipboard(copy_text).map_err(|error| {
                let (shell, db_arg) = shell_path_arg(&db_path);
                RpinError::handler_unavailable(format!(
                    "Capture saved as {}. Clipboard copy failed: {}. To retry the copy in {shell}, run: rpin --db {db_arg} history copy {event_id}",
                    outcome.canonical_reference, error.detail
                ))
            })?;
        }
        Ok((outcome, out_flags))
    }

    /// Read recent capture history, newest first.
    ///
    /// # Errors
    ///
    /// Returns a typed error if the filter or registry query is invalid.
    pub fn history(&self, filter: &HistoryFilter) -> Result<Vec<StoredCapture>, RpinError> {
        Registry::open_readonly(&self.db_path)?.list_capture_history(filter)
    }

    /// Copy the saved text of one history event without recapturing the asset.
    ///
    /// # Errors
    ///
    /// Returns an error if the event cannot be read or the clipboard is unavailable.
    pub fn copy_history_event(&self, event_id: i64) -> Result<(), RpinError> {
        let registry = Registry::open_readonly(&self.db_path)?;
        copy_to_clipboard(&registry.history_clipboard_text(event_id)?)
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
        self.track_root_request(&TrackRootRequest {
            path: path.to_path_buf(),
            name: name.to_owned(),
            tags: tags.to_vec(),
            must_contain: None,
        })
    }

    /// Validate and register one complete root-tracking request from any
    /// interactive adapter.
    ///
    /// The draft path and generated name may be presented directly in a
    /// dialog. `must_contain` enforces the invariant used by capture recovery:
    /// the selected folder must contain the file that originally triggered it.
    ///
    /// # Errors
    ///
    /// Returns a typed error when the folder is invalid, the name or tags are
    /// invalid, the name is already bound to another folder, or the selected
    /// folder does not contain `must_contain`.
    pub fn track_root_request(&self, request: &TrackRootRequest) -> Result<PathBuf, RpinError> {
        let mut registry = Registry::open(&self.db_path)?;
        let canonical = canonicalize_clean(&request.path).map_err(|e| {
            RpinError::missing_file(format!(
                "failed to canonicalize tracked folder '{}': {e}",
                request.path.display()
            ))
        })?;
        if !canonical.is_dir() {
            return Err(RpinError::invalid(
                "track-root request requires an existing directory",
            ));
        }
        if let Some(required) = &request.must_contain {
            let canonical_required = canonicalize_clean(required).map_err(|e| {
                RpinError::missing_file(format!(
                    "failed to canonicalize required file '{}': {e}",
                    required.display()
                ))
            })?;
            if !path_is_within(&canonical_required, &canonical) {
                return Err(RpinError::invalid(format!(
                    "Choose a storage folder containing '{}'. The selected folder was '{}'.",
                    canonical_required.display(),
                    canonical.display()
                )));
            }
        }
        registry.track_root_with_tags(request.name.trim(), &canonical, &request.tags)
    }
}

#[must_use]
pub fn suggested_root_name(path: &Path) -> String {
    let source = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("storage-root");
    let mut name = String::new();
    for ch in source.chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            name.push(ch);
        } else if !name.ends_with('-') {
            name.push('-');
        }
    }
    let trimmed = name.trim_matches('-').to_owned();
    let candidate = if trimmed.is_empty() {
        "storage-root".to_owned()
    } else if trimmed
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_lowercase)
    {
        trimmed
    } else {
        format!("root-{trimmed}")
    };
    candidate.chars().take(64).collect()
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

    copy_to_system_clipboard(text)
}

#[cfg(windows)]
fn copy_to_system_clipboard(text: &str) -> Result<(), RpinError> {
    clipboard_win::set_clipboard_string(text).map_err(|e| {
        RpinError::handler_unavailable(format!("failed to write Windows clipboard: {e}"))
    })
}

#[cfg(target_os = "macos")]
fn copy_to_system_clipboard(text: &str) -> Result<(), RpinError> {
    pipe_to_clipboard_command("pbcopy", &[], text).map_err(|err| match err {
        ClipboardCommandError::NotFound => {
            RpinError::handler_unavailable("pbcopy was not found on PATH")
        }
        ClipboardCommandError::Failed(error) => error,
    })
}

#[cfg(all(unix, not(target_os = "macos")))]
fn copy_to_system_clipboard(text: &str) -> Result<(), RpinError> {
    const WAYLAND_ORDER: &[(&str, &[&str])] = &[
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
    ];
    const X11_ORDER: &[(&str, &[&str])] = &[
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
        ("wl-copy", &[]),
    ];

    let candidates = if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) {
        WAYLAND_ORDER
    } else {
        X11_ORDER
    };

    let mut last_error: Option<RpinError> = None;
    for (program, args) in candidates {
        match pipe_to_clipboard_command(program, args, text) {
            Ok(()) => return Ok(()),
            Err(ClipboardCommandError::NotFound) => {}
            Err(ClipboardCommandError::Failed(error)) => last_error = Some(error),
        }
    }

    Err(last_error.unwrap_or_else(|| {
        RpinError::handler_unavailable(
            "no clipboard utility found; install wl-copy, xclip, or xsel (or set RPIN_CLIPBOARD_FILE)",
        )
    }))
}

#[cfg(not(any(windows, unix)))]
fn copy_to_system_clipboard(_text: &str) -> Result<(), RpinError> {
    Err(RpinError::handler_unavailable(
        "clipboard copy is not configured on this platform; set RPIN_CLIPBOARD_FILE",
    ))
}

#[cfg(unix)]
enum ClipboardCommandError {
    NotFound,
    Failed(RpinError),
}

#[cfg(unix)]
fn pipe_to_clipboard_command(
    program: &str,
    args: &[&str],
    text: &str,
) -> Result<(), ClipboardCommandError> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                ClipboardCommandError::NotFound
            } else {
                ClipboardCommandError::Failed(RpinError::handler_unavailable(format!(
                    "failed to launch {program}: {e}"
                )))
            }
        })?;
    if let Some(mut stdin) = child.stdin.take()
        && let Err(e) = stdin.write_all(text.as_bytes())
    {
        drop(stdin);
        let _ = child.wait();
        return Err(ClipboardCommandError::Failed(
            RpinError::handler_unavailable(format!("failed to write to {program}: {e}")),
        ));
    }
    let status = child.wait().map_err(|e| {
        ClipboardCommandError::Failed(RpinError::handler_unavailable(format!(
            "{program} wait failed: {e}"
        )))
    })?;
    if status.success() {
        Ok(())
    } else {
        Err(ClipboardCommandError::Failed(
            RpinError::handler_unavailable(format!("{program} exited with non-zero status")),
        ))
    }
}

fn shell_path_arg(path: &Path) -> (&'static str, String) {
    let raw = path.to_string_lossy();
    #[cfg(windows)]
    {
        // PowerShell treats typographic single quotes as delimiters too.
        let mut quoted = String::from("'");
        for ch in raw.chars() {
            if matches!(ch, '\'' | '‘' | '’' | '‚' | '‛') {
                quoted.push(ch);
            }
            quoted.push(ch);
        }
        quoted.push('\'');
        ("PowerShell", quoted)
    }
    #[cfg(not(windows))]
    {
        ("a POSIX shell", format!("'{}'", raw.replace('\'', "'\\''")))
    }
}
