//! Safe viewer planning and process launch without shell interpolation.
//!
//! `opener` enforces two core invariants:
//! 1. A quarantined asset never reaches an opening handler; it is only revealed
//!    in the file manager.
//! 2. When a file type has no approved viewer handler, `rpin open` reveals the
//!    file in the file manager rather than delegating to the OS default handler.

use std::env;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Serialize;

use crate::reference::{Fragment, encode_uri_component, time_text};
use crate::registry::{EntryKind, Resolution, RpinError, canonicalize_clean};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum LaunchPlan {
    Viewer {
        handler: &'static str,
        program: PathBuf,
        args: Vec<String>,
    },
    RevealInFileManager {
        program: PathBuf,
        args: Vec<String>,
        target_path: String,
    },
    #[cfg(windows)]
    #[serde(rename = "reveal_in_file_manager")]
    WindowsShellReveal { target_path: String },
}

/// Build a validated `LaunchPlan` for a resolved reference without spawning any
/// process.
///
/// # Errors
///
/// Returns `UnsupportedFragment` (11) if a fragment does not match the media
/// handler, or `HandlerUnavailable` (30) if the required viewer or file manager
/// binary is missing.
pub fn plan_launch(resolution: &Resolution) -> Result<LaunchPlan, RpinError> {
    let resolved_path = &resolution.location.resolved_path;

    // Invariant: A quarantined asset never reaches an opening handler.
    if resolution.policy.quarantine {
        return plan_file_manager_reveal(resolved_path);
    }

    if resolution.entry_kind == EntryKind::File && is_pdf_path(resolved_path) {
        return plan_pdf_launch(resolved_path, resolution.fragment.as_ref());
    }

    if resolution.entry_kind == EntryKind::File && is_text_or_code_path(resolved_path) {
        if let (Some(repo), Some(commit)) = (
            &resolution.verification.repository_path,
            &resolution.verification.revision,
        ) {
            return plan_git_text_launch(repo, resolved_path, commit, resolution.fragment.as_ref());
        }
        return plan_vscode_launch(resolved_path, resolution.fragment.as_ref());
    }

    if resolution.entry_kind == EntryKind::File && is_video_or_audio_path(resolved_path) {
        return plan_media_launch(resolved_path, resolution.fragment.as_ref());
    }

    if resolution.entry_kind == EntryKind::File && is_image_path(resolved_path) {
        return plan_image_launch(resolved_path, resolution.fragment.as_ref());
    }

    if resolution.fragment.is_some() {
        return Err(RpinError::handler_unavailable(
            "no approved handler supports fragments for this file type",
        ));
    }

    plan_file_manager_reveal(resolved_path)
}

fn plan_pdf_launch(
    resolved_path: &str,
    fragment: Option<&Fragment>,
) -> Result<LaunchPlan, RpinError> {
    let page = match fragment {
        None => None,
        Some(Fragment::PdfPage { page }) => Some(*page),
        Some(Fragment::PdfAnnotation { page, fingerprint }) => {
            if let Some(viewer) = annotation_viewer()? {
                return Ok(LaunchPlan::Viewer {
                    handler: "sumatrapdf",
                    program: viewer,
                    args: vec![
                        "-rpin-annotation".into(),
                        format!("v1.{page}.{fingerprint}"),
                        resolved_path.into(),
                    ],
                });
            }
            // Resolution matched the mark on this page, so a viewer that
            // cannot select it still shows it.
            Some(*page)
        }
        Some(_) => {
            return Err(RpinError::unsupported(
                "PDF handler supports #page=N and #annot=<id> fragments",
            ));
        }
    };
    let Some((viewer, program)) = locate_pdf_viewer()? else {
        return match page {
            None => plan_file_manager_reveal(resolved_path),
            Some(_) => Err(RpinError::handler_unavailable(NO_PDF_VIEWER)),
        };
    };
    Ok(LaunchPlan::Viewer {
        handler: viewer.handler,
        program,
        args: viewer.args(page, resolved_path),
    })
}

