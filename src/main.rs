//! `rpin` CLI entry point.

mod cli_help;
#[path = "bin/shared/dialog.rs"]
mod dialog;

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
    extract_db_flag, open_with_db, parse_add_options, parse_capture_options, protocol, reference,
};

fn main() -> ExitCode {
    let raw_args = match rpin::unicode_args() {
        Ok(args) => args,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(error.kind.code());
        }
    };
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
            if error.kind == reference::ErrorKind::Usage {
                eprintln!("{}", cli_help::SHORT_USAGE);
            }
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

impl CliFailure {
    fn unexpected(arg: &str) -> Self {
        RpinError::usage(format!("unexpected argument '{arg}'")).into()
    }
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
    #[cfg(windows)]
    if let [command, args @ ..] = raw_args
        && command == "--msi-registration"
    {
        return Ok(protocol::installer_action(args)?);
    }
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
            print_json(&Registry::open_readonly(&db_path)?.list_roots()?)?;
        }
        [cmd, rest @ ..] if cmd == "list" => run_list(&db_path, rest)?,
        [cmd, rest @ ..] if cmd == "history" => run_history(&db_path, rest)?,
        [cmd, path] if cmd == "of" => {
            print_json(&Registry::open_readonly(&db_path)?.reverse_lookup(Path::new(path))?)?;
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
            println!(
                "rpin:{}",
                Registry::open_existing(&db_path)?.retire_alias(alias)?
            );
        }
        [cmd, asset, alias] if cmd == "alias" => {
            println!(
                "rpin:{}",
                Registry::open_existing(&db_path)?.add_alias(asset, alias)?
            );
        }
        [cmd, asset, target] if cmd == "relink" => run_relink(&db_path, asset, target)?,
        [cmd, rest @ ..] if cmd == "resolve" => run_resolve(&db_path, rest)?,
        [cmd, rest @ ..] if cmd == "open" => run_open(&db_path, rest)?,
        [cmd] if cmd == "install-protocol" => println!("{}", protocol::install_protocol()?),
        [cmd] if cmd == "uninstall-protocol" => protocol::uninstall_protocol()?,
        [cmd] if cmd == "install-context-menu" => print_json(&protocol::install_context_menu()?)?,
        [cmd] if cmd == "uninstall-context-menu" => protocol::uninstall_context_menu()?,
        [cmd, target] if cmd == "install-context-menu" && target == "dolphin" => {
            print_json(&protocol::install_dolphin_context_menu()?)?;
        }
        [cmd, target] if cmd == "uninstall-context-menu" && target == "dolphin" => {
            protocol::uninstall_dolphin_context_menu()?;
        }
        [.., extra] if extra.starts_with('-') => return Err(CliFailure::unexpected(extra)),
        _ => return Err(CliFailure::Usage),
    }
    Ok(())
}

struct ArgCursor<'a> {
    args: &'a [String],
    index: usize,
}

impl<'a> ArgCursor<'a> {
    const fn new(args: &'a [String]) -> Self {
        Self { args, index: 0 }
    }

    fn next(&mut self) -> Option<&'a str> {
        let arg = self.args.get(self.index)?;
        self.index += 1;
        Some(arg.as_str())
    }

    fn value(&mut self, flag: &str) -> Result<&'a str, CliFailure> {
        self.next()
            .ok_or_else(|| RpinError::usage(format!("missing value after {flag}")).into())
    }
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
    let mut args = ArgCursor::new(rest);
    while let Some(arg) = args.next() {
        match arg {
            "--limit" => filter.limit = args.value(arg)?.parse().map_err(|_| CliFailure::Usage)?,
            "--asset" => filter.asset = Some(args.value(arg)?.to_owned()),
            "--json" => {}
            _ => return Err(CliFailure::unexpected(arg)),
        }
    }
    print_json(&Application::new(db_path).history(&filter)?)?;
    Ok(())
}

