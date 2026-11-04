//! `kref`: stable references to files and fragments of files.
//!
//! Modules:
//! - [`reference`]: dependency-free syntax parsing and canonical formatting.
//! - [`registry`]: machine-local SQLite asset registry and reference resolver.
//! - [`opener`]: safe viewer planning and process launch.
//! - [`protocol`]: per-user Windows `kref:` protocol installation.

pub mod opener;
pub mod protocol;
pub mod reference;
pub mod registry;

use std::path::{Path, PathBuf};

use opener::{LaunchPlan, execute_launch, plan_launch};
use registry::{AddOptions, KrefError, License, Policy, Registry, Sensitivity};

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
    let mut alias = None;
    let mut policy = Policy::default();
    let mut index = 0;
    while index < flags.len() {
        match flags[index].as_str() {
            "--alias" => {
                let value = flags
                    .get(index + 1)
                    .ok_or_else(|| KrefError::invalid("missing value after --alias"))?;
                alias = Some(value.clone());
                index += 2;
            }
            "--sensitivity" => {
                let value = flags
                    .get(index + 1)
                    .ok_or_else(|| KrefError::invalid("missing value after --sensitivity"))?;
                policy.sensitivity = Sensitivity::parse_str(value)?;
                index += 2;
            }
            "--license" => {
                let value = flags
                    .get(index + 1)
                    .ok_or_else(|| KrefError::invalid("missing value after --license"))?;
                policy.license = License::parse_str(value)?;
                index += 2;
            }
            "--quarantine" => {
                policy.quarantine = true;
                index += 1;
            }
            other => {
                return Err(KrefError::invalid(format!(
                    "unrecognized option for kref add: '{other}'"
                )));
            }
        }
    }
    Ok(AddOptions { alias, policy })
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