fn plan_git_text_launch(
    repo: &Path,
    path: &str,
    commit: &str,
    fragment: Option<&Fragment>,
) -> Result<LaunchPlan, RpinError> {
    let query = serde_json::json!({"path": path, "ref": commit}).to_string();
    let uri_path = if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.to_owned()
    };
    let leading_slash = if uri_path.starts_with('/') { "" } else { "/" };
    let encoded_path = uri_path
        .split('/')
        .map(encode_uri_component)
        .collect::<Vec<_>>()
        .join("/");
    let mut args = vec![repo.to_string_lossy().into_owned()];
    let (position, selection) = match fragment {
        Some(Fragment::Lines { start, end }) => {
            args.push("--goto".to_owned());
            (format!(":{start}:1"), format!("#rpin-L{start}-L{end}"))
        }
        None => (String::new(), String::new()),
        _ => {
            return Err(RpinError::unsupported(
                "text/code handler only supports #L line fragments",
            ));
        }
    };
    args.push("--file-uri".to_owned());
    args.push(format!(
        "git:{leading_slash}{encoded_path}{position}?{}{selection}",
        encode_uri_component(&query)
    ));
    Ok(LaunchPlan::Viewer {
        handler: "vscode",
        program: locate_vscode()?,
        args,
    })
}

fn plan_vscode_launch(
    resolved_path: &str,
    fragment: Option<&Fragment>,
) -> Result<LaunchPlan, RpinError> {
    let vscode = locate_vscode()?;
    let args = match fragment {
        None => vec!["--reuse-window".to_owned(), resolved_path.to_owned()],
        Some(Fragment::Lines { start, .. }) => vec![
            "--reuse-window".to_owned(),
            "--goto".to_owned(),
            format!("{resolved_path}:{start}:1"),
        ],
        Some(_) => {
            return Err(RpinError::unsupported(
                "text/code handler only supports #L line fragments",
            ));
        }
    };
    Ok(LaunchPlan::Viewer {
        handler: "vscode",
        program: vscode,
        args,
    })
}

fn plan_media_launch(
    resolved_path: &str,
    fragment: Option<&Fragment>,
) -> Result<LaunchPlan, RpinError> {
    match fragment {
        None => {
            if crate::settings::configured_path("RPIN_MPV")?.is_some() {
                let mpv = locate_mpv()?;
                Ok(LaunchPlan::Viewer {
                    handler: "mpv",
                    program: mpv,
                    args: vec![resolved_path.to_owned()],
                })
            } else if let Ok(mpv) = locate_mpv() {
                Ok(LaunchPlan::Viewer {
                    handler: "mpv",
                    program: mpv,
                    args: vec![resolved_path.to_owned()],
                })
            } else {
                plan_file_manager_reveal(resolved_path)
            }
        }
        Some(Fragment::Time { start_ms, end_ms }) => {
            let mpv = locate_mpv()?;
            let mut args = vec![format!("--start={}", time_text(*start_ms))];
            if let Some(end) = end_ms {
                args.push(format!("--end={}", time_text(*end)));
            } else {
                args.push("--pause".to_owned());
            }
            args.push(resolved_path.to_owned());
            Ok(LaunchPlan::Viewer {
                handler: "mpv",
                program: mpv,
                args,
            })
        }
        Some(_) => Err(RpinError::unsupported(
            "video/audio handler only supports #t= time fragments",
        )),
    }
}

fn plan_image_launch(
    resolved_path: &str,
    fragment: Option<&Fragment>,
) -> Result<LaunchPlan, RpinError> {
    match fragment {
        None => {
            if crate::settings::configured_path("RPIN_IMAGE_VIEWER")?.is_some() {
                let viewer = locate_image_viewer()?;
                Ok(LaunchPlan::Viewer {
                    handler: "image_viewer",
                    program: viewer,
                    args: vec![resolved_path.to_owned()],
                })
            } else {
                plan_file_manager_reveal(resolved_path)
            }
        }
        Some(Fragment::ImageRegion {
            x,
            y,
            width,
            height,
        }) => {
            validate_image_region_fragment(Path::new(resolved_path), *x, *y, *width, *height)?;
            let viewer = locate_image_viewer()?;
            Ok(LaunchPlan::Viewer {
                handler: "image_viewer",
                program: viewer,
                args: vec![
                    format!("--xywh={x},{y},{width},{height}"),
                    resolved_path.to_owned(),
                ],
            })
        }
        Some(_) => Err(RpinError::unsupported(
            "image handler only supports #xywh= region fragments",
        )),
    }
}

