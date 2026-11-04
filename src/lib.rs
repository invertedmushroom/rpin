//! `kref`: stable references to files and fragments of files.
//!
//! Modules:
//! - [`reference`]: dependency-free syntax parsing and canonical formatting.
//! - [`registry`]: machine-local SQLite asset registry and reference resolver.
//! - [`audit`]: capture outcomes, reverse lookup (`of`), read-only `audit`,
//!   relocation `repair`, and explicit `revalidate`.
//! - [`opener`]: safe viewer planning and process launch.
//! - [`protocol`]: per-user Windows `kref:` protocol installation.

pub mod audit;
pub mod opener;
pub mod protocol;
pub mod reference;
pub mod registry;

use std::path::{Path, PathBuf};

use opener::{LaunchPlan, execute_launch, plan_launch};
use reference::Fragment;
use registry::{
    AddOptions, CaptureOptions, CaptureRevision, KrefError, License, Registry, Sensitivity,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CaptureOutputFlags {
    pub markdown: bool,
    pub json: bool,
    pub copy: bool,
}

/// Parse, resolve, and open (or dry-run plan) a `kref:` reference using the
/// registry at `db_path`.
///
/// # Errors
///
/// Returns a typed [`KrefError`] for parse, resolve, or launch failures.
pub fn open_with_db(
    db_path: &Path,
    raw_reference: &str,
    dry_run: bool,
) -> Result<LaunchPlan, KrefError> {
    let parsed = reference::parse(raw_reference)?;
    let mut registry = Registry::open(db_path)?;
    let resolution = registry.resolve(&parsed)?;
    let plan = plan_launch(&resolution)?;
    if !dry_run {
        execute_launch(&plan)?;
    }
    Ok(plan)
}

/// Parse, resolve, and open a `kref:` reference using the default registry path.
///
/// # Errors
///
/// Returns a typed [`KrefError`] for parse, resolve, or launch failures.
pub fn open_reference(raw_reference: &str, dry_run: bool) -> Result<LaunchPlan, KrefError> {
    let db_path = Registry::default_db_path()?;
    open_with_db(&db_path, raw_reference, dry_run)
}

/// Parse `--add` command flags following `kref add <path>`.
///
/// # Errors
///
/// Returns `InvalidReference` on unknown or malformed options.
pub fn parse_add_options(flags: &[String]) -> Result<AddOptions, KrefError> {
    let mut options = AddOptions::default();
    let mut index = 0;
    while index < flags.len() {
        match flags[index].as_str() {
            "--alias" => {
                let value = flags
                    .get(index + 1)
                    .ok_or_else(|| KrefError::invalid("missing value after --alias"))?;
                options.alias = Some(value.clone());
                index += 2;
            }
            "--sensitivity" => {
                let value = flags
                    .get(index + 1)
                    .ok_or_else(|| KrefError::invalid("missing value after --sensitivity"))?;
                options.sensitivity = Some(Sensitivity::parse_str(value)?);
                index += 2;
            }
            "--license" => {
                let value = flags
                    .get(index + 1)
                    .ok_or_else(|| KrefError::invalid("missing value after --license"))?;
                options.license = Some(License::parse_str(value)?);
                index += 2;
            }
            "--quarantine" => {
                options.quarantine = Some(true);
                index += 1;
            }
            other => {
                return Err(KrefError::invalid(format!(
                    "unrecognized option for kref add: '{other}'"
                )));
            }
        }
    }
    Ok(options)
}

/// Parse command flags following `kref capture <path>`.
///
/// # Errors
///
/// Returns `InvalidReference` or `UnsupportedFragment` on unknown, conflicting,
/// or malformed options.
pub fn parse_capture_options(
    flags: &[String],
) -> Result<(CaptureOptions, CaptureOutputFlags), KrefError> {
    let mut options = CaptureOptions::default();
    let mut out_flags = CaptureOutputFlags::default();
    let mut index = 0;
    while index < flags.len() {
        match flags[index].as_str() {
            "--alias" => {
                let value = flags
                    .get(index + 1)
                    .ok_or_else(|| KrefError::invalid("missing value after --alias"))?;
                options.add.alias = Some(value.clone());
                index += 2;
            }
            "--sensitivity" => {
                let value = flags
                    .get(index + 1)
                    .ok_or_else(|| KrefError::invalid("missing value after --sensitivity"))?;
                options.add.sensitivity = Some(Sensitivity::parse_str(value)?);
                index += 2;
            }
            "--license" => {
                let value = flags
                    .get(index + 1)
                    .ok_or_else(|| KrefError::invalid("missing value after --license"))?;
                options.add.license = Some(License::parse_str(value)?);
                index += 2;
            }
            "--quarantine" => {
                options.add.quarantine = Some(true);
                index += 1;
            }
            "--pin-git" => {
                if options.revision.is_some() {
                    return Err(KrefError::invalid("cannot combine --pin-git and --rev"));
                }
                options.revision = Some(CaptureRevision::Head);
                index += 1;
            }
            "--rev" => {
                if options.revision.is_some() {
                    return Err(KrefError::invalid("cannot specify multiple git revisions"));
                }
                let value = flags
                    .get(index + 1)
                    .ok_or_else(|| KrefError::invalid("missing value after --rev"))?;
                options.revision = Some(CaptureRevision::Commit(value.clone()));
                index += 2;
            }
            "--page" => {
                let value = flags
                    .get(index + 1)
                    .ok_or_else(|| KrefError::invalid("missing value after --page"))?;
                set_capture_fragment(&mut options.fragment, &format!("page={value}"))?;
                index += 2;
            }
            "--lines" => {
                let value = flags
                    .get(index + 1)
                    .ok_or_else(|| KrefError::invalid("missing value after --lines"))?;
                let selector = normalize_lines_arg(value);
                set_capture_fragment(&mut options.fragment, &selector)?;
                index += 2;
            }
            "--time" => {
                let value = flags
                    .get(index + 1)
                    .ok_or_else(|| KrefError::invalid("missing value after --time"))?;
                set_capture_fragment(&mut options.fragment, &format!("t={value}"))?;
                index += 2;
            }
            "--xywh" => {
                let value = flags
                    .get(index + 1)
                    .ok_or_else(|| KrefError::invalid("missing value after --xywh"))?;
                set_capture_fragment(&mut options.fragment, &format!("xywh={value}"))?;
                index += 2;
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
            other => {
                return Err(KrefError::invalid(format!(
                    "unrecognized option for kref capture: '{other}'"
                )));
            }
        }
    }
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

fn set_capture_fragment(slot: &mut Option<Fragment>, selector: &str) -> Result<(), KrefError> {
    if slot.is_some() {
        return Err(KrefError::invalid(
            "only one fragment selector may be specified",
        ));
    }
    let parsed = reference::parse(&format!("kref:x#{selector}"))?;
    *slot = parsed.fragment;
    Ok(())
}

/// Extract an optional leading `--db <path>` flag from CLI arguments.
///
/// # Errors
///
/// Returns `InvalidReference` if `--db` is present without a path value.
pub fn extract_db_flag(args: &[String]) -> Result<(PathBuf, &[String]), KrefError> {
    if args.first().is_some_and(|arg| arg == "--db") {
        let Some(path_str) = args.get(1) else {
            return Err(KrefError::invalid("missing path after --db"));
        };
        Ok((PathBuf::from(path_str), &args[2..]))
    } else {
        Ok((Registry::default_db_path()?, args))
    }
}
