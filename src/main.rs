//! `kref` CLI entry point.

use std::path::Path;
use std::process::ExitCode;

use kref::registry::{KrefError, Registry};
use kref::{extract_db_flag, open_with_db, parse_add_options, protocol, reference};

const USAGE: &str = "usage: kref [--db <path>] (--version | parse <ref> | root add <name> <path> | add <path> [--alias <alias>] [--sensitivity <level>] [--license <kind>] [--quarantine] | alias <asset> <alias> | relink <asset> (<path> | --scan) | resolve <ref> | open [--dry-run] <ref> | install-protocol | uninstall-protocol)";

fn main() -> ExitCode {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    if let [flag] = raw_args.as_slice()
        && (flag == "--version" || flag == "-V")
    {
        println!("kref {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    match run(&raw_args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(CliFailure::Usage) => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
        Err(CliFailure::Domain(error)) => {
            eprintln!("{error}");
            ExitCode::from(error.kind.code())
        }
    }
}

enum CliFailure {
    Usage,
    Domain(KrefError),
}

impl From<KrefError> for CliFailure {
    fn from(error: KrefError) -> Self {
        Self::Domain(error)
    }
}

fn run(raw_args: &[String]) -> Result<(), CliFailure> {
    let (db_path, args) = extract_db_flag(raw_args)?;
    match args {
        [flag] if flag == "--version" || flag == "-V" => {
            println!("kref {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        [cmd, raw] if cmd == "parse" => {
            let reference = reference::parse(raw).map_err(KrefError::from)?;
            println!("{reference}");
            Ok(())
        }
        [cmd, sub, name, path] if cmd == "root" && sub == "add" => {
            let mut registry = Registry::open(&db_path)?;
            let canonical = registry.set_root(name, Path::new(path))?;
            println!("{name} -> {}", canonical.display());
            Ok(())
        }
        [cmd, path, rest @ ..] if cmd == "add" => {
            let options = parse_add_options(rest)?;
            let mut registry = Registry::open(&db_path)?;
            let record = registry.add_asset(Path::new(path), &options)?;
            println!("kref:{}", record.asset_id);
            Ok(())
        }
        [cmd, asset, alias] if cmd == "alias" => {
            let mut registry = Registry::open(&db_path)?;
            let canonical_alias = registry.add_alias(asset, alias)?;
            println!("kref:{canonical_alias}");
            Ok(())
        }
        [cmd, asset, target] if cmd == "relink" => {
            let mut registry = Registry::open(&db_path)?;
            let record = if target == "--scan" {
                registry.relink_scan(asset)?
            } else {
                registry.relink(asset, Path::new(target))?
            };
            println!("kref:{}", record.asset_id);
            Ok(())
        }
        [cmd, raw] if cmd == "resolve" => {
            let parsed = reference::parse(raw).map_err(KrefError::from)?;
            let mut registry = Registry::open(&db_path)?;
            let resolution = registry.resolve(&parsed)?;
            let json = serde_json::to_string_pretty(&resolution)
                .map_err(|e| KrefError::invalid(format!("failed to serialize JSON: {e}")))?;
            println!("{json}");
            Ok(())
        }
        [cmd, raw] if cmd == "open" => {
            open_with_db(&db_path, raw, false)?;
            Ok(())
        }
        [cmd, flag, raw] if cmd == "open" && flag == "--dry-run" => {
            let plan = open_with_db(&db_path, raw, true)?;
            let json = serde_json::to_string_pretty(&plan)
                .map_err(|e| KrefError::invalid(format!("failed to serialize launch plan: {e}")))?;
            println!("{json}");
            Ok(())
        }
        [cmd, raw, flag] if cmd == "open" && flag == "--dry-run" => {
            let plan = open_with_db(&db_path, raw, true)?;
            let json = serde_json::to_string_pretty(&plan)
                .map_err(|e| KrefError::invalid(format!("failed to serialize launch plan: {e}")))?;
            println!("{json}");
            Ok(())
        }
        [cmd] if cmd == "install-protocol" => {
            let command_str = protocol::install_protocol()?;
            println!("{command_str}");
            Ok(())
        }
        [cmd] if cmd == "uninstall-protocol" => {
            protocol::uninstall_protocol()?;
            Ok(())
        }
        _ => Err(CliFailure::Usage),
    }
}