/// Execute a validated `LaunchPlan` through the Windows shell or a child process.
///
/// # Errors
///
/// Returns `HandlerUnavailable` (30) if the shell request or process launch fails.
pub fn execute_launch(plan: &LaunchPlan) -> Result<(), RpinError> {
    let (program, args) = match plan {
        #[cfg(windows)]
        LaunchPlan::WindowsShellReveal { target_path } => {
            return windows_file_manager::reveal(target_path).map_err(|e| {
                RpinError::handler_unavailable(format!(
                    "failed to reveal '{target_path}' in Explorer: {e}"
                ))
            });
        }
        LaunchPlan::Viewer { program, args, .. }
        | LaunchPlan::RevealInFileManager { program, args, .. } => (program, args),
    };
    if !program.is_file() {
        return Err(RpinError::handler_unavailable(format!(
            "handler executable does not exist: {}",
            program.display()
        )));
    }
    let mut command = Command::new(program);
    if matches!(
        plan,
        LaunchPlan::Viewer {
            handler: "vscode",
            ..
        }
    ) {
        command.env_remove("ELECTRON_RUN_AS_NODE");
    }
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| {
            RpinError::handler_unavailable(format!(
                "failed to launch handler '{}': {e}",
                program.display()
            ))
        })
}

/// Determine the deterministic IANA media type for a resolved target.
#[must_use]
pub fn detect_mime_type(entry_kind: EntryKind, path: &str) -> &'static str {
    if entry_kind == EntryKind::Directory {
        return "inode/directory";
    }
    let Some(ext) = Path::new(path).extension().and_then(|e| e.to_str()) else {
        return "application/octet-stream";
    };
    match ext.to_ascii_lowercase().as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "flac" => "audio/flac",
        "md" => "text/markdown",
        "json" | "jsonc" => "application/json",
        "toml" => "application/toml",
        "yaml" | "yml" => "application/yaml",
        "xml" => "application/xml",
        "html" | "htm" => "text/html",
        "css" | "scss" => "text/css",
        "csv" => "text/csv",
        "tsv" => "text/tab-separated-values",
        "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" => "text/javascript",
        _ if is_text_or_code_path(path) => "text/plain",
        _ => "application/octet-stream",
    }
}

pub(crate) fn is_pdf_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
}

pub(crate) fn is_video_or_audio_path(path: &str) -> bool {
    let Some(ext) = Path::new(path).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp4" | "m4v" | "mkv" | "webm" | "mov" | "avi" | "mp3" | "wav" | "ogg" | "flac"
    )
}

pub(crate) fn is_image_path(path: &str) -> bool {
    let Some(ext) = Path::new(path).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "tif" | "tiff"
    )
}

pub(crate) fn is_text_or_code_path(path: &str) -> bool {
    let Some(ext) = Path::new(path).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "rs" | "py"
            | "js"
            | "mjs"
            | "cjs"
            | "ts"
            | "tsx"
            | "jsx"
            | "json"
            | "jsonc"
            | "toml"
            | "yaml"
            | "yml"
            | "md"
            | "txt"
            | "csv"
            | "tsv"
            | "log"
            | "ini"
            | "cfg"
            | "conf"
            | "env"
            | "xml"
            | "svg"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "sql"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "ps1"
            | "psm1"
            | "c"
            | "cc"
            | "cpp"
            | "cxx"
            | "h"
            | "hpp"
            | "cs"
            | "go"
            | "java"
            | "kt"
            | "lua"
            | "rb"
            | "php"
            | "pl"
            | "r"
            | "st"
            | "scl"
            | "awl"
            | "il"
            | "ld"
            | "fbd"
            | "plc"
            | "nc"
            | "cnc"
            | "gcode"
            | "mpf"
            | "spf"
            | "min"
            | "sub"
            | "lsd"
    )
}

