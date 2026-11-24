#[path = "support/pdf.rs"]
mod pdf;
use pdf::blank_pdf;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

struct TestMachine {
    temp: TempDir,
    db_path: PathBuf,
}

impl TestMachine {
    fn new() -> Self {
        let temp = TempDir::new().expect("create temp dir");
        let db_path = temp.path().join("registry").join("rpin.sqlite3");
        Self { temp, db_path }
    }

    fn root(&self) -> &Path {
        self.temp.path()
    }

    fn run<I, S>(&self, args: I) -> Output
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        Command::new(env!("CARGO_BIN_EXE_rpin"))
            .args(args)
            .env("RPIN_DB", &self.db_path)
            .output()
            .expect("run rpin")
    }

    fn run_text<I, S>(&self, args: I) -> String
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        let output = self.run(args);
        assert_eq!(
            output.status.code(),
            Some(0),
            "expected exit 0, stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            output.stderr.is_empty(),
            "expected empty stderr, got: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("stdout must be UTF-8")
            .trim()
            .to_owned()
    }

    fn run_json<I, S>(&self, args: I) -> Value
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        let text = self.run_text(args);
        serde_json::from_str(&text).expect("stdout must be valid JSON")
    }

    fn run_err<I, S>(&self, args: I, expected_code: i32, expected_kind: &str) -> String
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        let output = self.run(args);
        assert_eq!(
            output.status.code(),
            Some(expected_code),
            "expected exit {expected_code}, stdout: {}, stderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            output.stdout.is_empty(),
            "expected empty stdout on error, got: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        let stderr = String::from_utf8(output.stderr).expect("utf8 stderr");
        assert!(
            stderr.starts_with(&format!("{expected_kind}: ")),
            "expected stderr prefix '{expected_kind}: ', got: {stderr}"
        );
        stderr
    }
}

fn seed_machine_a(machine_a: &TestMachine, okuma_bytes: &[u8]) -> (String, PathBuf) {
    let a_manuals = machine_a.root().join("drive_a").join("manuals");
    let a_photos = a_manuals.join("photos");
    let a_plc = machine_a.root().join("drive_a").join("plc");
    fs::create_dir_all(&a_photos).unwrap();
    fs::create_dir_all(&a_plc).unwrap();

    let a_okuma = a_manuals.join("okuma.pdf");
    let a_spindle = a_manuals.join("spindle.pdf");
    let a_main_st = a_plc.join("main.st");
    fs::write(&a_okuma, okuma_bytes).unwrap();
    fs::write(&a_spindle, b"%PDF-1.7 quarantined vendor spindle drop").unwrap();
    fs::write(&a_main_st, b"PROGRAM Main\nEND_PROGRAM\n").unwrap();

    machine_a.run_text(["root", "add", "manuals", a_manuals.to_str().unwrap()]);
    machine_a.run_text(["root", "add", "plc", a_plc.to_str().unwrap()]);

    let okuma_ref = machine_a.run_text(["add", a_okuma.to_str().unwrap(), "--alias", "old-okuma"]);
    let okuma_id = okuma_ref.strip_prefix("rpin:").unwrap().to_owned();
    machine_a.run_text(["alias", &okuma_id, "okuma-svc"]);
    machine_a.run_text(["alias", "retire", "old-okuma"]);
    machine_a.run_json(["resolve", "rpin:okuma-svc"]);

    machine_a.run_text([
        "add",
        a_spindle.to_str().unwrap(),
        "--alias",
        "spindle-drop",
        "--sensitivity",
        "confidential",
        "--license",
        "restricted",
        "--quarantine",
    ]);
    machine_a.run_json(["resolve", "rpin:spindle-drop"]);
    machine_a.run_text([
        "add",
        a_photos.to_str().unwrap(),
        "--alias",
        "repair-photos",
    ]);
    machine_a.run_text([
        "add",
        a_main_st.to_str().unwrap(),
        "--alias",
        "machine-17-main",
    ]);

    let plc_only = machine_a.run_json(["export", "--root", "plc"]);
    assert_eq!(plc_only["roots"], serde_json::json!(["plc"]));
    let plc_assets = plc_only["assets"].as_array().unwrap();
    assert_eq!(plc_assets.len(), 1);
    assert_eq!(
        plc_assets[0]["sha256"].as_str().unwrap().len(),
        64,
        "unhashed file asset must be hashed during export"
    );
    assert_eq!(plc_assets[0]["size_bytes"], 25);

    let manifest_path = machine_a.root().join("export").join("manifest.json");
    let exported = machine_a.run_json(["export", "--out", manifest_path.to_str().unwrap()]);
    assert_eq!(exported["schema_version"], 1);
    assert_eq!(exported["roots"], serde_json::json!(["manuals", "plc"]));
    assert_eq!(exported["assets"].as_array().unwrap().len(), 4);

    let raw_manifest = fs::read_to_string(&manifest_path).unwrap();
    assert!(
        !raw_manifest.contains("drive_a"),
        "manifest must never leak local filesystem paths: {raw_manifest}"
    );
    (okuma_id, manifest_path)
}

