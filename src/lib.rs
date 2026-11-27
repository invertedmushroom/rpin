//! `rpin` (Rootpin): stable references to files and fragments of files.
//!
//! Modules:
//! - [`reference`]: dependency-free syntax parsing and canonical formatting.
//! - [`registry`]: machine-local SQLite asset registry and reference resolver.
//! - [`capture`]: transactional capture and history.
//! - [`audit`]: reverse lookup (`of`), read-only `audit`,
//!   relocation `repair`, and explicit `revalidate`.
//! - [`manifest`]: versioned, metadata-only portable manifest export and import.
//! - [`opener`]: safe viewer planning and process launch.
//! - [`protocol`]: per-user Windows `rpin:` protocol and Explorer context-menu
//!   installation.
//! - [`application`]: typed workflows shared by CLI and interactive adapters.

pub mod application;
pub mod audit;
pub mod capture;
mod fs_identity;
pub mod git;
pub mod history;
pub mod manifest;
pub mod metadata;
pub mod opener;
mod pdf;
pub mod protocol;
pub mod reference;
pub mod registry;
mod settings;

use std::path::{Path, PathBuf};
use std::process::Command;

use application::{Application, CaptureSource};
use capture::{CaptureOptions, CaptureOutcome, CaptureRevision};
use opener::{LaunchPlan, execute_launch, plan_launch};
use reference::Fragment;
use registry::{AddOptions, License, Registry, RpinError, Sensitivity};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopiedForm {
    Uri,
    Markdown,
}