/// A program configured through the environment or the settings file.
fn configured_executable(variable: &str) -> Result<Option<PathBuf>, RpinError> {
    let Some(setting) = crate::settings::configured_path(variable)? else {
        return Ok(None);
    };
    if setting.path.is_file() {
        return Ok(Some(
            canonicalize_clean(&setting.path).unwrap_or(setting.path),
        ));
    }
    Err(RpinError::handler_unavailable(format!(
        "configured {} was not found at '{}'",
        setting.origin,
        setting.path.display()
    )))
}

fn first_existing_executable(
    candidates: impl IntoIterator<Item = PathBuf>,
    not_found_detail: &str,
) -> Result<PathBuf, RpinError> {
    for candidate in candidates {
        if candidate.is_file() {
            return Ok(canonicalize_clean(&candidate).unwrap_or(candidate));
        }
    }
    Err(RpinError::handler_unavailable(not_found_detail))
}

fn env_dir_candidates(vars: &[&str], suffixes: &[&[&str]]) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    for var in vars {
        if let Some(base) = env::var_os(var)
            && !base.is_empty()
        {
            for segments in suffixes {
                let mut path = PathBuf::from(&base);
                for segment in *segments {
                    path.push(segment);
                }
                candidates.push(path);
            }
        }
    }
    candidates
}

fn push_path_candidates(candidates: &mut Vec<PathBuf>, exe_name: &str, include_parent: bool) {
    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            candidates.push(dir.join(exe_name));
            if include_parent && let Some(parent) = dir.parent() {
                candidates.push(parent.join(exe_name));
            }
        }
    }
}

/// A PDF viewer and the argument it takes for a 1-based physical page.
struct PdfViewer {
    handler: &'static str,
    variable: &'static str,
    /// A flag ending in `=` carries the page in the same argument.
    page_flag: &'static str,
}

static PDF_VIEWERS: [PdfViewer; 4] = [
    PdfViewer {
        handler: "sumatrapdf",
        variable: "RPIN_SUMATRAPDF",
        page_flag: "-page",
    },
    PdfViewer {
        handler: "zathura",
        variable: "RPIN_ZATHURA",
        page_flag: "--page=",
    },
    PdfViewer {
        handler: "okular",
        variable: "RPIN_OKULAR",
        page_flag: "--page",
    },
    PdfViewer {
        handler: "evince",
        variable: "RPIN_EVINCE",
        page_flag: "--page-index=",
    },
];

impl PdfViewer {
    fn args(&self, page: Option<u32>, path: &str) -> Vec<String> {
        let mut args = Vec::new();
        if let Some(page) = page {
            if self.page_flag.ends_with('=') {
                args.push(format!("{}{page}", self.page_flag));
            } else {
                args.extend([self.page_flag.to_owned(), page.to_string()]);
            }
        }
        args.push(path.to_owned());
        args
    }
}

#[cfg(windows)]
const NO_PDF_VIEWER: &str =
    "SumatraPDF executable was not found; install SumatraPDF or set RPIN_SUMATRAPDF";
#[cfg(all(unix, not(target_os = "macos")))]
const NO_PDF_VIEWER: &str = "no PDF viewer was found; install zathura, okular or evince, or set RPIN_ZATHURA, RPIN_OKULAR or RPIN_EVINCE";
#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
const NO_PDF_VIEWER: &str =
    "no PDF viewer is configured; set RPIN_ZATHURA, RPIN_OKULAR, RPIN_EVINCE or RPIN_SUMATRAPDF";

