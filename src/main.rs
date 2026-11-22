//! `rpin` CLI entry point.

mod cli_help;

use std::fs;
use std::path::Path;
use std::process::ExitCode;

use rpin::application::{Application, CaptureSource};
use rpin::audit::{MetaUpdate, PolicyUpdate, format_audit_text};
use rpin::manifest::{ImportOptions, parse_manifest_json, parse_root_mapping, write_manifest_file};
use rpin::registry::{
    BatchResolveEntry, HistoryFilter, License, ListFilter, Registry, RpinError, Sensitivity,
    parse_tag_list, validate_notes, validate_title,
};
use rpin::{
    capture_with_db_source, extract_db_flag, open_with_db, parse_add_options, protocol, reference,
};

fn main() -> ExitCode {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = handle_early_meta_flags(&raw_args) {
        return code;
    }

    match run(&raw_args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(CliFailure::Usage) => {
            eprintln!("{}", cli_help::SHORT_USAGE);
            ExitCode::from(2)
        }
        Err(CliFailure::Domain(error)) => {
            eprintln!("{error}");
            ExitCode::from(error.kind.code())
        }
        Err(CliFailure::BatchExit(code)) => ExitCode::from(code),
    }
}

fn handle_early_meta_flags(args: &[String]) -> Option<ExitCode> {
    let effective = match args {
        [flag, _, rest @ ..] if flag == "--db" => rest,
        other => other,
    };
    if let [flag] = effective
        && (flag == "--version" || flag == "-V")
    {
        println!("rpin {}", env!("CARGO_PKG_VERSION"));
        return Some(ExitCode::SUCCESS);
    }
    match maybe_handle_help(effective) {
        Some(Ok(())) => Some(ExitCode::SUCCESS),
        Some(Err(())) => {
            eprintln!("{}", cli_help::SHORT_USAGE);
            Some(ExitCode::from(2))
        }
        None => None,
    }
}

fn maybe_handle_help(args: &[String]) -> Option<Result<(), ()>> {
    let text = match args {
        [flag] if cli_help::is_help_flag(flag) || flag == "help" => Some(cli_help::MAIN_HELP),
        [cmd, topic] if cmd == "help" => cli_help::command_help(topic, None),
        [cmd, topic, sub] if cmd == "help" => cli_help::command_help(topic, Some(sub)),
        [cmd, flag] if !cmd.starts_with('-') && cli_help::is_help_flag(flag) => {
            cli_help::command_help(cmd, None)
        }
        [cmd, sub, flag] if !cmd.starts_with('-') && cli_help::is_help_flag(flag) => {
            cli_help::command_help(cmd, Some(sub))
        }
        _ => return None,
    };
    Some(text.map_or(Err(()), |body| {
        println!("{body}");
        Ok(())
    }))
}

enum CliFailure {
    Usage,
    Domain(RpinError),
    BatchExit(u8),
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
        [cmd, sub, name, path, rest @ ..] if cmd == "root" && sub == "add" => {
            run_root_add(&db_path, name, Path::new(path), rest)?;
        }
        [cmd, sub] if cmd == "root" && sub == "list" => {
            print_json(&Registry::open(&db_path)?.list_roots()?)?;
        }
        [cmd, rest @ ..] if cmd == "list" => run_list(&db_path, rest)?,
        [cmd, rest @ ..] if cmd == "history" => run_history(&db_path, rest)?,
        [cmd, path] if cmd == "of" => {
            print_json(&Registry::open(&db_path)?.reverse_lookup(Path::new(path))?)?;
        }

        [cmd, rest @ ..] if cmd == "audit" => run_audit(&db_path, rest)?,
        [cmd, rest @ ..] if cmd == "repair" => run_repair(&db_path, rest)?,
        [cmd, rest @ ..] if cmd == "revalidate" => run_revalidate(&db_path, rest)?,
        [cmd, rest @ ..] if cmd == "policy" => run_policy(&db_path, rest)?,
        [cmd, rest @ ..] if cmd == "meta" => run_meta(&db_path, rest)?,
        [cmd, rest @ ..] if cmd == "export" => run_export(&db_path, rest)?,
        [cmd, rest @ ..] if cmd == "import" => run_import(&db_path, rest)?,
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
        [cmd, asset, target] if cmd == "relink" => run_relink(&db_path, asset, target)?,
        [cmd, rest @ ..] if cmd == "resolve" => run_resolve(&db_path, rest)?,
        [cmd, raw] if cmd == "open" => {
            open_with_db(&db_path, raw, false)?;
        }
        [cmd, a, b] if cmd == "open" && (a == "--dry-run" || b == "--dry-run") => {
            let raw = if a == "--dry-run" { b } else { a };
            print_json(&open_with_db(&db_path, raw, true)?)?;
        }
        [cmd] if cmd == "install-protocol" => println!("{}", protocol::install_protocol()?),
        [cmd] if cmd == "uninstall-protocol" => protocol::uninstall_protocol()?,
        [cmd] if cmd == "install-context-menu" => print_json(&protocol::install_context_menu()?)?,
        [cmd] if cmd == "uninstall-context-menu" => protocol::uninstall_context_menu()?,
        _ => return Err(CliFailure::Usage),
    }
    Ok(())
}