#[test]
fn portable_manifest_export_and_import_across_machines_with_root_remapping_and_absent_files() {
    let machine_a = TestMachine::new();
    let okuma_bytes = &blank_pdf(142);
    let (okuma_id, manifest_path) = seed_machine_a(&machine_a, okuma_bytes);

    let machine_b = TestMachine::new();
    let dry_unmapped = machine_b.run_json(["import", "--dry-run", manifest_path.to_str().unwrap()]);
    assert_eq!(dry_unmapped["dry_run"], true);
    assert_eq!(dry_unmapped["ready"], false);
    assert_eq!(
        dry_unmapped["unmapped_roots"],
        serde_json::json!(["manuals", "plc"])
    );
    assert_eq!(dry_unmapped["summary"]["unmapped_root_targets"], 4);
    assert!(
        !machine_b.db_path.parent().unwrap().exists(),
        "first import preview created a registry directory"
    );

    machine_b.run_err(
        ["import", manifest_path.to_str().unwrap()],
        21,
        "unmapped_root",
    );

    let b_manuals = machine_b.root().join("volume_b").join("cnc_docs");
    let b_photos = b_manuals.join("photos");
    let b_plc = machine_b.root().join("volume_b").join("plc_repos");
    fs::create_dir_all(&b_photos).unwrap();
    fs::create_dir_all(&b_plc).unwrap();
    fs::write(b_manuals.join("okuma.pdf"), okuma_bytes).unwrap();

    machine_b.run_text(["root", "add", "cnc-manuals", b_manuals.to_str().unwrap()]);
    machine_b.run_text(["root", "add", "plc", b_plc.to_str().unwrap()]);

    // Place a different 25-byte file at main.st on Machine B: import must reject it even though
    // Machine A never ran `rpin resolve` before `rpin export`.
    let b_main_st = b_plc.join("main.st");
    fs::write(&b_main_st, b"PROGRAM Fake\nEND_PROGRAM\n").unwrap();
    let mismatch_dry = machine_b.run_json([
        "import",
        "--dry-run",
        "--map-root",
        "manuals=cnc-manuals",
        manifest_path.to_str().unwrap(),
    ]);
    assert_eq!(mismatch_dry["ready"], false);
    assert_eq!(mismatch_dry["summary"]["hash_mismatch_targets"], 1);
    fs::remove_file(&b_main_st).unwrap();

    let imported = machine_b.run_json([
        "import",
        "--map-root",
        "manuals=cnc-manuals",
        manifest_path.to_str().unwrap(),
    ]);
    assert_eq!(imported["dry_run"], false);
    assert_eq!(imported["ready"], true);
    assert_eq!(imported["summary"]["total_entries"], 4);
    assert_eq!(imported["summary"]["created"], 4);
    assert_eq!(imported["summary"]["verified_targets"], 1);
    assert_eq!(imported["summary"]["directory_present_targets"], 1);
    assert_eq!(imported["summary"]["present_unverified_targets"], 0);
    assert_eq!(imported["summary"]["missing_targets"], 2);

    let resolved_active = machine_b.run_json(["resolve", "rpin:okuma-svc#page=142"]);
    assert_eq!(resolved_active["asset_id"], okuma_id);
    assert_eq!(resolved_active["location"]["root"], "cnc-manuals");
    assert_eq!(resolved_active["verification"]["state"], "verified");

    let resolved_retired = machine_b.run_json(["resolve", "rpin:old-okuma#page=142"]);
    assert_eq!(resolved_retired["asset_id"], okuma_id);
    assert_eq!(resolved_retired["deprecated_alias"], true);

    let audit_b = machine_b.run_json(["audit", "--json"]);
    assert_eq!(audit_b["summary"]["ok_assets"], 2);
    assert_eq!(audit_b["summary"]["missing_file_assets"], 2);

    let reimported = machine_b.run_json([
        "import",
        "--map-root",
        "manuals=cnc-manuals",
        manifest_path.to_str().unwrap(),
    ]);
    assert_eq!(reimported["summary"]["unchanged"], 4);
    assert_eq!(reimported["summary"]["created"], 0);
}

