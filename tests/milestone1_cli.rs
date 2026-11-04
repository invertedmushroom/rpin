use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::TempDir;

struct TestEnv {
    temp: TempDir,
    db_path: PathBuf,
    sumatra_exe: PathBuf,
}

impl TestEnv {
    fn new() -> Self {
        let temp = TempDir::new().expect("create temp dir");
        let db_path = temp.path().join("registry").join("rpin.sqlite3");
        let sumatra_exe = temp.path().join("bin").join("SumatraPDF.exe");
        fs::create_dir_all(sumatra_exe.parent().unwrap()).unwrap();
        fs::write(&sumatra_exe, b"stub sumatrapdf binary").unwrap();
        Self {
            temp,
            db_path,
            sumatra_exe,
        }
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
            .env("RPIN_SUMATRAPDF", &self.sumatra_exe)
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

#[test]
fn reference_survives_moved_storage_root_and_plans_sumatrapdf_page_open() {
    let env = TestEnv::new();
    let root_a = env.root().join("storage_a").join("manuals");
    let pdf_a = root_a.join("okuma").join("osp-p300.pdf");
    fs::create_dir_all(pdf_a.parent().unwrap()).unwrap();
    fs::write(&pdf_a, b"%PDF-1.7 okuma service manual page 142").unwrap();

    // 1. Register root `manuals` at `root_a`.
    let root_out = env.run_text(["root", "add", "manuals", root_a.to_str().unwrap()]);
    assert!(root_out.starts_with("manuals -> "), "{root_out}");

    // 2. Register PDF with alias `okuma-svc`.
    let added_ref = env.run_text(["add", pdf_a.to_str().unwrap(), "--alias", "okuma-svc"]);
    let asset_id = added_ref
        .strip_prefix("rpin:")
        .expect("rpin:<asset_id>")
        .to_owned();
    assert_eq!(asset_id.len(), 26);

    // 3. Resolve `rpin:okuma-svc#page=142` and verify schema_version 1 + lazy SHA-256.
    let resolved_a = env.run_json(["resolve", "rpin:okuma-svc#page=142"]);
    assert_eq!(resolved_a["schema_version"], 1);
    assert_eq!(resolved_a["canonical_reference"], "rpin:okuma-svc#page=142");
    assert_eq!(resolved_a["asset_id"], asset_id);
    assert_eq!(resolved_a["aliases"], serde_json::json!(["okuma-svc"]));
    assert_eq!(resolved_a["entry_kind"], "file");
    assert_eq!(resolved_a["location"]["status"], "resolved");
    assert_eq!(resolved_a["location"]["root"], "manuals");
    assert_eq!(
        resolved_a["location"]["relative_path"],
        "okuma/osp-p300.pdf"
    );
    assert_eq!(resolved_a["verification"]["state"], "verified");
    let sha256 = resolved_a["verification"]["sha256"]
        .as_str()
        .expect("sha256 computed on first resolve")
        .to_owned();
    assert_eq!(sha256.len(), 64);
    assert_eq!(
        resolved_a["policy"],
        serde_json::json!({
            "sensitivity": "internal",
            "license": "unrestricted",
            "quarantine": false
        })
    );
    assert_eq!(
        resolved_a["fragment"],
        serde_json::json!({ "type": "pdf_page", "page": 142 })
    );

    // 4. Move the entire storage root directory from `storage_a/manuals` to `storage_b/manuals_moved`.
    let root_b = env.root().join("storage_b").join("manuals_moved");
    fs::create_dir_all(root_b.parent().unwrap()).unwrap();
    fs::rename(&root_a, &root_b).unwrap();

    // Before remapping the root, resolution reports `unmapped_root` (exit code 21).
    env.run_err(["resolve", "rpin:okuma-svc#page=142"], 21, "unmapped_root");

    // 5. Update the `manuals` root mapping to `root_b`.
    env.run_text(["root", "add", "manuals", root_b.to_str().unwrap()]);

    // 6. Verify `rpin resolve` and `rpin open --dry-run` succeed without editing the reference!
    let resolved_b = env.run_json(["resolve", "rpin:okuma-svc#page=142"]);
    let expected_pdf_b = root_b.join("okuma").join("osp-p300.pdf");
    assert_eq!(
        Path::new(resolved_b["location"]["resolved_path"].as_str().unwrap()),
        expected_pdf_b.as_path()
    );
    assert_eq!(resolved_b["verification"]["sha256"], sha256);

    // Verify both canonical `rpin:` and Logseq/Windows-rewritten `rpin://okuma-svc/#page=142` plan SumatraPDF.
    for uri in [
        "rpin:okuma-svc#page=142",
        "rpin://okuma-svc#page=142",
        "rpin://okuma-svc/#page=142",
    ] {
        let plan = env.run_json(["open", "--dry-run", uri]);
        assert_eq!(plan["action"], "viewer", "{uri}");
        assert_eq!(plan["handler"], "sumatrapdf", "{uri}");
        assert_eq!(
            plan["args"],
            serde_json::json!([
                "-page",
                "142",
                resolved_b["location"]["resolved_path"].as_str().unwrap()
            ]),
            "{uri}"
        );
    }
}

#[test]
fn renamed_file_fails_loudly_until_explicit_relink_or_scan_and_detects_ambiguity() {
    let env = TestEnv::new();
    let manuals_dir = env.root().join("manuals");
    let original_pdf = manuals_dir.join("okuma").join("osp-p300.pdf");
    fs::create_dir_all(original_pdf.parent().unwrap()).unwrap();
    let content = b"%PDF-1.7 unique spindle manual content";
    fs::write(&original_pdf, content).unwrap();

    env.run_text(["root", "add", "manuals", manuals_dir.to_str().unwrap()]);
    let added_ref = env.run_text([
        "add",
        original_pdf.to_str().unwrap(),
        "--alias",
        "okuma-svc",
    ]);

    // Resolve once so the lazy SHA-256 is recorded in the registry.
    env.run_json(["resolve", "rpin:okuma-svc"]);

    let renamed_pdf = manuals_dir.join("archive").join("osp-p300-rev2.pdf");
    fs::create_dir_all(renamed_pdf.parent().unwrap()).unwrap();
    fs::rename(&original_pdf, &renamed_pdf).unwrap();

    // Resolution must NOT silently guess; it must fail with `missing_file` (22).
    env.run_err(["resolve", "rpin:okuma-svc"], 22, "missing_file");

    // `rpin relink okuma-svc --scan` locates the unique matching file in the root.
    let relinked_out = env.run_text(["relink", "okuma-svc", "--scan"]);
    assert_eq!(relinked_out, added_ref);

    let resolved = env.run_json(["resolve", "rpin:okuma-svc"]);
    assert_eq!(
        resolved["location"]["relative_path"],
        "archive/osp-p300-rev2.pdf"
    );

    // Move the file again AND create an identical copy so `--scan` encounters two candidates.
    let copy_one = manuals_dir.join("copy1").join("osp.pdf");
    let copy_two = manuals_dir.join("copy2").join("osp.pdf");
    fs::create_dir_all(copy_one.parent().unwrap()).unwrap();
    fs::create_dir_all(copy_two.parent().unwrap()).unwrap();
    fs::rename(&renamed_pdf, &copy_one).unwrap();
    fs::write(&copy_two, content).unwrap();

    env.run_err(
        ["relink", "okuma-svc", "--scan"],
        23,
        "ambiguous_relocation",
    );

    // Stored location must remain unchanged (`archive/osp-p300-rev2.pdf`), so resolve still reports `missing_file` (22).
    env.run_err(["resolve", "rpin:okuma-svc"], 22, "missing_file");

    // Explicit path relink resolves the ambiguity cleanly.
    let explicit_out = env.run_text(["relink", "okuma-svc", copy_two.to_str().unwrap()]);
    assert_eq!(explicit_out, added_ref);
    let resolved_after = env.run_json(["resolve", "rpin:okuma-svc"]);
    assert_eq!(resolved_after["location"]["relative_path"], "copy2/osp.pdf");
}

#[test]
fn folder_members_support_percent_encoded_utf8_unicode_nfc_and_reveal_fallback() {
    let env = TestEnv::new();
    let jobs_dir = env.root().join("jobs");
    let photos_dir = jobs_dir.join("repair-2026-10").join("photos");
    fs::create_dir_all(&photos_dir).unwrap();
    let photo_file = photos_dir.join("žica A.jpg");
    fs::write(&photo_file, b"\xFF\xD8\xFF\xE0 fake jpeg").unwrap();

    env.run_text(["root", "add", "jobs", jobs_dir.to_str().unwrap()]);
    env.run_text([
        "add",
        photos_dir.to_str().unwrap(),
        "--alias",
        "repair-2026-10-photos",
    ]);

    // Resolve using decomposed Unicode + different case (`Z` + U+030C `CC 8C`, `a.JPG`)
    let resolved = env.run_json([
        "resolve",
        "rpin://repair-2026-10-photos/Z%CC%8CICA%20a.JPG#xywh=10,20,300,200",
    ]);
    assert_eq!(
        resolved["canonical_reference"],
        "rpin:repair-2026-10-photos/%C5%BEica%20A.jpg#xywh=10,20,300,200"
    );
    assert_eq!(resolved["entry_kind"], "file");
    assert_eq!(
        resolved["location"]["relative_path"],
        "repair-2026-10/photos/žica A.jpg"
    );
    assert_eq!(resolved["verification"]["state"], "folder_member");

    // Opening the `.jpg` member without a fragment reveals it in the file manager.
    let open_plan = env.run_json([
        "open",
        "--dry-run",
        "rpin:repair-2026-10-photos/%C5%BEica%20A.jpg",
    ]);
    assert_eq!(open_plan["action"], "reveal_in_file_manager");

    // Opening a `.jpg` with `#xywh=...` returns `handler_unavailable` (30) in Milestone 1
    // because no image-region viewer handler is registered yet.
    env.run_err(
        [
            "open",
            "--dry-run",
            "rpin:repair-2026-10-photos/%C5%BEica%20A.jpg#xywh=10,20,300,200",
        ],
        30,
        "handler_unavailable",
    );
}

#[test]
fn quarantined_pdf_only_reveals_in_file_manager_and_never_launches_viewer() {
    let env = TestEnv::new();
    let root_dir = env.root().join("incoming");
    fs::create_dir_all(&root_dir).unwrap();
    let pdf_path = root_dir.join("vendor-drop.pdf");
    fs::write(&pdf_path, b"%PDF-1.7 untrusted file").unwrap();

    env.run_text(["root", "add", "incoming", root_dir.to_str().unwrap()]);
    env.run_text([
        "add",
        pdf_path.to_str().unwrap(),
        "--alias",
        "vendor-drop",
        "--sensitivity",
        "confidential",
        "--license",
        "restricted",
        "--quarantine",
    ]);

    let resolved = env.run_json(["resolve", "rpin:vendor-drop#page=5"]);
    assert_eq!(
        resolved["policy"],
        serde_json::json!({
            "sensitivity": "confidential",
            "license": "restricted",
            "quarantine": true
        })
    );

    let plan = env.run_json(["open", "--dry-run", "rpin:vendor-drop#page=5"]);
    assert_eq!(plan["action"], "reveal_in_file_manager");
}

#[test]
fn aliases_are_immutable_and_idempotent_for_same_asset() {
    let env = TestEnv::new();
    let root_dir = env.root().join("manuals");
    fs::create_dir_all(&root_dir).unwrap();
    let pdf_1 = root_dir.join("a.pdf");
    let pdf_2 = root_dir.join("b.pdf");
    fs::write(&pdf_1, b"pdf one").unwrap();
    fs::write(&pdf_2, b"pdf two").unwrap();

    env.run_text(["root", "add", "manuals", root_dir.to_str().unwrap()]);
    let a1 = env.run_text(["add", pdf_1.to_str().unwrap(), "--alias", "first-manual"]);
    let a2 = env.run_text(["add", pdf_2.to_str().unwrap(), "--alias", "second-manual"]);

    let id1 = a1.strip_prefix("rpin:").unwrap();
    let id2 = a2.strip_prefix("rpin:").unwrap();

    // Assigning the same alias to the same asset is idempotent.
    assert_eq!(
        env.run_text(["alias", id1, "first-manual"]),
        "rpin:first-manual"
    );

    // Assigning an existing alias to a different asset is rejected with `invalid_reference` (10).
    env.run_err(["alias", id2, "first-manual"], 10, "invalid_reference");
}

#[test]
fn error_exit_codes_cover_unknown_asset_missing_handler_and_invalid_fragments() {
    let env = TestEnv::new();
    let root_dir = env.root().join("manuals");
    fs::create_dir_all(&root_dir).unwrap();
    let pdf = root_dir.join("doc.pdf");
    fs::write(&pdf, b"%PDF-1.7 doc").unwrap();

    env.run_text(["root", "add", "manuals", root_dir.to_str().unwrap()]);
    env.run_text(["add", pdf.to_str().unwrap(), "--alias", "doc-pdf"]);

    // Unknown asset -> 20
    env.run_err(["resolve", "rpin:nonexistent-asset"], 20, "unknown_asset");

    // Invalid fragment -> 10 (never falls back to opening whole file)
    env.run_err(
        ["open", "--dry-run", "rpin:doc-pdf#page=0"],
        10,
        "invalid_reference",
    );

    // Unsupported fragment -> 11 (never falls back to opening whole file)
    env.run_err(
        ["open", "--dry-run", "rpin:doc-pdf#unknown=1"],
        11,
        "unsupported_fragment",
    );
    env.run_err(
        ["open", "--dry-run", "rpin:doc-pdf#L10-L20"],
        11,
        "unsupported_fragment",
    );

    // Handler unavailable -> 30 when RPIN_SUMATRAPDF points to a missing binary
    let missing_sumatra = env.root().join("missing").join("SumatraPDF.exe");
    let output = Command::new(env!("CARGO_BIN_EXE_rpin"))
        .args(["open", "--dry-run", "rpin:doc-pdf#page=1"])
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_SUMATRAPDF", &missing_sumatra)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(30));
    assert!(
        String::from_utf8_lossy(&output.stderr).starts_with("handler_unavailable: "),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(windows)]
#[test]
fn protocol_install_and_uninstall_round_trip_in_isolated_registry_key() {
    let env = TestEnv::new();
    let test_reg_key = format!(r"HKCU\Software\Classes\rpin-test-{}", std::process::id());

    let install_out = Command::new(env!("CARGO_BIN_EXE_rpin"))
        .args(["install-protocol"])
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_PROTOCOL_REG_KEY", &test_reg_key)
        .output()
        .unwrap();
    assert_eq!(
        install_out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&install_out.stderr)
    );
    let command_str = String::from_utf8_lossy(&install_out.stdout);
    assert!(
        command_str.contains("rpin-open.exe") && command_str.contains("\"%1\""),
        "unexpected command string: {command_str}"
    );

    // Verify with `reg.exe query` that the command subkey exists.
    let cmd_key = format!(r"{test_reg_key}\shell\open\command");
    let query_installed = Command::new("reg.exe")
        .args(["query", &cmd_key])
        .output()
        .unwrap();
    assert!(query_installed.status.success());

    // Now uninstall and verify the key is gone.
    let uninstall_out = Command::new(env!("CARGO_BIN_EXE_rpin"))
        .args(["uninstall-protocol"])
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_PROTOCOL_REG_KEY", &test_reg_key)
        .output()
        .unwrap();
    assert_eq!(uninstall_out.status.code(), Some(0));

    let query_removed = Command::new("reg.exe")
        .args(["query", &test_reg_key])
        .output()
        .unwrap();
    assert!(!query_removed.status.success());
}