fn run_history(db_path: &Path, rest: &[String]) -> Result<(), CliFailure> {
    if let [cmd, id] = rest
        && cmd == "copy"
    {
        let event_id = id.parse::<i64>().map_err(|_| CliFailure::Usage)?;
        if event_id <= 0 {
            return Err(CliFailure::Usage);
        }
        Application::new(db_path).copy_history_event(event_id)?;
        return Ok(());
    }
    let mut filter = HistoryFilter {
        limit: 50,
        asset: None,
    };
    let mut index = 0;
    while index < rest.len() {
        match rest[index].as_str() {
            "--limit" => {
                let Some(value) = rest.get(index + 1) else {
                    return Err(CliFailure::Usage);
                };
                filter.limit = value.parse().map_err(|_| CliFailure::Usage)?;
                index += 2;
            }
            "--asset" => {
                let Some(value) = rest.get(index + 1) else {
                    return Err(CliFailure::Usage);
                };
                filter.asset = Some(value.clone());
                index += 2;
            }
            "--json" => index += 1,
            _ => return Err(CliFailure::Usage),
        }
    }
    print_json(&Application::new(db_path).history(&filter)?)?;
    Ok(())
}

fn run_relink(db_path: &Path, asset: &str, target: &str) -> Result<(), RpinError> {
    let mut registry = Registry::open(db_path)?;
    let record = if target == "--scan" {
        registry.relink_scan(asset)?
    } else {
        registry.relink(asset, Path::new(target))?
    };
    println!("rpin:{}", record.asset_id);
    Ok(())
}

fn run_root_add(
    db_path: &Path,
    name: &str,
    path: &Path,
    rest: &[String],
) -> Result<(), CliFailure> {
    let mut tags = Vec::new();
    let mut index = 0;
    while index < rest.len() {
        match rest[index].as_str() {
            "--tag" | "--tags" => {
                let Some(val) = rest.get(index + 1) else {
                    return Err(CliFailure::Usage);
                };
                tags.extend(parse_tag_list(val)?);
                index += 2;
            }
            _ => return Err(CliFailure::Usage),
        }
    }
    let canonical = Registry::open(db_path)?.set_root_with_tags(name, path, &tags)?;
    println!("{name} -> {}", canonical.display());
    Ok(())
}

fn run_list(db_path: &Path, rest: &[String]) -> Result<(), CliFailure> {
    let mut filter = ListFilter::default();
    let mut index = 0;
    while index < rest.len() {
        match rest[index].as_str() {
            "--root" => {
                let Some(val) = rest.get(index + 1) else {
                    return Err(CliFailure::Usage);
                };
                filter.root = Some(val.clone());
                index += 2;
            }
            "--tag" | "--tags" => {
                let Some(val) = rest.get(index + 1) else {
                    return Err(CliFailure::Usage);
                };
                filter.tags.extend(parse_tag_list(val)?);
                index += 2;
            }
            "--query" | "-q" => {
                let Some(val) = rest.get(index + 1) else {
                    return Err(CliFailure::Usage);
                };
                filter.query = Some(val.clone());
                index += 2;
            }
            _ => return Err(CliFailure::Usage),
        }
    }
    print_json(&Registry::open(db_path)?.list_assets_filtered(&filter)?)?;
    Ok(())
}