fn run_relink(db_path: &Path, asset: &str, target: &str) -> Result<(), RpinError> {
    let mut registry = Registry::open_existing(db_path)?;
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
    let mut allow_remap = false;
    let mut args = ArgCursor::new(rest);
    while let Some(arg) = args.next() {
        match arg {
            "--tag" | "--tags" => tags.extend(parse_tag_list(args.value(arg)?)?),
            "--allow-remap" => allow_remap = true,
            _ => return Err(CliFailure::unexpected(arg)),
        }
    }
    let mut registry = Registry::open(db_path)?;
    let canonical = if allow_remap {
        registry.set_root_with_tags(name, path, &tags)?
    } else {
        registry.add_root_with_tags(name, path, &tags)?
    };
    let display = rpin::registry::external_path(canonical.to_string_lossy().into_owned());
    println!("{name} -> {display}");
    Ok(())
}

fn run_list(db_path: &Path, rest: &[String]) -> Result<(), CliFailure> {
    let mut filter = ListFilter::default();
    let mut args = ArgCursor::new(rest);
    while let Some(arg) = args.next() {
        match arg {
            "--root" => filter.root = Some(args.value(arg)?.to_owned()),
            "--tag" | "--tags" => filter.tags.extend(parse_tag_list(args.value(arg)?)?),
            "--query" | "-q" => filter.query = Some(args.value(arg)?.to_owned()),
            _ => return Err(CliFailure::unexpected(arg)),
        }
    }
    print_json(&Registry::open_readonly(db_path)?.list_assets_filtered(&filter)?)?;
    Ok(())
}

fn run_meta(db_path: &Path, rest: &[String]) -> Result<(), CliFailure> {
    let mut update = MetaUpdate::default();
    let mut json = false;
    let mut target: Option<&str> = None;
    let mut args = ArgCursor::new(rest);
    while let Some(arg) = args.next() {
        match arg {
            "--title" => update.title = Some(Some(validate_title(args.value(arg)?)?)),
            "--clear-title" => update.title = Some(None),
            "--notes" => update.notes = Some(Some(validate_notes(args.value(arg)?)?)),
            "--clear-notes" => update.notes = Some(None),
            "--tag" | "--tags" => update.add_tags.extend(parse_tag_list(args.value(arg)?)?),
            "--untag" => update.remove_tags.extend(parse_tag_list(args.value(arg)?)?),
            "--json" => json = true,
            other if !other.starts_with('-') && target.is_none() => target = Some(other),
            _ => return Err(CliFailure::unexpected(arg)),
        }
    }
    let Some(asset) = target else {
        return Err(CliFailure::Usage);
    };
    if !update.has_any() {
        return Err(CliFailure::Usage);
    }
    let outcome = Registry::open_existing(db_path)?.update_metadata(asset, &update)?;
    if json {
        print_json(&outcome)?;
    } else {
        println!("rpin:{}", outcome.asset_id);
    }
    Ok(())
}

fn run_capture(db_path: &Path, target_path: &Path, rest: &[String]) -> Result<(), RpinError> {
    let source = CaptureSource::from_env(CaptureSource::Cli);
    let (options, out_flags) = parse_capture_options(rest)?;
    let app = Application::new(db_path);
    let capture = || app.capture(target_path, &options, out_flags, source);
    let outcome = if options.confirm_changes {
        let Some(result) = dialog::with_confirmation(db_path, capture)? else {
            if out_flags.json {
                println!("null");
            }
            return Ok(());
        };
        result.0
    } else {
        capture()?.0
    };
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
            _ => return Err(CliFailure::unexpected(arg)),
        }
    }
    if refs.is_empty() {
        return Err(CliFailure::Usage);
    }
    if !batch && refs.len() == 1 {
        let parsed = reference::parse(&refs[0]).map_err(RpinError::from)?;
        print_json(&Registry::open_existing(db_path)?.resolve(&parsed)?)?;
        return Ok(());
    }
    let report = Registry::open_existing(db_path)?.resolve_batch(&refs);
    print_json(&report)?;
    if let Some(code) = report.results.iter().find_map(|entry| match entry {
        BatchResolveEntry::Error { error, .. } => Some(error.code),
        BatchResolveEntry::Ok { .. } => None,
    }) {
        return Err(CliFailure::BatchExit(code));
    }
    Ok(())
}

fn run_open(db_path: &Path, rest: &[String]) -> Result<(), CliFailure> {
    let mut dry_run = false;
    let mut reference = None;
    for arg in rest {
        match arg.as_str() {
            "--dry-run" if !dry_run => dry_run = true,
            raw if !raw.starts_with('-') && reference.is_none() => reference = Some(raw),
            _ => return Err(CliFailure::unexpected(arg)),
        }
    }
    let reference = reference.ok_or(CliFailure::Usage)?;
    let plan = open_with_db(db_path, reference, dry_run)?;
    if dry_run {
        print_json(&plan)?;
    }
    Ok(())
}