fn locate_pdf_viewer() -> Result<Option<(&'static PdfViewer, PathBuf)>, RpinError> {
    // A configured viewer wins, and a configured path that is missing is an error.
    for viewer in &PDF_VIEWERS {
        if let Some(program) = configured_executable(viewer.variable)? {
            return Ok(Some((viewer, program)));
        }
    }
    if let Ok(program) = locate_sumatrapdf() {
        return Ok(Some((&PDF_VIEWERS[0], program)));
    }
    // The freedesktop viewers are installed under their handler names.
    #[cfg(all(unix, not(target_os = "macos")))]
    for viewer in &PDF_VIEWERS[1..] {
        let mut candidates = Vec::new();
        push_path_candidates(&mut candidates, viewer.handler, false);
        if let Ok(program) = first_existing_executable(candidates, NO_PDF_VIEWER) {
            return Ok(Some((viewer, program)));
        }
    }
    Ok(None)
}

/// Locate the `SumatraPDF` executable.
///
/// If `RPIN_SUMATRAPDF` is set in the environment, only that path is checked.
///
/// # Errors
///
/// Returns `HandlerUnavailable` (30) when `SumatraPDF` cannot be found.
pub fn locate_sumatrapdf() -> Result<PathBuf, RpinError> {
    if let Some(path) = configured_executable("RPIN_SUMATRAPDF")? {
        return Ok(path);
    }
    if let Ok(Some(viewer)) = annotation_viewer() {
        return Ok(viewer);
    }
    let mut candidates = env_dir_candidates(
        &["LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)"],
        &[&["SumatraPDF", "SumatraPDF.exe"]],
    );
    push_path_candidates(
        &mut candidates,
        if cfg!(windows) {
            "SumatraPDF.exe"
        } else {
            "sumatrapdf"
        },
        false,
    );
    first_existing_executable(
        candidates,
        "SumatraPDF executable was not found; install SumatraPDF or set RPIN_SUMATRAPDF",
    )
}

/// The Rootpin-enabled `SumatraPDF` build, the only viewer that selects a saved mark.
fn annotation_viewer() -> Result<Option<PathBuf>, RpinError> {
    if let Some(path) = configured_executable("RPIN_SUMATRAPDF_ANNOTATIONS")? {
        return Ok(Some(path));
    }
    Ok(env_dir_candidates(
        &["LOCALAPPDATA"],
        &[&["rpin", "SumatraPDF", "SumatraPDF.exe"]],
    )
    .into_iter()
    .find(|candidate| candidate.is_file())
    .map(|candidate| canonicalize_clean(&candidate).unwrap_or(candidate)))
}

/// Locate the `VS Code` (`Code.exe` / `code`) executable.
///
/// If `RPIN_VSCODE` is set in the environment, only that path is checked.
///
/// # Errors
///
/// Returns `HandlerUnavailable` (30) when `VS Code` cannot be found.
pub fn locate_vscode() -> Result<PathBuf, RpinError> {
    if let Some(path) = configured_executable("RPIN_VSCODE")? {
        return Ok(path);
    }
    let mut candidates = env_dir_candidates(
        &["LOCALAPPDATA"],
        &[&["Programs", "Microsoft VS Code", "Code.exe"]],
    );
    candidates.extend(env_dir_candidates(
        &["ProgramFiles", "ProgramFiles(x86)"],
        &[&["Microsoft VS Code", "Code.exe"]],
    ));
    push_path_candidates(
        &mut candidates,
        if cfg!(windows) { "Code.exe" } else { "code" },
        cfg!(windows),
    );
    first_existing_executable(
        candidates,
        "VS Code executable was not found; install VS Code or set RPIN_VSCODE",
    )
}

/// Locate the `mpv` executable for video/audio `#t=` playback.
///
/// If `RPIN_MPV` is set in the environment, only that path is checked.
///
/// # Errors
///
/// Returns `HandlerUnavailable` (30) when `mpv` cannot be found.
pub fn locate_mpv() -> Result<PathBuf, RpinError> {
    if let Some(path) = configured_executable("RPIN_MPV")? {
        return Ok(path);
    }
    let mut candidates = env_dir_candidates(
        &["LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)"],
        &[&["mpv", "mpv.exe"], &["Programs", "mpv", "mpv.exe"]],
    );
    push_path_candidates(
        &mut candidates,
        if cfg!(windows) { "mpv.exe" } else { "mpv" },
        false,
    );
    first_existing_executable(
        candidates,
        "mpv executable was not found; install mpv or set RPIN_MPV",
    )
}