fn run_meta(db_path: &Path, rest: &[String]) -> Result<(), CliFailure> {
    let mut update = MetaUpdate::default();
    let mut json = false;
    let mut target: Option<&str> = None;
    let mut index = 0;
    while index < rest.len() {
        match rest[index].as_str() {
            "--title" => {
                let Some(val) = rest.get(index + 1) else {
                    return Err(CliFailure::Usage);
                };
                update.title = Some(Some(validate_title(val)?));
                index += 2;
            }
            "--clear-title" => {
                update.title = Some(None);
                index += 1;
            }
            "--notes" => {
                let Some(val) = rest.get(index + 1) else {
                    return Err(CliFailure::Usage);
                };
                update.notes = Some(Some(validate_notes(val)?));
                index += 2;
            }
            "--clear-notes" => {
                update.notes = Some(None);
                index += 1;
            }
            "--tag" | "--tags" => {
                let Some(val) = rest.get(index + 1) else {
                    return Err(CliFailure::Usage);
                };
                update.add_tags.extend(parse_tag_list(val)?);
                index += 2;
            }
            "--untag" => {
                let Some(val) = rest.get(index + 1) else {
                    return Err(CliFailure::Usage);
                };
                update.remove_tags.extend(parse_tag_list(val)?);
                index += 2;
            }
            "--json" => {
                json = true;
                index += 1;
            }
            other if !other.starts_with('-') && target.is_none() => {
                target = Some(other);
                index += 1;
            }
            _ => return Err(CliFailure::Usage),
        }
    }
    let Some(asset) = target else {
        return Err(CliFailure::Usage);
    };
    if !update.has_any() {
        return Err(CliFailure::Usage);
    }
    let outcome = Registry::open(db_path)?.update_metadata(asset, &update)?;
    if json {
        print_json(&outcome)?;
    } else {
        println!("rpin:{}", outcome.asset_id);
    }
    Ok(())
}

fn run_capture(db_path: &Path, target_path: &Path, rest: &[String]) -> Result<(), RpinError> {
    let source = CaptureSource::from_env(CaptureSource::Cli);
    let (outcome, out_flags) = capture_with_db_source(db_path, target_path, rest, source)?;
    if out_flags.json {
        print_json(&outcome)?;
    } else if out_flags.markdown {
        println!("{}", outcome.markdown_link);
    } else {
        println!("{}", outcome.canonical_reference);
    }
    Ok(())
}

fn run_resolve(db_path: &Path, rest: &[String]) -> Result<(), CliFailure> {
    let mut batch = false;
    let mut refs = Vec::new();
    for arg in rest {
        match arg.as_str() {
            "--json" => {}
            "--batch" => batch = true,
            other if !other.starts_with('-') => refs.push(other.to_owned()),
            _ => return Err(CliFailure::Usage),
        }
    }
    if refs.is_empty() {
        return Err(CliFailure::Usage);
    }
    let mut registry = Registry::open(db_path)?;
    if !batch && refs.len() == 1 {
        let parsed = reference::parse(&refs[0]).map_err(RpinError::from)?;
        print_json(&registry.resolve(&parsed)?)?;
        return Ok(());
    }
    let report = registry.resolve_batch(&refs);
    print_json(&report)?;
    if let Some(code) = report.results.iter().find_map(|entry| match entry {
        BatchResolveEntry::Error { error, .. } => Some(error.code),
        BatchResolveEntry::Ok { .. } => None,
    }) {
        return Err(CliFailure::BatchExit(code));
    }
    Ok(())
}

fn run_audit(db_path: &Path, rest: &[String]) -> Result<(), CliFailure> {
    let json = match rest {
        [] => false,
        [flag] if flag == "--json" => true,
        _ => return Err(CliFailure::Usage),
    };
    let report = Registry::open_readonly(db_path)?.audit()?;
    if json {
        print_json(&report)?;
    } else {
        print!("{}", format_audit_text(&report));
    }
    Ok(())
}

fn run_repair(db_path: &Path, rest: &[String]) -> Result<(), CliFailure> {
    let mut dry_run = false;
    let mut text = false;
    let mut target = None;
    for arg in rest {
        match arg.as_str() {
            "--dry-run" if !dry_run => dry_run = true,
            "--text" if !text => text = true,
            asset if !asset.starts_with('-') && target.is_none() => target = Some(asset),
            _ => return Err(CliFailure::Usage),
        }
    }
    let report = Registry::open(db_path)?.repair(target, dry_run)?;
    if text {
        let heading = if dry_run {
            "Repair preview"
        } else {
            "Repair result"
        };
        println!("{heading} (assets: {})", report.entries.len());
        for entry in report.entries {
            println!("{entry}");
        }
    } else {
        print_json(&report)?;
    }
    Ok(())
}

