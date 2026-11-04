//! `kref` CLI entry point.

use std::path::Path;
use std::process::ExitCode;

use kref::registry::{KrefError, Registry};
use kref::{
    extract_db_flag, open_with_db, parse_add_options, parse_capture_options, protocol, reference,
};

const USAGE: &str = "usage: kref [--db <path>] (--version | parse <ref> | root add <name> <path> | root list | list | add <path> [--alias <alias>] [--sensitivity <level>] [--license <kind>] [--quarantine] | capture <path> [--alias <alias>] [--page <N> | --lines <L> | --time <T> | --xywh <R>] [--pin-git | --rev <sha>] [--markdown] | alias <asset> <alias> | alias retire <alias> | relink <asset> (<path> | --scan) | resolve <ref> | open [--dry-run] <ref> | install-protocol | uninstall-protocol)";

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

fn print_json<T: serde::Serialize>(value: &T) -> Result<(), KrefError> {
    let json = serde_json::to_string_pretty(value)
        .map_err(|e| KrefError::invalid(format!("failed to serialize JSON: {e}")))?;
    println!("{json}");
    Ok(())
}

fn run(raw_args: &[String]) -> Result<(), CliFailure> {
    let (db_path, args) = extract_db_flag(raw_args)?;
    match args {
        [flag] if flag == "--version" || flag == "-V" => {
            println!("kref {}", env!("CARGO_PKG_VERSION"));
        }
        [cmd, raw] if cmd == "parse" => {
            let reference = reference::parse(raw).map_err(KrefError::from)?;
            println!("{reference}");
        }
        [cmd, sub, name, path] if cmd == "root" && sub == "add" => {
            let mut registry = Registry::open(&db_path)?;
            let canonical = registry.set_root(name, Path::new(path))?;
            println!("{name} -> {}", canonical.display());
        }
        [cmd, sub] if cmd == "root" && sub == "list" => {
            let registry = Registry::open(&db_path)?;
            print_json(&registry.list_roots()?)?;
        }
        [cmd] if cmd == "list" => {
            let registry = Registry::open(&db_path)?;
            print_json(&registry.list_assets()?)?;
        }
        [cmd, path, rest @ ..] if cmd == "add" => {
            let options = parse_add_options(rest)?;
            let mut registry = Registry::open(&db_path)?;
            let record = registry.add_asset(Path::new(path), &options)?;
            println!("kref:{}", record.asset_id);
        }
        [cmd, path, rest @ ..] if cmd == "capture" => {
            let (options, markdown) = parse_capture_options(rest)?;
            let mut registry = Registry::open(&db_path)?;
            let target_path = Path::new(path);
            let captured = registry.capture_reference(target_path, &options)?;
            if markdown {
                let label = target_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&captured.asset);
                println!("[{label}]({captured})");
            } else {
                println!("{captured}");
            }
        }
        [cmd, sub, alias] if cmd == "alias" && (sub == "retire" || sub == "--retire") => {
            let mut registry = Registry::open(&db_path)?;
            println!("kref:{}", registry.retire_alias(alias)?);
        }
        [cmd, asset, alias] if cmd == "alias" => {
            let mut registry = Registry::open(&db_path)?;
            println!("kref:{}", registry.add_alias(asset, alias)?);
        }
        [cmd, asset, target] if cmd == "relink" => {
            let mut registry = Registry::open(&db_path)?;
            let record = if target == "--scan" {
                registry.relink_scan(asset)?
            } else {
                registry.relink(asset, Path::new(target))?
            };
            println!("kref:{}", record.asset_id);
        }
        [cmd, raw] if cmd == "resolve" => {
            let parsed = reference::parse(raw).map_err(KrefError::from)?;
            let mut registry = Registry::open(&db_path)?;
            print_json(&registry.resolve(&parsed)?)?;
        }
        [cmd, raw] if cmd == "open" => {
            open_with_db(&db_path, raw, false)?;
        }
        [cmd, a, b] if cmd == "open" && (a == "--dry-run" || b == "--dry-run") => {
            let raw = if a == "--dry-run" { b } else { a };
            print_json(&open_with_db(&db_path, raw, true)?)?;
        }
        [cmd] if cmd == "install-protocol" => {
            println!("{}", protocol::install_protocol()?);
        }
        [cmd] if cmd == "uninstall-protocol" => {
            protocol::uninstall_protocol()?;
        }
        _ => return Err(CliFailure::Usage),
    }
    Ok(())
}