#[test]
fn portable_manifest_import_enforces_monotonic_policy_merges() {
    let machine = TestMachine::new();
    let manuals_dir = machine.root().join("manuals");
    fs::create_dir_all(&manuals_dir).unwrap();
    let okuma_path = manuals_dir.join("okuma.pdf");
    fs::write(&okuma_path, b"%PDF-1.7 okuma bytes").unwrap();

    machine.run_text(["root", "add", "manuals", manuals_dir.to_str().unwrap()]);
    let okuma_ref = machine.run_text(["add", okuma_path.to_str().unwrap(), "--alias", "okuma-svc"]);
    let okuma_id = okuma_ref.strip_prefix("rpin:").unwrap().to_owned();
    let resolved_okuma = machine.run_json(["resolve", "rpin:okuma-svc"]);
    let okuma_sha = resolved_okuma["verification"]["sha256"]
        .as_str()
        .unwrap()
        .to_owned();

    let upgrade_manifest = serde_json::json!({
        "schema_version": 1,
        "roots": ["manuals"],
        "assets": [{
            "asset_id": okuma_id,
            "entry_kind": "file",
            "root": "manuals",
            "relative_path": "okuma.pdf",
            "aliases": ["okuma-svc", "okuma-p300"],
            "retired_aliases": [],
            "sha256": okuma_sha,
            "size_bytes": 20,
            "policy": {
                "sensitivity": "confidential",
                "license": "restricted",
                "quarantine": true
            }
        }]
    });
    let upgrade_file = machine.root().join("upgrade.json");
    fs::write(
        &upgrade_file,
        serde_json::to_string_pretty(&upgrade_manifest).unwrap(),
    )
    .unwrap();

    let merged = machine.run_json(["import", upgrade_file.to_str().unwrap()]);
    assert_eq!(merged["summary"]["merged"], 1);

    let downgrade_manifest = serde_json::json!({
        "schema_version": 1,
        "roots": ["manuals"],
        "assets": [{
            "asset_id": okuma_id,
            "entry_kind": "file",
            "root": "manuals",
            "relative_path": "okuma.pdf",
            "aliases": ["okuma-svc"],
            "retired_aliases": [],
            "sha256": okuma_sha,
            "size_bytes": 20,
            "policy": {
                "sensitivity": "public",
                "license": "unrestricted",
                "quarantine": false
            }
        }]
    });
    let downgrade_file = machine.root().join("downgrade.json");
    fs::write(
        &downgrade_file,
        serde_json::to_string_pretty(&downgrade_manifest).unwrap(),
    )
    .unwrap();
    let unchanged = machine.run_json(["import", downgrade_file.to_str().unwrap()]);
    assert_eq!(unchanged["summary"]["unchanged"], 1);
    let resolved_after = machine.run_json(["resolve", "rpin:okuma-p300"]);
    assert_eq!(resolved_after["policy"]["quarantine"], true);
    assert_eq!(resolved_after["policy"]["sensitivity"], "confidential");
}