fn run_revalidate(db_path: &Path, rest: &[String]) -> Result<(), CliFailure> {
    let mut dry_run = false;
    let mut json = false;
    let mut target: Option<&str> = None;
    for arg in rest {
        match arg.as_str() {
            "--dry-run" => dry_run = true,
            "--json" => json = true,
            other if !other.starts_with('-') && target.is_none() => target = Some(other),
            _ => return Err(CliFailure::Usage),
        }
    }
    let Some(asset) = target else {
        return Err(CliFailure::Usage);
    };
    let outcome = Registry::open(db_path)?.revalidate_outcome(asset, dry_run)?;
    if dry_run || json {
        print_json(&outcome)?;
    } else {
        println!("rpin:{}", outcome.asset_id);
    }
    Ok(())
}

fn run_policy(db_path: &Path, rest: &[String]) -> Result<(), CliFailure> {
    let mut update = PolicyUpdate::default();
    let mut json = false;
    let mut target: Option<&str> = None;
    let mut index = 0;
    while index < rest.len() {
        match rest[index].as_str() {
            "--sensitivity" => {
                let Some(val) = rest.get(index + 1) else {
                    return Err(CliFailure::Usage);
                };
                update.sensitivity = Some(Sensitivity::parse_str(val)?);
                index += 2;
            }
            "--license" => {
                let Some(val) = rest.get(index + 1) else {
                    return Err(CliFailure::Usage);
                };
                update.license = Some(License::parse_str(val)?);
                index += 2;
            }
            "--quarantine" => {
                update.quarantine = true;
                index += 1;
            }
            "--unquarantine" => {
                update.unquarantine = true;
                index += 1;
            }
            "--admin" => {
                update.admin = true;
                index += 1;
            }
            "--reason" => {
                let Some(val) = rest.get(index + 1) else {
                    return Err(CliFailure::Usage);
                };
                update.reason = Some(validate_title(val)?);
                index += 2;
            }
            "--json" => {
                json = true;
                index += 1;
            }
            other if !other.starts_with('-') && target.is_none() => {
                target = Some(other);
                index += 1;
            }
            _ => return Err(CliFailure::Usage),
        }
    }
    let Some(asset) = target else {
        return Err(CliFailure::Usage);
    };
    if !update.has_any() {
        return Err(CliFailure::Usage);
    }
    let outcome = Registry::open(db_path)?.update_policy(asset, &update)?;
    if json {
        print_json(&outcome)?;
    } else {
        println!("rpin:{}", outcome.asset_id);
    }
    Ok(())
}

fn run_export(db_path: &Path, rest: &[String]) -> Result<(), CliFailure> {
    let mut filter_root: Option<&str> = None;
    let mut out_file: Option<&str> = None;
    let mut index = 0;
    while index < rest.len() {
        match rest[index].as_str() {
            "--root" => {
                let Some(val) = rest.get(index + 1) else {
                    return Err(CliFailure::Usage);
                };
                filter_root = Some(val.as_str());
                index += 2;
            }
            "--out" => {
                let Some(val) = rest.get(index + 1) else {
                    return Err(CliFailure::Usage);
                };
                out_file = Some(val.as_str());
                index += 2;
            }
            other if !other.starts_with('-') && out_file.is_none() => {
                out_file = Some(other);
                index += 1;
            }
            _ => return Err(CliFailure::Usage),
        }
    }

    let manifest = Registry::open(db_path)?.export_manifest(filter_root)?;
    let json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| RpinError::invalid(format!("failed to serialize JSON: {e}")))?;
    if let Some(target_file) = out_file {
        write_manifest_file(Path::new(target_file), &json)?;
    }
    println!("{json}");
    Ok(())
}

fn run_import(db_path: &Path, rest: &[String]) -> Result<(), CliFailure> {
    let mut options = ImportOptions::default();
    let mut manifest_file: Option<&str> = None;
    let mut index = 0;
    while index < rest.len() {
        match rest[index].as_str() {
            "--dry-run" => {
                options.dry_run = true;
                index += 1;
            }
            "--map-root" => {
                let Some(spec) = rest.get(index + 1) else {
                    return Err(CliFailure::Usage);
                };
                let (from, to) = parse_root_mapping(spec)?;
                options.root_mappings.insert(from, to);
                index += 2;
            }
            other if !other.starts_with('-') && manifest_file.is_none() => {
                manifest_file = Some(other);
                index += 1;
            }
            _ => return Err(CliFailure::Usage),
        }
    }
    let Some(file_path) = manifest_file else {
        return Err(CliFailure::Usage);
    };
    let raw = fs::read_to_string(file_path).map_err(|e| {
        RpinError::missing_file(format!("failed to read manifest file '{file_path}': {e}"))
    })?;
    let manifest = parse_manifest_json(&raw)?;
    let report = Registry::open(db_path)?.import_manifest(&manifest, &options)?;
    print_json(&report)?;
    Ok(())
}