impl CopiedForm {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Uri => "uri",
            Self::Markdown => "markdown",
        }
    }

    /// Parse a CLI copy-form value (`uri` or `markdown`).
    ///
    /// # Errors
    ///
    /// Returns `InvalidReference` for any unsupported copy form.
    pub fn parse_str(raw: &str) -> Result<Self, RpinError> {
        match raw {
            "uri" => Ok(Self::Uri),
            "markdown" => Ok(Self::Markdown),
            _ => Err(RpinError::invalid(format!(
                "invalid --copied-form '{raw}'; expected 'uri' or 'markdown'"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CaptureOutputFlags {
    pub markdown: bool,
    pub json: bool,
    pub copy: bool,
    pub copied_form: Option<CopiedForm>,
}

impl CaptureOutputFlags {
    fn validate(self) -> Result<(), RpinError> {
        if self.copy && self.copied_form.is_some() {
            return Err(RpinError::invalid(
                "cannot combine --copy with --copied-form",
            ));
        }
        Ok(())
    }

    #[must_use]
    pub const fn copy_requested(self) -> bool {
        self.copy || self.copied_form.is_some()
    }

    #[must_use]
    pub const fn effective_copied_form(self) -> Option<CopiedForm> {
        if let Some(form) = self.copied_form {
            Some(form)
        } else if self.copy {
            Some(if self.markdown {
                CopiedForm::Markdown
            } else {
                CopiedForm::Uri
            })
        } else {
            None
        }
    }
}

/// Configure a background child [`Command`] so it never creates or flashes a
/// console window on Windows (`CREATE_NO_WINDOW`).
pub fn hide_console_window(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Parse, resolve, and open (or dry-run plan) an `rpin:` reference using the
/// registry at `db_path`.
///
/// # Errors
///
/// Returns a typed [`RpinError`] for parse, resolve, or launch failures.
pub fn open_with_db(
    db_path: &Path,
    raw_reference: &str,
    dry_run: bool,
) -> Result<LaunchPlan, RpinError> {
    let parsed = reference::parse(raw_reference)?;
    let mut registry = Registry::open_existing(db_path)?;
    let resolution = registry.resolve(&parsed)?;
    let plan = plan_launch(&resolution)?;
    if !dry_run {
        execute_launch(&plan)?;
    }
    Ok(plan)
}

/// Parse, resolve, and open an `rpin:` reference using the default registry path.
///
/// # Errors
///
/// Returns a typed [`RpinError`] for parse, resolve, or launch failures.
pub fn open_reference(raw_reference: &str, dry_run: bool) -> Result<LaunchPlan, RpinError> {
    let db_path = Registry::default_db_path()?;
    open_with_db(&db_path, raw_reference, dry_run)
}

/// Execute `capture` against `db_path`, copying the resulting canonical URI or
/// Markdown link to the clipboard when `--copy` is set.
///
/// # Errors
///
/// Returns a typed [`RpinError`] if option parsing, asset capture, or clipboard
/// writing fails.
pub fn capture_with_db(
    db_path: &Path,
    target_path: &Path,
    flags: &[String],
) -> Result<(CaptureOutcome, CaptureOutputFlags), RpinError> {
    capture_with_db_source(db_path, target_path, flags, CaptureSource::Cli)
}

/// Execute `capture` with an explicit adapter source label.
///
/// # Errors
///
/// Returns a typed [`RpinError`] if option parsing, capture, history
/// persistence, or clipboard writing fails.
pub fn capture_with_db_source(
    db_path: &Path,
    target_path: &Path,
    flags: &[String],
    source: CaptureSource,
) -> Result<(CaptureOutcome, CaptureOutputFlags), RpinError> {
    let (options, out_flags) = parse_capture_options(flags)?;
    Application::new(db_path).capture(target_path, &options, out_flags, source)
}

fn next_flag_value<'a>(
    flags: &'a [String],
    index: usize,
    flag_name: &str,
) -> Result<&'a str, RpinError> {
    flags
        .get(index + 1)
        .map(String::as_str)
        .ok_or_else(|| RpinError::usage(format!("missing value after {flag_name}")))
}

fn parse_common_add_flag(
    options: &mut AddOptions,
    flags: &[String],
    index: &mut usize,
) -> Result<bool, RpinError> {
    let flag = flags[*index].as_str();
    match flag {
        "--alias" => {
            options.alias = Some(next_flag_value(flags, *index, flag)?.to_owned());
            *index += 2;
        }
        "--sensitivity" => {
            options.sensitivity = Some(Sensitivity::parse_str(next_flag_value(
                flags, *index, flag,
            )?)?);
            *index += 2;
        }
        "--license" => {
            options.license = Some(License::parse_str(next_flag_value(flags, *index, flag)?)?);
            *index += 2;
        }
        "--quarantine" => {
            options.quarantine = Some(true);
            *index += 1;
        }
        "--title" => {
            options.title = Some(registry::validate_title(next_flag_value(
                flags, *index, flag,
            )?)?);
            *index += 2;
        }
        "--notes" => {
            options.notes = Some(registry::validate_notes(next_flag_value(
                flags, *index, flag,
            )?)?);
            *index += 2;
        }
        "--tag" | "--tags" => {
            let parsed = registry::parse_tag_list(next_flag_value(flags, *index, flag)?)?;
            options.tags.extend(parsed);
            *index += 2;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// Parse `--add` command flags following `rpin add <path>`.
///
/// # Errors
///
/// Returns `Usage` for unknown options or missing arguments and a domain error for invalid values.
pub fn parse_add_options(flags: &[String]) -> Result<AddOptions, RpinError> {
    let mut options = AddOptions::default();
    let mut index = 0;
    while index < flags.len() {
        if !parse_common_add_flag(&mut options, flags, &mut index)? {
            let other = &flags[index];
            return Err(RpinError::usage(format!(
                "unrecognized option for rpin add: '{other}'"
            )));
        }
    }
    Ok(options)
}

/// Parse command flags following `rpin capture <path>`.
///
/// # Errors
///
/// Returns `Usage` for unknown options or missing arguments. Conflicts and
/// malformed selectors return their domain errors.
pub fn parse_capture_options(
    flags: &[String],
) -> Result<(CaptureOptions, CaptureOutputFlags), RpinError> {
    let mut options = CaptureOptions::default();
    let mut out_flags = CaptureOutputFlags::default();
    let mut index = 0;
    while index < flags.len() {
        if parse_common_add_flag(&mut options.add, flags, &mut index)? {
            continue;
        }
        let flag = flags[index].as_str();
        match flag {
            "--folder-member" => {
                options.folder_member = true;
                index += 1;
            }
            "--pin-git" => {
                if options.revision.is_some() {
                    return Err(RpinError::invalid("cannot combine --pin-git and --rev"));
                }
                options.revision = Some(CaptureRevision::Head);
                index += 1;
            }
            "--rev" => {
                if options.revision.is_some() {
                    return Err(RpinError::invalid("cannot specify multiple git revisions"));
                }
                let value = next_flag_value(flags, index, flag)?.to_owned();
                options.revision = Some(CaptureRevision::Commit(value));
                index += 2;
            }
            "--page" => {
                let value = next_flag_value(flags, index, flag)?;
                set_capture_fragment(&mut options.fragment, &format!("page={value}"))?;
                index += 2;
            }
            "--annotation" => {
                let value = next_flag_value(flags, index, flag)?;
                set_capture_fragment(&mut options.fragment, &format!("annot={value}"))?;
                index += 2;
            }
            "--lines" => {
                let selector = normalize_lines_arg(next_flag_value(flags, index, flag)?);
                set_capture_fragment(&mut options.fragment, &selector)?;
                index += 2;
            }
            "--time" => {
                let value = next_flag_value(flags, index, flag)?;
                set_capture_fragment(&mut options.fragment, &format!("t={value}"))?;
                index += 2;
            }
            "--xywh" => {
                let value = next_flag_value(flags, index, flag)?;
                set_capture_fragment(&mut options.fragment, &format!("xywh={value}"))?;
                index += 2;
            }
            "--confirm-changes" => {
                options.confirm_changes = true;
                index += 1;
            }
            "--markdown" => {
                out_flags.markdown = true;
                index += 1;
            }
            "--json" => {
                out_flags.json = true;
                index += 1;
            }
            "--copy" => {
                out_flags.copy = true;
                index += 1;
            }
            "--copied-form" => {
                if out_flags.copied_form.is_some() {
                    return Err(RpinError::invalid(
                        "cannot specify --copied-form multiple times",
                    ));
                }
                let value = next_flag_value(flags, index, flag)?;
                out_flags.copied_form = Some(CopiedForm::parse_str(value)?);
                index += 2;
            }
            other => {
                return Err(RpinError::usage(format!(
                    "unrecognized option for rpin capture: '{other}'"
                )));
            }
        }
    }
    out_flags.validate()?;
    Ok((options, out_flags))
}

fn normalize_lines_arg(raw: &str) -> String {
    if let Some((start, end)) = raw.split_once('-') {
        let s = start.strip_prefix('L').unwrap_or(start);
        let e = end.strip_prefix('L').unwrap_or(end);
        format!("L{s}-L{e}")
    } else {
        let s = raw.strip_prefix('L').unwrap_or(raw);
        format!("L{s}")
    }
}

fn set_capture_fragment(slot: &mut Option<Fragment>, selector: &str) -> Result<(), RpinError> {
    if slot.is_some() {
        return Err(RpinError::invalid(
            "only one fragment selector may be specified",
        ));
    }
    let parsed = reference::parse(&format!("rpin:x#{selector}"))?;
    *slot = parsed.fragment;
    Ok(())
}

/// Collect the process arguments after the program name.
///
/// # Errors
///
/// Returns `InvalidReference` when an argument is not valid Unicode. The
/// registry stores names as portable UTF-8 text and cannot address such a file.
pub fn unicode_args() -> Result<Vec<String>, RpinError> {
    std::env::args_os()
        .skip(1)
        .map(|arg| {
            arg.into_string().map_err(|raw| {
                RpinError::invalid(format!(
                    "argument '{}' is not valid Unicode; Rootpin stores file names as UTF-8 text",
                    raw.to_string_lossy()
                ))
            })
        })
        .collect()
}

/// Extract an optional leading `--db <path>` flag from CLI arguments.
///
/// # Errors
///
/// Returns `Usage` if `--db` is present without a path value.
pub fn extract_db_flag(args: &[String]) -> Result<(PathBuf, &[String]), RpinError> {
    if args.first().is_some_and(|arg| arg == "--db") {
        let Some(path_str) = args.get(1) else {
            return Err(RpinError::usage("missing path after --db"));
        };
        Ok((PathBuf::from(path_str), &args[2..]))
    } else {
        Ok((Registry::default_db_path()?, args))
    }
}