#[test]
fn portable_manifest_import_detects_conflicts() {
    let machine = TestMachine::new();
    let manuals_dir = machine.root().join("manuals");
    fs::create_dir_all(&manuals_dir).unwrap();
    let okuma_path = manuals_dir.join("okuma.pdf");
    let fanuc_path = manuals_dir.join("fanuc.pdf");
    fs::write(&okuma_path, b"%PDF-1.7 okuma bytes").unwrap();
    fs::write(&fanuc_path, b"%PDF-1.7 fanuc bytes").unwrap();

    machine.run_text(["root", "add", "manuals", manuals_dir.to_str().unwrap()]);
    machine.run_text(["add", okuma_path.to_str().unwrap(), "--alias", "okuma-svc"]);
    let resolved_okuma = machine.run_json(["resolve", "rpin:okuma-svc"]);
    let okuma_sha = resolved_okuma["verification"]["sha256"]
        .as_str()
        .unwrap()
        .to_owned();

    let conflict_manifest = serde_json::json!({
        "schema_version": 1,
        "roots": ["manuals"],
        "assets": [
            {
                "asset_id": "0123456789ABCDEFGHJKMNPQRS",
                "entry_kind": "file",
                "root": "manuals",
                "relative_path": "okuma.pdf",
                "aliases": ["okuma-svc"],
                "retired_aliases": [],
                "sha256": okuma_sha,
                "size_bytes": 20,
                "policy": {
                    "sensitivity": "internal",
                    "license": "unrestricted",
                    "quarantine": false
                }
            },
            {
                "asset_id": "1123456789ABCDEFGHJKMNPQRS",
                "entry_kind": "file",
                "root": "manuals",
                "relative_path": "fanuc.pdf",
                "aliases": ["fanuc-svc"],
                "retired_aliases": [],
                "sha256": "0000000000000000000000000000000000000000000000000000000000000000",
                "size_bytes": 20,
                "policy": {
                    "sensitivity": "internal",
                    "license": "unrestricted",
                    "quarantine": false
                }
            }
        ]
    });
    let conflict_file = machine.root().join("conflict.json");
    fs::write(
        &conflict_file,
        serde_json::to_string_pretty(&conflict_manifest).unwrap(),
    )
    .unwrap();

    let dry_conflict = machine.run_json(["import", "--dry-run", conflict_file.to_str().unwrap()]);
    assert_eq!(dry_conflict["ready"], false);
    assert_eq!(dry_conflict["summary"]["conflicts"], 2);
    let conflict_kinds: Vec<&str> = dry_conflict["conflicts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["kind"].as_str().unwrap())
        .collect();
    assert!(conflict_kinds.contains(&"location_conflict"));
    assert!(conflict_kinds.contains(&"alias_conflict"));
    assert!(conflict_kinds.contains(&"content_mismatch"));

    machine.run_err(
        ["import", conflict_file.to_str().unwrap()],
        10,
        "invalid_reference",
    );
    let assets_still_one = machine.run_json(["list"]);
    assert_eq!(assets_still_one.as_array().unwrap().len(), 1);
}

#[test]
fn portable_manifest_import_rejects_path_traversal_and_unhashed_file_entries() {
    let machine = TestMachine::new();
    let traversal_manifest = serde_json::json!({
        "schema_version": 1,
        "roots": ["manuals"],
        "assets": [{
            "asset_id": "2123456789ABCDEFGHJKMNPQRS",
            "entry_kind": "file",
            "root": "manuals",
            "relative_path": "../secret.pdf",
            "aliases": [],
            "retired_aliases": [],
            "sha256": "0000000000000000000000000000000000000000000000000000000000000000",
            "size_bytes": 10,
            "policy": {
                "sensitivity": "internal",
                "license": "unrestricted",
                "quarantine": false
            }
        }]
    });
    let traversal_file = machine.root().join("traversal.json");
    fs::write(
        &traversal_file,
        serde_json::to_string_pretty(&traversal_manifest).unwrap(),
    )
    .unwrap();
    machine.run_err(
        ["import", "--dry-run", traversal_file.to_str().unwrap()],
        10,
        "invalid_reference",
    );

    let unhashed_manifest = serde_json::json!({
        "schema_version": 1,
        "roots": ["manuals"],
        "assets": [{
            "asset_id": "3123456789ABCDEFGHJKMNPQRS",
            "entry_kind": "file",
            "root": "manuals",
            "relative_path": "okuma.pdf",
            "aliases": [],
            "retired_aliases": [],
            "sha256": null,
            "size_bytes": 10,
            "policy": {
                "sensitivity": "internal",
                "license": "unrestricted",
                "quarantine": false
            }
        }]
    });
    let unhashed_file = machine.root().join("unhashed.json");
    fs::write(
        &unhashed_file,
        serde_json::to_string_pretty(&unhashed_manifest).unwrap(),
    )
    .unwrap();
    let stderr = machine.run_err(
        ["import", "--dry-run", unhashed_file.to_str().unwrap()],
        10,
        "invalid_reference",
    );
    assert!(
        stderr.contains("verified sha256"),
        "expected missing sha256 rejection, got: {stderr}"
    );
}

#[test]
fn portable_manifest_canonicalizes_lowercase_asset_ids_and_pairs_hash_with_size() {
    let machine = TestMachine::new();
    let root = machine.root().join("manuals");
    fs::create_dir_all(&root).unwrap();
    let file = root.join("lower.pdf");
    fs::write(&file, b"old").unwrap();
    machine.run_text(["root", "add", "manuals", root.to_str().unwrap()]);
    let existing = machine.run_text(["add", file.to_str().unwrap(), "--alias", "lower-id"]);
    let uppercase = existing.strip_prefix("rpin:").unwrap().to_owned();
    let lowercase = uppercase.to_ascii_lowercase();
    let replacement = b"%PDF-1.7 lower id";
    fs::write(&file, replacement).unwrap();
    let sha = format!("{:x}", Sha256::digest(replacement));

    let manifest = serde_json::json!({
        "schema_version": 1,
        "roots": ["manuals"],
        "assets": [{
            "asset_id": lowercase,
            "entry_kind": "file",
            "root": "manuals",
            "relative_path": "lower.pdf",
            "aliases": ["lower-id"],
            "retired_aliases": [],
            "sha256": &sha,
            "size_bytes": replacement.len(),
            "policy": {"sensitivity":"internal","license":"unrestricted","quarantine":false}
        }]
    });
    let manifest_file = machine.root().join("lower.json");
    fs::write(
        &manifest_file,
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    let imported = machine.run_json(["import", manifest_file.to_str().unwrap()]);
    assert_eq!(imported["entries"][0]["asset_id"], uppercase);
    machine.run_json(["list"]);
    machine.run_json(["audit", "--json"]);
    let exported = machine.run_json(["export"]);
    assert_eq!(exported["assets"][0]["asset_id"], uppercase);
    assert_eq!(exported["assets"][0]["size_bytes"], replacement.len());
    assert_eq!(exported["assets"][0]["sha256"], sha);
}

#[test]
fn export_refuses_to_overwrite_registered_source_files_existing_files_and_symlinks() {
    let machine = TestMachine::new();
    let manuals_dir = machine.root().join("manuals");
    fs::create_dir_all(&manuals_dir).unwrap();
    let source_pdf = manuals_dir.join("machine.pdf");
    let source_bytes = b"%PDF-1.7 irreplaceable engineering manual";
    fs::write(&source_pdf, source_bytes).unwrap();

    machine.run_text(["root", "add", "manuals", manuals_dir.to_str().unwrap()]);
    machine.run_text([
        "add",
        source_pdf.to_str().unwrap(),
        "--alias",
        "machine-manual",
    ]);

    // 1. Refuse overwriting a registered source file
    machine.run_err(
        ["export", "--out", source_pdf.to_str().unwrap()],
        31,
        "policy_denied",
    );
    assert_eq!(fs::read(&source_pdf).unwrap(), source_bytes);

    // 2. Refuse overwriting a pre-existing output file
    let existing_out = machine.root().join("existing-manifest.json");
    let existing_bytes = b"{\"sentinel\":true}";
    fs::write(&existing_out, existing_bytes).unwrap();
    machine.run_err(
        ["export", "--out", existing_out.to_str().unwrap()],
        31,
        "policy_denied",
    );
    assert_eq!(fs::read(&existing_out).unwrap(), existing_bytes);

    // 3. Refuse overwriting a symlink or junction reparse point
    let symlink_path = machine.root().join("symlink-out.json");
    #[cfg(windows)]
    let symlink_created = std::os::windows::fs::symlink_file(&source_pdf, &symlink_path).is_ok()
        || Command::new("cmd")
            .args([
                "/c",
                "mklink",
                "/J",
                symlink_path.to_str().unwrap(),
                manuals_dir.to_str().unwrap(),
            ])
            .output()
            .is_ok_and(|out| out.status.success());
    #[cfg(unix)]
    let symlink_created = std::os::unix::fs::symlink(&source_pdf, &symlink_path).is_ok();

    assert!(symlink_created, "expected symlink or junction creation");
    machine.run_err(
        ["export", "--out", symlink_path.to_str().unwrap()],
        31,
        "policy_denied",
    );
    assert_eq!(fs::read(&source_pdf).unwrap(), source_bytes);
}

#[test]
fn portable_manifest_import_dry_run_detects_earlier_captured_at_merge() {
    let machine = TestMachine::new();
    let manuals_dir = machine.root().join("manuals");
    fs::create_dir_all(&manuals_dir).unwrap();
    let pdf = manuals_dir.join("manual.pdf");
    fs::write(&pdf, b"%PDF-1.7 manual").unwrap();

    machine.run_text(["root", "add", "manuals", manuals_dir.to_str().unwrap()]);
    let added = machine.run_text(["add", pdf.to_str().unwrap(), "--alias", "okuma-manual"]);
    let asset_id = added.strip_prefix("rpin:").unwrap().to_owned();
    let resolved = machine.run_json(["resolve", "rpin:okuma-manual"]);
    let sha = resolved["verification"]["sha256"]
        .as_str()
        .unwrap()
        .to_owned();

    let manifest = serde_json::json!({
        "schema_version": 1,
        "roots": ["manuals"],
        "assets": [{
            "asset_id": asset_id,
            "entry_kind": "file",
            "root": "manuals",
            "relative_path": "manual.pdf",
            "aliases": ["okuma-manual"],
            "retired_aliases": [],
            "sha256": sha,
            "size_bytes": 15,
            "policy": {
                "sensitivity": "internal",
                "license": "unrestricted",
                "quarantine": false
            },
            "captured_at": 1_700_000_000_u64
        }]
    });
    let manifest_path = machine.root().join("earlier-ts.json");
    fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();

    let dry = machine.run_json(["import", "--dry-run", manifest_path.to_str().unwrap()]);
    assert_eq!(dry["summary"]["merged"], 1);
    assert_eq!(dry["summary"]["unchanged"], 0);

    let applied = machine.run_json(["import", manifest_path.to_str().unwrap()]);
    assert_eq!(applied["summary"]["merged"], 1);
    let after = machine.run_json(["resolve", "rpin:okuma-manual"]);
    assert_eq!(after["captured_at"], 1_700_000_000_u64);
}
