//! `rpin` CLI entry point.

use std::path::Path;
use std::process::ExitCode;

use rpin::audit::{copy_to_clipboard, format_audit_text};
use rpin::registry::{Registry, RpinError};
use rpin::{
    extract_db_flag, open_with_db, parse_add_options, parse_capture_options, protocol, reference,
};

const USAGE: &str = "usage: rpin [--db <path>] (--version | parse <ref> | root add <name> <path> | root list | list | of <path> | audit [--json] | repair [--dry-run] [<asset>] | revalidate <asset> | add <path> [--alias <alias>] [--sensitivity <level>] [--license <kind>] [--quarantine] | capture <path> [--alias <alias>] [--page <N> | --prompt-page | --lines <L> | --time <T> | --xywh <R>] [--pin-git | --rev <sha>] [--markdown] [--json] [--copy] | alias <asset> <alias> | alias retire <alias> | relink <asset> (<path> | --scan) | resolve <ref> | open [--dry-run] <ref> | install-protocol | uninstall-protocol | install-context-menu | uninstall-context-menu)";

fn main() -> ExitCode {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    if let [flag] = raw_args.as_slice()
        && (flag == "--version" || flag == "-V")
    {
        println!("rpin {}", env!("CARGO_PKG_VERSION"));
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
    Domain(RpinError),
}

impl From<RpinError> for CliFailure {
    fn from(error: RpinError) -> Self {
        Self::Domain(error)
    }
}

fn print_json<T: serde::Serialize>(value: &T) -> Result<(), RpinError> {
    let json = serde_json::to_string_pretty(value)
        .map_err(|e| RpinError::invalid(format!("failed to serialize JSON: {e}")))?;
    println!("{json}");
    Ok(())
}

fn run(raw_args: &[String]) -> Result<(), CliFailure> {
    let (db_path, args) = extract_db_flag(raw_args)?;
    match args {
        [flag] if flag == "--version" || flag == "-V" => {
            println!("rpin {}", env!("CARGO_PKG_VERSION"));
        }
        [cmd, raw] if cmd == "parse" => {
            println!("{}", reference::parse(raw).map_err(RpinError::from)?);
        }
        [cmd, sub, name, path] if cmd == "root" && sub == "add" => {
            let canonical = Registry::open(&db_path)?.set_root(name, Path::new(path))?;
            println!("{name} -> {}", canonical.display());
        }
        [cmd, sub] if cmd == "root" && sub == "list" => {
            print_json(&Registry::open(&db_path)?.list_roots()?)?;
        }
        [cmd] if cmd == "list" => {
            print_json(&Registry::open(&db_path)?.list_assets()?)?;
        }
        [cmd, path] if cmd == "of" => {
            print_json(&Registry::open(&db_path)?.reverse_lookup(Path::new(path))?)?;
        }
        [cmd, rest @ ..] if cmd == "audit" => {
            run_audit(&db_path, rest)?;
        }
        [cmd, rest @ ..] if cmd == "repair" => {
            run_repair(&db_path, rest)?;
        }
        [cmd, asset] if cmd == "revalidate" => {
            let record = Registry::open(&db_path)?.revalidate(asset)?;
            println!("rpin:{}", record.asset_id);
        }
        [cmd, path, rest @ ..] if cmd == "add" => {
            let options = parse_add_options(rest)?;
            let record = Registry::open(&db_path)?.add_asset(Path::new(path), &options)?;
            println!("rpin:{}", record.asset_id);
        }
        [cmd, path, rest @ ..] if cmd == "capture" => {
            run_capture(&db_path, Path::new(path), rest)?;
        }
        [cmd, sub, alias] if cmd == "alias" && (sub == "retire" || sub == "--retire") => {
            println!("rpin:{}", Registry::open(&db_path)?.retire_alias(alias)?);
        }
        [cmd, asset, alias] if cmd == "alias" => {
            println!(
                "rpin:{}",
                Registry::open(&db_path)?.add_alias(asset, alias)?
            );
        }
        [cmd, asset, target] if cmd == "relink" => {
            let mut registry = Registry::open(&db_path)?;
            let record = if target == "--scan" {
                registry.relink_scan(asset)?
            } else {
                registry.relink(asset, Path::new(target))?
            };
            println!("rpin:{}", record.asset_id);
        }
        [cmd, raw] if cmd == "resolve" => {
            let parsed = reference::parse(raw).map_err(RpinError::from)?;
            print_json(&Registry::open(&db_path)?.resolve(&parsed)?)?;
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
        [cmd] if cmd == "install-context-menu" => {
            print_json(&protocol::install_context_menu()?)?;
        }
        [cmd] if cmd == "uninstall-context-menu" => {
            protocol::uninstall_context_menu()?;
        }
        _ => return Err(CliFailure::Usage),
    }
    Ok(())
}

fn run_capture(db_path: &Path, target_path: &Path, rest: &[String]) -> Result<(), RpinError> {
    let (options, out_flags) = parse_capture_options(rest)?;
    let mut registry = Registry::open(db_path)?;
    let outcome = registry.capture_outcome(target_path, &options)?;
    let copy_text = if out_flags.markdown {
        &outcome.markdown_link
    } else {
        &outcome.canonical_reference
    };
    if out_flags.copy {
        copy_to_clipboard(copy_text)?;
    }
    if out_flags.json {
        print_json(&outcome)?;
    } else {
        println!("{copy_text}");
    }
    Ok(())
}

fn run_audit(db_path: &Path, rest: &[String]) -> Result<(), CliFailure> {
    let json = match rest {
        [] => false,
        [flag] if flag == "--json" => true,
        _ => return Err(CliFailure::Usage),
    };
    let report = Registry::open(db_path)?.audit()?;
    if json {
        print_json(&report)?;
    } else {
        print!("{}", format_audit_text(&report));
    }
    Ok(())
}

fn run_repair(db_path: &Path, rest: &[String]) -> Result<(), CliFailure> {
    let (dry_run, target) = match rest {
        [] => (false, None),
        [flag] if flag == "--dry-run" => (true, None),
        [asset] => (false, Some(asset.as_str())),
        [flag, asset] if flag == "--dry-run" => (true, Some(asset.as_str())),
        [asset, flag] if flag == "--dry-run" => (true, Some(asset.as_str())),
        _ => return Err(CliFailure::Usage),
    };
    let report = Registry::open(db_path)?.repair(target, dry_run)?;
    print_json(&report)?;
    Ok(())
}