/// Locate the configured image-region viewer (`RPIN_IMAGE_VIEWER`).
///
/// # Errors
///
/// Returns `HandlerUnavailable` (30) when `RPIN_IMAGE_VIEWER` is unset or not found.
pub fn locate_image_viewer() -> Result<PathBuf, RpinError> {
    configured_executable("RPIN_IMAGE_VIEWER")?.ok_or_else(|| {
        RpinError::handler_unavailable("no image-region viewer configured; set RPIN_IMAGE_VIEWER")
    })
}

/// Validate that an `#xywh=x,y,width,height` fragment targets an image-compatible
/// file and does not exceed its oriented pixel bounds when image header
/// metadata is present.
///
/// # Errors
///
/// Returns `UnsupportedFragment` (11) if `path` is a PDF, text/code, or
/// video/audio file, or `InvalidReference` (10) if `x + width` or `y + height`
/// exceeds the image's pixel dimensions.
pub fn validate_image_region_fragment(
    path: &Path,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> Result<(), RpinError> {
    let path_str = path.to_string_lossy();
    if is_pdf_path(&path_str) {
        return Err(RpinError::unsupported(
            "PDF assets support #page=N and #annot=<id> fragments",
        ));
    }
    if is_text_or_code_path(&path_str) {
        return Err(RpinError::unsupported(
            "text/code assets only support #L line fragments",
        ));
    }
    if is_video_or_audio_path(&path_str) {
        return Err(RpinError::unsupported(
            "video/audio assets only support #t= time fragments",
        ));
    }
    let Some((img_w, img_h)) = read_image_dimensions(path) else {
        return Err(RpinError::invalid(
            "image dimensions could not be verified for #xywh region",
        ));
    };
    let right = u64::from(x) + u64::from(width);
    let bottom = u64::from(y) + u64::from(height);
    if right > u64::from(img_w) || bottom > u64::from(img_h) {
        return Err(RpinError::invalid(format!(
            "image region xywh={x},{y},{width},{height} exceeds image dimensions ({img_w}x{img_h})"
        )));
    }
    Ok(())
}

/// Inspect the header of a raster image (PNG, GIF, BMP, or JPEG with EXIF
/// orientation `1..=8`) to determine its display `(width, height)` in pixels.
/// Other raster formats (e.g., WebP, TIFF) are not probed; callers reject
/// fragments whose bounds cannot be proven.
#[must_use]
pub fn read_image_dimensions(path: &Path) -> Option<(u32, u32)> {
    let mut file = File::open(path).ok()?;
    let mut buf = vec![0u8; 65536];
    let n = file.read(&mut buf).ok()?;
    let bytes = &buf[..n];

    if bytes.len() >= 24 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") && &bytes[12..16] == b"IHDR" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return (w > 0 && h > 0).then_some((w, h));
    }
    if bytes.len() >= 10 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        let w = u32::from(u16::from_le_bytes([bytes[6], bytes[7]]));
        let h = u32::from(u16::from_le_bytes([bytes[8], bytes[9]]));
        return (w > 0 && h > 0).then_some((w, h));
    }
    if bytes.len() >= 26 && bytes.starts_with(b"BM") {
        let w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]).unsigned_abs();
        let h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]).unsigned_abs();
        return (w > 0 && h > 0).then_some((w, h));
    }
    if bytes.starts_with(b"\xFF\xD8") {
        return parse_jpeg_dimensions(bytes);
    }
    None
}