fn run_audit(db_path: &Path, rest: &[String]) -> Result<(), CliFailure> {
    let json = match rest {
        [] => false,
        [flag] if flag == "--json" => true,
        [flag, extra, ..] if flag == "--json" => return Err(CliFailure::unexpected(extra)),
        [arg, ..] => return Err(CliFailure::unexpected(arg)),
    };
    let report = Registry::open_readonly(db_path)?.audit()?;
    if json {
        print_json(&report)?;
    } else {
        print!("{}", format_audit_text(&report));
    }
    Ok(())
}

fn maintenance_registry(db_path: &Path, dry_run: bool) -> Result<Registry, RpinError> {
    if dry_run {
        Registry::open_readonly(db_path)
    } else {
        Registry::open_existing(db_path)
    }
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
            _ => return Err(CliFailure::unexpected(arg)),
        }
    }
    let report = maintenance_registry(db_path, dry_run)?.repair(target, dry_run)?;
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
            _ => return Err(CliFailure::unexpected(arg)),
        }
    }
    let Some(asset) = target else {
        return Err(CliFailure::Usage);
    };
    let outcome = maintenance_registry(db_path, dry_run)?.revalidate_outcome(asset, dry_run)?;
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
    let mut args = ArgCursor::new(rest);
    while let Some(arg) = args.next() {
        match arg {
            "--sensitivity" => update.sensitivity = Some(Sensitivity::parse_str(args.value(arg)?)?),
            "--license" => update.license = Some(License::parse_str(args.value(arg)?)?),
            "--quarantine" => update.quarantine = true,
            "--unquarantine" => update.unquarantine = true,
            "--admin" => update.admin = true,
            "--reason" => update.reason = Some(validate_title(args.value(arg)?)?),
            "--json" => json = true,
            other if !other.starts_with('-') && target.is_none() => target = Some(other),
            _ => return Err(CliFailure::unexpected(arg)),
        }
    }
    let Some(asset) = target else {
        return Err(CliFailure::Usage);
    };
    if !update.has_any() {
        return Err(CliFailure::Usage);
    }
    let outcome = Registry::open_existing(db_path)?.update_policy(asset, &update)?;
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
    let mut args = ArgCursor::new(rest);
    while let Some(arg) = args.next() {
        match arg {
            "--root" => filter_root = Some(args.value(arg)?),
            "--out" => out_file = Some(args.value(arg)?),
            other if !other.starts_with('-') && out_file.is_none() => out_file = Some(other),
            _ => return Err(CliFailure::unexpected(arg)),
        }
    }

    let manifest = Registry::open_existing(db_path)?.export_manifest(filter_root)?;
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
    let mut args = ArgCursor::new(rest);
    while let Some(arg) = args.next() {
        match arg {
            "--dry-run" => options.dry_run = true,
            "--map-root" => {
                let (from, to) = parse_root_mapping(args.value(arg)?)?;
                options.root_mappings.insert(from, to);
            }
            other if !other.starts_with('-') && manifest_file.is_none() => {
                manifest_file = Some(other);
            }
            _ => return Err(CliFailure::unexpected(arg)),
        }
    }
    let Some(file_path) = manifest_file else {
        return Err(CliFailure::Usage);
    };
    let raw = fs::read_to_string(file_path).map_err(|e| {
        let detail = format!("failed to read manifest file '{file_path}': {e}");
        match e.kind() {
            std::io::ErrorKind::NotFound => RpinError::missing_file(detail),
            std::io::ErrorKind::InvalidData => RpinError::invalid(detail),
            _ => RpinError::storage(detail),
        }
    })?;
    let manifest = parse_manifest_json(&raw)?;
    let mut registry = if options.dry_run {
        match Registry::open_readonly(db_path) {
            // A new machine can preview which roots it needs before registration.
            Err(e) if e.kind == reference::ErrorKind::MissingFile => {
                Registry::open(Path::new(":memory:"))
            }
            result => result,
        }
    } else {
        Registry::open(db_path)
    }?;
    let report = registry.import_manifest(&manifest, &options)?;
    print_json(&report)?;
    Ok(())
}