fn parse_jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut pos = 2usize;
    let mut orientation = 1u16;
    let mut dims: Option<(u32, u32)> = None;
    while pos + 1 < bytes.len() {
        if bytes[pos] != 0xFF {
            pos += 1;
            continue;
        }
        while pos < bytes.len() && bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let marker = bytes[pos];
        pos += 1;
        if matches!(marker, 0xD8 | 0x01 | 0xD0..=0xD7) {
            continue;
        }
        if matches!(marker, 0xD9 | 0xDA) || pos + 2 > bytes.len() {
            break;
        }
        let seg_len = usize::from(u16::from_be_bytes([bytes[pos], bytes[pos + 1]]));
        if seg_len < 2 || pos + seg_len > bytes.len() {
            break;
        }
        let payload = &bytes[pos + 2..pos + seg_len];
        if marker == 0xE1
            && let Some(exif_orient) = parse_exif_orientation(payload)
        {
            orientation = exif_orient;
        } else if matches!(
            marker,
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
        ) && payload.len() >= 5
        {
            let h = u32::from(u16::from_be_bytes([payload[1], payload[2]]));
            let w = u32::from(u16::from_be_bytes([payload[3], payload[4]]));
            if w > 0 && h > 0 {
                dims = Some((w, h));
                break;
            }
        }
        pos += seg_len;
    }
    let (w, h) = dims?;
    if matches!(orientation, 5..=8) {
        Some((h, w))
    } else {
        Some((w, h))
    }
}

fn parse_exif_orientation(app1: &[u8]) -> Option<u16> {
    let tiff = app1.strip_prefix(b"Exif\0\0")?;
    if tiff.len() < 8 {
        return None;
    }
    let little = match &tiff[0..4] {
        b"II\x2A\x00" => true,
        b"MM\x00\x2A" => false,
        _ => return None,
    };
    let read_u16 = |b: &[u8]| -> u16 {
        if little {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        }
    };
    let read_u32 = |b: &[u8]| -> u32 {
        if little {
            u32::from_le_bytes([b[0], b[1], b[2], b[3]])
        } else {
            u32::from_be_bytes([b[0], b[1], b[2], b[3]])
        }
    };
    let ifd_offset = usize::try_from(read_u32(&tiff[4..8])).ok()?;
    if ifd_offset + 2 > tiff.len() {
        return None;
    }
    let count = usize::from(read_u16(&tiff[ifd_offset..ifd_offset + 2]));
    let entries_start = ifd_offset + 2;
    for i in 0..count {
        let entry_pos = entries_start + i * 12;
        if entry_pos + 12 > tiff.len() {
            break;
        }
        let tag = read_u16(&tiff[entry_pos..entry_pos + 2]);
        if tag == 0x0112 {
            let value = read_u16(&tiff[entry_pos + 8..entry_pos + 10]);
            if (1..=8).contains(&value) {
                return Some(value);
            }
        }
    }
    None
}

fn plan_file_manager_reveal(resolved_path: &str) -> Result<LaunchPlan, RpinError> {
    if let Some(program) = configured_executable("RPIN_FILE_MANAGER")? {
        return Ok(LaunchPlan::RevealInFileManager {
            program,
            args: vec!["--reveal".to_owned(), resolved_path.to_owned()],
            target_path: resolved_path.to_owned(),
        });
    }

    #[cfg(windows)]
    {
        Ok(LaunchPlan::WindowsShellReveal {
            target_path: resolved_path.to_owned(),
        })
    }
    #[cfg(not(windows))]
    {
        if let Some(path_var) = env::var_os("PATH") {
            for dir in env::split_paths(&path_var) {
                let xdg = dir.join("xdg-open");
                if xdg.is_file() {
                    let reveal_dir = Path::new(resolved_path)
                        .parent()
                        .unwrap_or_else(|| Path::new(resolved_path))
                        .to_string_lossy()
                        .into_owned();
                    return Ok(LaunchPlan::RevealInFileManager {
                        program: xdg,
                        args: vec![reveal_dir],
                        target_path: resolved_path.to_owned(),
                    });
                }
            }
        }

        Err(RpinError::handler_unavailable(
            "file manager executable was not found",
        ))
    }
}
