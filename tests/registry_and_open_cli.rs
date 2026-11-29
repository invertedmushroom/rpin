#[path = "support/pdf.rs"]
mod pdf;
use pdf::blank_pdf;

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
fn root_add_preserves_the_mapping_and_tags_on_a_name_collision() {
    let env = TestEnv::new();
    let temp = rpin::registry::canonicalize_clean(env.root()).unwrap();
    let original = temp.join("original");
    let other = temp.join("other");
    fs::create_dir(&original).unwrap();
    fs::create_dir(&other).unwrap();
    let original = original.to_str().unwrap();
    let other = other.to_str().unwrap();

    env.run_text(["root", "add", "docs", original, "--tag", "first"]);
    env.run_text(["root", "add", "docs", original, "--tag", "second"]);
    let prior = env.run_json(["root", "list"]);
    assert_eq!(prior[0]["tags"], serde_json::json!(["first", "second"]));

    let error = env.run_err(
        ["root", "add", "docs", other, "--tag", "unwanted"],
        31,
        "policy_denied",
    );
    assert!(error.contains(original) && error.contains(other), "{error}");
    assert!(error.contains("--allow-remap"), "{error}");
    assert_eq!(env.run_json(["root", "list"]), prior);

    env.run_text([
        "root",
        "add",
        "docs",
        other,
        "--allow-remap",
        "--tag",
        "third",
    ]);
    let remapped = env.run_json(["root", "list"]);
    assert_eq!(remapped[0]["local_path"], other);
    assert_eq!(
        remapped[0]["tags"],
        serde_json::json!(["first", "second", "third"])
    );
}

#[test]
fn reference_survives_moved_storage_root_and_plans_sumatrapdf_page_open() {
    let env = TestEnv::new();
    let root_a = env.root().join("storage_a").join("manuals");
    let pdf_a = root_a.join("okuma").join("osp-p300.pdf");
    fs::create_dir_all(pdf_a.parent().unwrap()).unwrap();
    fs::write(&pdf_a, blank_pdf(142)).unwrap();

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

    // 5. Moving the folder leaves its old mapping reserved until explicitly remapped.
    env.run_err(
        ["root", "add", "manuals", root_b.to_str().unwrap()],
        31,
        "policy_denied",
    );
    env.run_text([
        "root",
        "add",
        "manuals",
        root_b.to_str().unwrap(),
        "--allow-remap",
    ]);

    // 6. Verify `rpin resolve` and `rpin open --dry-run` succeed without editing the reference!
    let resolved_b = env.run_json(["resolve", "rpin:okuma-svc#page=142"]);
    let expected_pdf_b = root_b.join("okuma").join("osp-p300.pdf");
    assert_eq!(
        Path::new(resolved_b["location"]["resolved_path"].as_str().unwrap()),
        rpin::registry::canonicalize_clean(&expected_pdf_b).unwrap()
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
fn explicit_relink_refuses_a_path_registered_to_another_asset() {
    let env = TestEnv::new();
    let outer = env.root().join("outer");
    let inner = outer.join("inner");
    fs::create_dir_all(&inner).unwrap();
    let first = outer.join("first.txt");
    let second = outer.join("second.txt");
    let nested = inner.join("nested.txt");
    for file in [&first, &second, &nested] {
        fs::write(file, b"same contents").unwrap();
    }
    env.run_text(["root", "add", "outer", outer.to_str().unwrap()]);
    let moving = env.run_text(["add", first.to_str().unwrap()]);
    env.run_text(["add", second.to_str().unwrap()]);
    let nested_owner = env.run_text(["add", nested.to_str().unwrap()]);
    // A deeper root must not hide the registration that already owns the file.
    env.run_text(["root", "add", "inner", inner.to_str().unwrap()]);

    for target in [&second, &nested] {
        let error = env.run_err(
            ["relink", &moving, target.to_str().unwrap()],
            23,
            "ambiguous_relocation",
        );
        assert!(error.contains("is registered to rpin:"), "{error}");
    }
    assert_eq!(
        env.run_json(["resolve", &moving])["location"]["relative_path"],
        "first.txt"
    );
    let lookup = env.run_json(["of", nested.to_str().unwrap()]);
    assert_eq!(
        format!("rpin:{}", lookup["asset_id"].as_str().unwrap()),
        nested_owner
    );

    // Relinking an asset to its own path keeps the root that already owns it.
    assert_eq!(
        env.run_text(["relink", &nested_owner, nested.to_str().unwrap()]),
        nested_owner
    );
    assert_eq!(
        env.run_json(["resolve", &nested_owner])["location"]["root"],
        "outer"
    );
}

#[test]
fn folder_members_support_percent_encoded_utf8_unicode_nfc_and_reveal_fallback() {
    let env = TestEnv::new();
    let jobs_dir = env.root().join("jobs");
    let photos_dir = jobs_dir.join("repair-2026-10").join("photos");
    fs::create_dir_all(&photos_dir).unwrap();
    let photo_file = photos_dir.join("žica A.jpg");
    fs::write(
        &photo_file,
        synthetic_jpeg_with_exif_orientation(400, 300, 1),
    )
    .unwrap();

    env.run_text(["root", "add", "jobs", jobs_dir.to_str().unwrap()]);
    env.run_text([
        "add",
        photos_dir.to_str().unwrap(),
        "--alias",
        "repair-2026-10-photos",
    ]);

    // Both spellings use a decomposed caron. Windows also folds case.
    let mixed_case = "rpin://repair-2026-10-photos/Z%CC%8CICA%20a.JPG#xywh=10,20,300,200";
    let reference = if cfg!(windows) {
        mixed_case
    } else {
        env.run_err(["resolve", mixed_case], 22, "missing_file");
        "rpin://repair-2026-10-photos/z%CC%8Cica%20A.jpg#xywh=10,20,300,200"
    };
    let resolved = env.run_json(["resolve", reference]);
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

    // Opening a `.jpg` with `#xywh=...` returns `handler_unavailable` (30)
    // until an image-region viewer handler is registered.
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

#[cfg(windows)]
#[test]
fn windows_reveal_uses_the_full_path_for_native_and_custom_file_managers() {
    let env = TestEnv::new();
    let root = env.root().join("test files");
    fs::create_dir_all(&root).unwrap();
    let image = root.join("n egative,space.png");
    fs::write(&image, b"fixture").unwrap();
    let image = rpin::registry::canonicalize_clean(&image).unwrap();
    env.run_text(["root", "add", "test", root.to_str().unwrap()]);
    let reference = env.run_text(["add", image.to_str().unwrap(), "--quarantine"]);

    let mut open = Command::new(env!("CARGO_BIN_EXE_rpin"));
    open.args(["open", "--dry-run", &reference])
        .env("RPIN_DB", &env.db_path)
        .env_remove("RPIN_FILE_MANAGER");
    let plan = |cmd: &mut Command| -> Value {
        let output = cmd.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    };
    assert_eq!(
        plan(&mut open),
        serde_json::json!({
            "action": "reveal_in_file_manager",
            "target_path": image
        })
    );
    let custom = plan(open.env("RPIN_FILE_MANAGER", &env.sumatra_exe));
    assert_eq!(custom["action"], "reveal_in_file_manager");
    assert_eq!(custom["args"], serde_json::json!(["--reveal", image]));
}

#[cfg(windows)]
#[test]
fn network_share_paths_reach_resolve_lookup_and_explorer_in_unc_form() {
    use std::path::{Component, Prefix};

    let env = TestEnv::new();
    let local = rpin::registry::canonicalize_clean(env.root()).unwrap();
    let mut components = local.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return;
    };
    let Prefix::Disk(drive) = prefix.kind() else {
        return;
    };
    let share_root = PathBuf::from(format!(r"\\localhost\{}$", char::from(drive)));
    let mut share = share_root.clone();
    for component in components {
        if let Component::Normal(part) = component {
            share.push(part);
        }
    }
    if !share.is_dir() {
        eprintln!("Local SMB administrative share unavailable; skipping live UNC check");
        return;
    }
    let folder = share.join("shared docs");
    let file = folder.join("črni diagram.png");
    fs::create_dir(local.join("shared docs")).unwrap();
    fs::write(local.join("shared docs").join("črni diagram.png"), b"image").unwrap();
    let track = Command::new(env!("CARGO_BIN_EXE_rpin-open"))
        .args(["track-folder", share_root.to_str().unwrap()])
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_NO_GUI_DIALOG", "1")
        .env("RPIN_TRACK_ROOT_NAME", "whole-share")
        .output()
        .unwrap();
    assert!(track.status.success(), "track-folder {}", track.status);
    let whole_share = env.run_json(["capture", file.to_str().unwrap(), "--json"]);
    assert_eq!(whole_share["root"], "whole-share");
    assert_eq!(
        env.run_json([
            "resolve",
            whole_share["canonical_reference"].as_str().unwrap()
        ])["location"]["resolved_path"],
        file.to_str().unwrap()
    );
    let registered = env.run_text(["root", "add", "share", share.to_str().unwrap()]);
    assert_eq!(registered, format!("share -> {}", share.display()));
    let roots = env.run_json(["root", "list"]);
    assert_eq!(roots[0]["root"], "share");
    assert_eq!(roots[0]["local_path"], share.to_str().unwrap());
    let collision = env.run_err(
        ["root", "add", "share", folder.to_str().unwrap()],
        31,
        "policy_denied",
    );
    assert!(
        collision.contains(&format!("'{}'", share.display())),
        "{collision}"
    );
    assert!(
        collision.contains(&format!("'{}'", folder.display())),
        "{collision}"
    );
    env.run_text(["add", folder.to_str().unwrap(), "--alias", "docs"]);
    let member = env.run_json([
        "capture",
        file.to_str().unwrap(),
        "--folder-member",
        "--json",
    ]);
    let standalone = env.run_text(["add", file.to_str().unwrap(), "--quarantine"]);
    for reference in [member["canonical_reference"].as_str().unwrap(), &standalone] {
        let resolved = env.run_json(["resolve", reference]);
        assert_eq!(
            resolved["location"]["resolved_path"],
            file.to_str().unwrap()
        );
        let plan = Command::new(env!("CARGO_BIN_EXE_rpin"))
            .args(["open", "--dry-run", reference])
            .env("RPIN_DB", &env.db_path)
            .env_remove("RPIN_FILE_MANAGER")
            .output()
            .unwrap();
        assert!(
            plan.status.success(),
            "{}",
            String::from_utf8_lossy(&plan.stderr)
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&plan.stdout).unwrap()["target_path"],
            file.to_str().unwrap()
        );
    }
    assert_eq!(
        env.run_json(["of", file.to_str().unwrap()])["resolved_path"],
        file.to_str().unwrap()
    );
}

#[cfg(windows)]
#[test]
fn native_reveal_reports_a_target_that_disappeared_after_planning() {
    use rpin::opener::{LaunchPlan, execute_launch};
    use rpin::reference::ErrorKind;

    let dir = TempDir::new().unwrap();
    let missing = dir.path().join("gone.png");
    let plan = LaunchPlan::WindowsShellReveal {
        target_path: missing.to_str().unwrap().to_owned(),
    };
    assert_eq!(
        execute_launch(&plan).unwrap_err().kind,
        ErrorKind::HandlerUnavailable
    );
}

#[test]
fn quarantined_pdf_only_reveals_in_file_manager_and_never_launches_viewer() {
    let env = TestEnv::new();
    let root_dir = env.root().join("incoming");
    fs::create_dir_all(&root_dir).unwrap();
    let pdf_path = root_dir.join("vendor-drop.pdf");
    fs::write(&pdf_path, blank_pdf(5)).unwrap();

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
fn folder_reference_inherits_a_stricter_standalone_member_policy() {
    let env = TestEnv::new();
    let root_dir = env.root().join("manuals");
    let folder = root_dir.join("incoming");
    fs::create_dir_all(&folder).unwrap();
    let pdf = folder.join("vendor.pdf");
    fs::write(&pdf, blank_pdf(3)).unwrap();
    env.run_text(["root", "add", "manuals", root_dir.to_str().unwrap()]);
    env.run_text(["add", folder.to_str().unwrap(), "--alias", "incoming"]);
    env.run_text([
        "add",
        pdf.to_str().unwrap(),
        "--alias",
        "vendor-pdf",
        "--quarantine",
    ]);

    let resolution = env.run_json(["resolve", "rpin:incoming/vendor.pdf#page=3"]);
    assert_eq!(resolution["policy"]["quarantine"], true);
    let plan = env.run_json(["open", "--dry-run", "rpin:incoming/vendor.pdf#page=3"]);
    assert_eq!(plan["action"], "reveal_in_file_manager");

    // A second logical root can register the same member under another relative path.
    env.run_text(["root", "add", "nested", folder.to_str().unwrap()]);
    env.run_text([
        "add",
        pdf.to_str().unwrap(),
        "--sensitivity",
        "confidential",
    ]);
    let merged = env.run_json(["resolve", "rpin:incoming/vendor.pdf"]);
    assert_eq!(merged["policy"]["sensitivity"], "confidential");
    assert_eq!(merged["policy"]["quarantine"], true);
    let private_file = folder.join("flagged.pdf");
    fs::write(&private_file, b"nested").unwrap();
    env.run_text(["add", private_file.to_str().unwrap(), "--quarantine"]);
    let plan = env.run_json(["open", "--dry-run", "rpin:incoming/flagged.pdf"]);
    assert_eq!(plan["action"], "reveal_in_file_manager");
    fs::write(folder.join("unflagged.pdf"), b"other").unwrap();
    let other = env.run_json(["resolve", "rpin:incoming/unflagged.pdf"]);
    assert_eq!(other["policy"]["quarantine"], false);
}

#[cfg(windows)]
#[test]
fn folder_member_normalization_requires_a_unique_on_disk_match() {
    let env = TestEnv::new();
    let root_dir = env.root().join("docs");
    let folder = root_dir.join("notes");
    fs::create_dir_all(&folder).unwrap();
    let composed = folder.join("café.txt");
    let decomposed = folder.join("cafe\u{301}.txt");
    fs::write(&composed, "one").unwrap();
    fs::write(&decomposed, "two").unwrap();
    env.run_text(["root", "add", "docs", root_dir.to_str().unwrap()]);
    env.run_text(["add", folder.to_str().unwrap(), "--alias", "notes"]);

    env.run_text(["resolve", "rpin:notes/caf%C3%A9.txt"]);
    env.run_text(["resolve", "rpin:notes/cafe%CC%81.txt"]);
    env.run_err(["resolve", "rpin:notes/CAF%C3%89.txt"], 22, "missing_file");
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
    fs::write(&pdf, blank_pdf(1)).unwrap();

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

const PDF_VIEWER_VARIABLES: [&str; 4] = [
    "RPIN_SUMATRAPDF",
    "RPIN_ZATHURA",
    "RPIN_OKULAR",
    "RPIN_EVINCE",
];

fn pdf_env_with_manual(pages: u32) -> (TestEnv, String) {
    let env = TestEnv::new();
    let pdf = env.root().join("manual.pdf");
    fs::write(&pdf, blank_pdf(pages)).unwrap();
    env.run_text(["root", "add", "docs", env.root().to_str().unwrap()]);
    env.run_text(["add", pdf.to_str().unwrap(), "--alias", "manual"]);
    let path = env.run_json(["resolve", "rpin:manual"])["location"]["resolved_path"]
        .as_str()
        .unwrap()
        .to_owned();
    (env, path)
}

#[test]
fn pdf_links_open_at_the_page_in_each_configured_viewer() {
    let (env, path) = pdf_env_with_manual(3);
    for (variable, handler, page_args) in [
        ("RPIN_ZATHURA", "zathura", vec!["--page=2"]),
        ("RPIN_OKULAR", "okular", vec!["--page", "2"]),
        ("RPIN_EVINCE", "evince", vec!["--page-index=2"]),
    ] {
        let viewer = env.root().join("bin").join(handler);
        fs::write(&viewer, b"stub viewer").unwrap();
        let plan = |reference: &str| -> Value {
            let mut command = Command::new(env!("CARGO_BIN_EXE_rpin"));
            command
                .args(["open", "--dry-run", reference])
                .env("RPIN_DB", &env.db_path);
            for other in PDF_VIEWER_VARIABLES {
                command.env_remove(other);
            }
            let output = command.env(variable, &viewer).output().unwrap();
            assert!(
                output.status.success(),
                "{variable}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            serde_json::from_slice(&output.stdout).unwrap()
        };

        let paged = plan("rpin:manual#page=2");
        assert_eq!(paged["action"], "viewer", "{variable}");
        assert_eq!(paged["handler"], handler);
        let mut expected = page_args.clone();
        expected.push(&path);
        assert_eq!(paged["args"], serde_json::json!(expected), "{variable}");
        assert_eq!(plan("rpin:manual")["args"], serde_json::json!([path]));
    }
}

#[test]
fn a_pdf_link_without_any_viewer_reveals_the_file_or_names_the_missing_viewer() {
    let (env, path) = pdf_env_with_manual(3);
    let empty = env.root().join("empty");
    fs::create_dir(&empty).unwrap();
    let open = |reference: &str| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rpin"));
        command
            .args(["open", "--dry-run", reference])
            .env("RPIN_DB", &env.db_path)
            .env("RPIN_FILE_MANAGER", &env.sumatra_exe)
            .env("PATH", &empty)
            .env_remove("RPIN_SUMATRAPDF_ANNOTATIONS");
        for variable in PDF_VIEWER_VARIABLES {
            command.env_remove(variable);
        }
        // Hide viewers installed on the machine running the test.
        for install_root in ["LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)"] {
            command.env(install_root, &empty);
        }
        command.output().unwrap()
    };

    let whole = open("rpin:manual");
    assert!(
        whole.status.success(),
        "{}",
        String::from_utf8_lossy(&whole.stderr)
    );
    let plan: Value = serde_json::from_slice(&whole.stdout).unwrap();
    assert_eq!(plan["action"], "reveal_in_file_manager");
    assert_eq!(plan["target_path"], path);

    let paged = open("rpin:manual#page=2");
    let message = String::from_utf8_lossy(&paged.stderr);
    assert_eq!(paged.status.code(), Some(30), "{message}");
    assert!(message.starts_with("handler_unavailable: "), "{message}");
    #[cfg(all(unix, not(target_os = "macos")))]
    assert!(
        message.contains("zathura") && message.contains("RPIN_OKULAR"),
        "{message}"
    );
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn linux_finds_an_installed_pdf_viewer_on_the_path() {
    let (env, path) = pdf_env_with_manual(3);
    let tools = env.root().join("tools");
    fs::create_dir(&tools).unwrap();
    let plan = || -> Value {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rpin"));
        command
            .args(["open", "--dry-run", "rpin:manual#page=2"])
            .env("RPIN_DB", &env.db_path)
            .env("PATH", &tools)
            .env_remove("RPIN_SUMATRAPDF_ANNOTATIONS")
            .env_remove("LOCALAPPDATA");
        for variable in PDF_VIEWER_VARIABLES {
            command.env_remove(variable);
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    };
    // Each viewer added here outranks the ones already present.
    for (viewer, page_args) in [
        ("evince", vec!["--page-index=2"]),
        ("okular", vec!["--page", "2"]),
        ("zathura", vec!["--page=2"]),
    ] {
        fs::write(tools.join(viewer), b"stub viewer").unwrap();
        let plan = plan();
        assert_eq!(plan["handler"], viewer);
        assert_eq!(
            plan["program"],
            fs::canonicalize(tools.join(viewer))
                .unwrap()
                .to_str()
                .unwrap()
        );
        let mut expected = page_args.clone();
        expected.push(&path);
        assert_eq!(plan["args"], serde_json::json!(expected), "{viewer}");
    }
}

#[cfg(windows)]
#[test]
fn protocol_install_and_uninstall_round_trip_in_isolated_registry_key() {
    let env = TestEnv::new();
    let base = format!(r"HKCU\Software\Classes\rpin-test-{}", std::process::id());
    let command = format!(r"{base}\shell\open\command");
    let protocol = |verb: &str| {
        Command::new(env!("CARGO_BIN_EXE_rpin"))
            .arg(verb)
            .env("RPIN_DB", &env.db_path)
            .env("RPIN_PROTOCOL_REG_KEY", &base)
            .output()
            .unwrap()
    };
    let reg = |args: &[&str]| Command::new("reg.exe").args(args).output().unwrap();
    let install = protocol("install-protocol");
    assert!(
        install.status.success(),
        "{}",
        String::from_utf8_lossy(&install.stderr)
    );
    let installed = String::from_utf8_lossy(&install.stdout);
    assert!(installed.contains("rpin-open.exe") && installed.contains("\"%1\""));
    assert!(reg(&["query", &command, "/ve"]).status.success());
    assert!(protocol("uninstall-protocol").status.success());
    assert!(!reg(&["query", &base]).status.success());
    assert!(protocol("install-protocol").status.success());

    let open = format!(r"{base}\shell\open");
    let foreign_value = "Rootpin.ReinstallCommand.0";
    for key in [&base, &open, &command] {
        assert!(
            reg(&["add", key, "/v", foreign_value, "/d", "preserve", "/f"])
                .status
                .success()
        );
        assert!(protocol("uninstall-protocol").status.success());
        let removed = reg(&["query", &command, "/ve"]);
        assert!(!String::from_utf8_lossy(&removed.stdout).contains("rpin-open.exe"));
        assert!(reg(&["query", key, "/v", foreign_value]).status.success());
        let reinstall = protocol("install-protocol");
        if !reinstall.status.success() {
            reg(&["delete", &base, "/f"]);
            panic!(
                "reinstall failed: {}",
                String::from_utf8_lossy(&reinstall.stderr)
            );
        }
        let preserved = reg(&["query", key, "/v", foreign_value]);
        assert!(String::from_utf8_lossy(&preserved.stdout).contains("preserve"));
    }
    assert!(reg(&["delete", &base, "/f"]).status.success());
}

#[cfg(all(unix, not(target_os = "macos")))]
struct DesktopSession {
    env: TestEnv,
    applications: PathBuf,
    defaults: PathBuf,
}

#[cfg(all(unix, not(target_os = "macos")))]
impl DesktopSession {
    fn new() -> Self {
        let env = TestEnv::new();
        let applications = env.root().join("data").join("applications");
        let defaults = env.root().join("config").join("mimeapps.list");
        Self {
            env,
            applications,
            defaults,
        }
    }

    fn protocol(&self, verb: &str) -> std::process::Output {
        self.command().arg(verb).output().unwrap()
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rpin"));
        command
            .env("RPIN_DB", &self.env.db_path)
            .env("XDG_DATA_HOME", self.env.root().join("data"))
            .env("XDG_CONFIG_HOME", self.env.root().join("config"))
            .env_remove("RPIN_OPEN_EXE");
        command
    }

    fn entry(&self) -> PathBuf {
        self.applications.join("rpin-open.desktop")
    }

    #[cfg(target_os = "linux")]
    fn dolphin_menu(&self) -> PathBuf {
        self.env
            .root()
            .join("data/kio/servicemenus/rootpin.desktop")
    }
}

#[cfg(target_os = "linux")]
#[test]
fn dolphin_install_exposes_both_copy_actions_for_one_local_selection() {
    use std::os::unix::fs::PermissionsExt;

    let session = DesktopSession::new();
    let tools = session.env.root().join("Rootpin tools");
    fs::create_dir(&tools).unwrap();
    let handler = tools.join("rpin-open");
    fs::copy(env!("CARGO_BIN_EXE_rpin-open"), &handler).unwrap();
    let output = session
        .command()
        .args(["install-context-menu", "dolphin"])
        .env("RPIN_OPEN_EXE", &handler)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let path = session.dolphin_menu();
    let installed: Vec<PathBuf> = serde_json::from_slice(&output.stdout).unwrap();
    let track = path.with_file_name("rootpin-track-folder.desktop");
    assert_eq!(installed, [path.clone(), track.clone()]);
    let entry = fs::read_to_string(&path).unwrap();
    let executable = format!("\"{}\"", fs::canonicalize(&handler).unwrap().display());
    for line in [
        "Type=Service",
        "Name=Rootpin",
        "MimeType=application/octet-stream;inode/directory;",
        "X-KDE-Protocols=file",
        "X-KDE-RequiredNumberOfUrls=1",
        "X-KDE-Submenu=Rootpin",
        "Actions=copyUri;copyMarkdown;",
        "[Desktop Action copyUri]",
        "Name=Copy Reference",
        &format!("Exec={executable} capture %f --copy"),
        "[Desktop Action copyMarkdown]",
        "Name=Copy Markdown Link",
        &format!("Exec={executable} capture %f --markdown --copy"),
    ] {
        assert!(
            entry.lines().any(|found| found == line),
            "missing {line:?}: {entry}"
        );
    }
    assert_ne!(fs::metadata(path).unwrap().permissions().mode() & 0o100, 0);
    let track_entry = fs::read_to_string(&track).unwrap();
    for line in [
        "MimeType=inode/directory;",
        "X-KDE-Protocols=file",
        "X-KDE-RequiredNumberOfUrls=1",
        "X-KDE-Submenu=Rootpin",
        "Name=Track Folder",
        &format!("Exec={executable} track-folder %f"),
    ] {
        assert!(track_entry.lines().any(|found| found == line), "{line}");
    }
    assert_ne!(fs::metadata(track).unwrap().permissions().mode() & 0o100, 0);
    assert!(!session.entry().exists());
    assert!(!session.defaults.exists());
    assert!(!session.env.db_path.exists());
}

#[cfg(target_os = "linux")]
#[test]
fn dolphin_install_refuses_paths_kio_cannot_launch() {
    let session = DesktopSession::new();
    for name in ["tools %f", "tools ="] {
        let tools = session.env.root().join(name);
        fs::create_dir(&tools).unwrap();
        let handler = tools.join("rpin-open");
        fs::copy(env!("CARGO_BIN_EXE_rpin-open"), &handler).unwrap();
        let output = session
            .command()
            .args(["install-context-menu", "dolphin"])
            .env("RPIN_OPEN_EXE", &handler)
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(10), "{error}");
        assert!(error.contains(name), "{error}");
        assert!(!session.dolphin_menu().exists());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn dolphin_menu_install_and_removal_preserve_custom_files() {
    let session = DesktopSession::new();
    let path = session.dolphin_menu();
    let track = path.with_file_name("rootpin-track-folder.desktop");
    let invoke = |verb| session.command().args([verb, "dolphin"]).output().unwrap();
    let install = "install-context-menu";
    let uninstall = "uninstall-context-menu";
    assert!(invoke(uninstall).status.success());
    assert!(!path.parent().unwrap().exists());

    assert!(invoke(install).status.success());
    let original = fs::read(&path).unwrap();
    let original_track = fs::read(&track).unwrap();
    let other_menu = path.with_file_name("another.desktop");
    fs::write(&other_menu, b"another menu").unwrap();
    assert!(invoke(install).status.success());

    let mut edited = original.clone();
    edited.extend_from_slice(b"# custom menu\n");
    fs::write(&path, &edited).unwrap();
    for verb in [install, uninstall] {
        assert_eq!(invoke(verb).status.code(), Some(31));
        assert_eq!(fs::read(&path).unwrap(), edited);
    }
    fs::remove_file(&path).unwrap();
    let custom = session.env.root().join("custom-rootpin.desktop");
    fs::write(&custom, &original).unwrap();
    std::os::unix::fs::symlink(&custom, &path).unwrap();
    for verb in [install, uninstall] {
        assert_eq!(invoke(verb).status.code(), Some(31));
        assert_eq!(fs::read_link(&path).unwrap(), custom);
        assert_eq!(fs::read(&custom).unwrap(), original);
    }
    fs::remove_file(&path).unwrap();

    assert!(invoke(install).status.success());
    assert_eq!(fs::read(&path).unwrap(), original);
    fs::write(&track, b"custom folder menu").unwrap();
    assert_eq!(invoke(uninstall).status.code(), Some(31));
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(fs::read(&track).unwrap(), b"custom folder menu");
    fs::write(&track, original_track).unwrap();
    assert!(invoke(uninstall).status.success());
    assert!(!path.exists());
    assert!(!track.exists());
    assert_eq!(fs::read(other_menu).unwrap(), b"another menu");
    assert!(!session.entry().exists());
    assert!(!session.defaults.exists());
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn linux_protocol_install_registers_the_scheme_handler_for_this_user() {
    let session = DesktopSession::new();
    let handler = fs::canonicalize(env!("CARGO_BIN_EXE_rpin-open")).unwrap();
    let command = format!("{} %u", handler.display());

    let install = session.protocol("install-protocol");
    assert!(
        install.status.success(),
        "{}",
        String::from_utf8_lossy(&install.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&install.stdout).trim(), command);
    let entry = fs::read_to_string(session.entry()).unwrap();
    for line in [
        "[Desktop Entry]",
        "Type=Application",
        &format!("Exec={command}"),
        "MimeType=x-scheme-handler/rpin;",
        "NoDisplay=true",
    ] {
        assert!(entry.lines().any(|found| found == line), "{line}\n{entry}");
    }
    let defaults = fs::read_to_string(&session.defaults).unwrap();
    assert_eq!(
        defaults,
        "[Default Applications]\nx-scheme-handler/rpin=rpin-open.desktop\n"
    );

    assert!(session.protocol("install-protocol").status.success());
    assert_eq!(fs::read_to_string(session.entry()).unwrap(), entry);
    assert_eq!(fs::read_to_string(&session.defaults).unwrap(), defaults);
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn linux_protocol_install_keeps_other_associations_and_refuses_a_foreign_handler() {
    let session = DesktopSession::new();
    let existing = "[Added Associations]\ntext/plain=editor.desktop;\n\n[Default Applications]\ntext/html=browser.desktop\n";
    fs::create_dir_all(session.defaults.parent().unwrap()).unwrap();
    fs::write(&session.defaults, existing).unwrap();
    assert!(session.protocol("install-protocol").status.success());
    assert_eq!(
        fs::read_to_string(&session.defaults).unwrap(),
        "[Added Associations]\ntext/plain=editor.desktop;\n\n[Default Applications]\nx-scheme-handler/rpin=rpin-open.desktop\ntext/html=browser.desktop\n"
    );
    fs::remove_file(session.entry()).unwrap();

    let denied = |reason: &str| {
        let output = session.protocol("install-protocol");
        let message = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.code(), Some(31), "{message}");
        assert!(message.contains(reason), "{message}");
    };
    let claimed = format!("{existing}x-scheme-handler/rpin=other.desktop\n");
    fs::write(&session.defaults, &claimed).unwrap();
    denied("other.desktop");
    assert_eq!(fs::read_to_string(&session.defaults).unwrap(), claimed);
    assert!(!session.entry().exists());

    let foreign_entry = "[Desktop Entry]\nType=Application\nExec=/opt/other/rpin-open %u\n";
    fs::write(&session.defaults, existing).unwrap();
    fs::write(session.entry(), foreign_entry).unwrap();
    denied("/opt/other/rpin-open");
    assert_eq!(fs::read_to_string(session.entry()).unwrap(), foreign_entry);
    assert_eq!(fs::read_to_string(&session.defaults).unwrap(), existing);

    // A dotfile-managed association file stays a link to its real file.
    let managed = session.env.root().join("dotfiles-mimeapps.list");
    fs::write(&managed, existing).unwrap();
    fs::remove_file(session.entry()).unwrap();
    fs::remove_file(&session.defaults).unwrap();
    std::os::unix::fs::symlink(&managed, &session.defaults).unwrap();
    assert!(session.protocol("install-protocol").status.success());
    let link = fs::symlink_metadata(&session.defaults).unwrap();
    assert!(link.file_type().is_symlink());
    assert!(
        fs::read_to_string(&managed)
            .unwrap()
            .contains("x-scheme-handler/rpin=rpin-open.desktop")
    );
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn linux_protocol_uninstall_removes_only_what_install_added() {
    let session = DesktopSession::new();
    let run = |verb: &str| {
        let output = session.protocol(verb);
        assert!(
            output.status.success(),
            "{verb}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    run("uninstall-protocol");
    assert!(!session.defaults.exists(), "uninstall created a file");

    let existing = "[Default Applications]\ntext/html=browser.desktop\n\n[Added Associations]\ntext/plain=editor.desktop;\n";
    fs::create_dir_all(session.defaults.parent().unwrap()).unwrap();
    fs::write(&session.defaults, existing).unwrap();
    run("install-protocol");
    run("uninstall-protocol");
    assert!(!session.entry().exists());
    assert_eq!(fs::read_to_string(&session.defaults).unwrap(), existing);

    // A handler the user chose afterwards is theirs to keep.
    run("install-protocol");
    let reassigned =
        format!("{existing}\n[Default Applications]\nx-scheme-handler/rpin=other.desktop\n");
    fs::write(&session.defaults, &reassigned).unwrap();
    run("uninstall-protocol");
    assert!(!session.entry().exists());
    assert_eq!(fs::read_to_string(&session.defaults).unwrap(), reassigned);

    let foreign_entry = "[Desktop Entry]\nType=Application\nExec=/opt/other/rpin-open %u\n";
    fs::write(session.entry(), foreign_entry).unwrap();
    let refused = session.protocol("uninstall-protocol");
    assert_eq!(refused.status.code(), Some(31));
    assert_eq!(fs::read_to_string(session.entry()).unwrap(), foreign_entry);
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn linux_protocol_install_refuses_a_handler_path_that_launchers_cannot_run() {
    let session = DesktopSession::new();
    // xdg-open runs the first word of Exec, and no quoting form works for it and gio alike.
    let tools = session.env.root().join("my tools");
    fs::create_dir(&tools).unwrap();
    let handler = tools.join("rpin-open");
    fs::copy(env!("CARGO_BIN_EXE_rpin-open"), &handler).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_rpin"))
        .arg("install-protocol")
        .env("RPIN_OPEN_EXE", &handler)
        .env("XDG_DATA_HOME", session.env.root().join("data"))
        .env("XDG_CONFIG_HOME", session.env.root().join("config"))
        .output()
        .unwrap();
    let message = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(10), "{message}");
    assert!(message.contains("my tools"), "{message}");
    assert!(!session.entry().exists() && !session.defaults.exists());
}

fn synthetic_png(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    out.extend_from_slice(&13u32.to_be_bytes());
    out.extend_from_slice(b"IHDR");
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
    out
}

fn synthetic_jpeg_with_exif_orientation(width: u16, height: u16, orientation: u16) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x1E];
    out.extend_from_slice(b"Exif\0\0");
    out.extend_from_slice(b"II\x2A\x00\x08\x00\x00\x00");
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&0x0112u16.to_le_bytes());
    out.extend_from_slice(&3u16.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&orientation.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08]);
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&[0x01, 0x01, 0x11, 0x00, 0xFF, 0xD9]);
    out
}

#[test]
fn w3c_media_fragments_mpv_video_opener_and_exif_image_region_bounds() {
    let env = TestEnv::new();
    let media_dir = env.root().join("media");
    fs::create_dir_all(&media_dir).unwrap();
    let fake_mpv = env.root().join("fake-mpv.exe");
    let fake_img_viewer = env.root().join("fake-img-viewer.exe");
    fs::write(&fake_mpv, b"fake mpv").unwrap();
    fs::write(&fake_img_viewer, b"fake image viewer").unwrap();

    let video_path = media_dir.join("atc-troubleshoot.mp4");
    let png_path = media_dir.join("schematic.png");
    let rotated_jpg = media_dir.join("gearbox-mark.jpg");
    let webp_path = media_dir.join("schematic.webp");
    fs::write(&video_path, b"\x00\x00\x00\x18ftypmp42 video").unwrap();
    fs::write(&png_path, synthetic_png(400, 300)).unwrap();
    // Raw sensor 400x300 rotated 90 CW (EXIF orientation 6) -> oriented 300x400
    fs::write(
        &rotated_jpg,
        synthetic_jpeg_with_exif_orientation(400, 300, 6),
    )
    .unwrap();
    fs::write(&webp_path, b"RIFF\0\0\0\0WEBP").unwrap();

    env.run_text(["root", "add", "media", media_dir.to_str().unwrap()]);
    let cap_vid = env.run_json([
        "capture",
        video_path.to_str().unwrap(),
        "--alias",
        "atc-video",
        "--time",
        "02:14,02:28",
        "--json",
    ]);
    assert_eq!(cap_vid["canonical_reference"], "rpin:atc-video#t=134,148");

    // Dry-run open video interval with RPIN_MPV
    let mpv_range_out = Command::new(env!("CARGO_BIN_EXE_rpin"))
        .args(["open", "--dry-run", "rpin:atc-video#t=02:14,02:28"])
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_MPV", &fake_mpv)
        .output()
        .unwrap();
    let mpv_range: Value = serde_json::from_slice(&mpv_range_out.stdout).unwrap();
    assert_eq!(mpv_range["handler"], "mpv");
    assert_eq!(mpv_range["args"][0], "--start=134");
    assert_eq!(mpv_range["args"][1], "--end=148");

    // Dry-run open single video timestamp pauses at frame (`--pause`)
    let mpv_point_out = Command::new(env!("CARGO_BIN_EXE_rpin"))
        .args(["open", "--dry-run", "rpin:atc-video#t=npt:134.5"])
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_MPV", &fake_mpv)
        .output()
        .unwrap();
    let mpv_point: Value = serde_json::from_slice(&mpv_point_out.stdout).unwrap();
    assert_eq!(mpv_point["args"][0], "--start=134.5");
    assert_eq!(mpv_point["args"][1], "--pause");

    // PNG bounds validation (400x300) and RPIN_IMAGE_VIEWER launch plan
    env.run_text([
        "add",
        png_path.to_str().unwrap(),
        "--alias",
        "schematic-png",
    ]);
    env.run_err(
        ["resolve", "rpin:schematic-png#xywh=101,100,300,200"],
        10,
        "invalid_reference",
    );
    let img_plan_out = Command::new(env!("CARGO_BIN_EXE_rpin"))
        .args([
            "open",
            "--dry-run",
            "rpin:schematic-png#xywh=pixel:100,100,300,200",
        ])
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_IMAGE_VIEWER", &fake_img_viewer)
        .output()
        .unwrap();
    let img_plan: Value = serde_json::from_slice(&img_plan_out.stdout).unwrap();
    assert_eq!(img_plan["handler"], "image_viewer");
    assert_eq!(img_plan["args"][0], "--xywh=100,100,300,200");

    // EXIF orientation 6 swaps 400x300 -> 300x400: 300x400 succeeds, 400x300 fails
    env.run_text([
        "add",
        rotated_jpg.to_str().unwrap(),
        "--alias",
        "gearbox-mark",
    ]);
    let resolved_rot = env.run_json(["resolve", "rpin:gearbox-mark#xywh=0,0,300,400"]);
    assert_eq!(resolved_rot["mime"], "image/jpeg");
    env.run_err(
        ["resolve", "rpin:gearbox-mark#xywh=0,0,400,300"],
        10,
        "invalid_reference",
    );

    env.run_text([
        "add",
        webp_path.to_str().unwrap(),
        "--alias",
        "schematic-webp",
    ]);
    env.run_err(
        ["resolve", "rpin:schematic-webp#xywh=0,0,1,1"],
        10,
        "invalid_reference",
    );
}

#[test]
fn batch_resolve_and_mime_detection_report_structured_outcomes() {
    let env = TestEnv::new();
    let docs_dir = env.root().join("docs");
    fs::create_dir_all(&docs_dir).unwrap();
    let pdf = docs_dir.join("plc.pdf");
    let md = docs_dir.join("truth-tables.md");
    fs::write(&pdf, blank_pdf(18)).unwrap();
    fs::write(&md, b"# Okuma Truth Tables\nStep 14\n").unwrap();

    env.run_text(["root", "add", "docs", docs_dir.to_str().unwrap()]);
    env.run_text(["add", pdf.to_str().unwrap(), "--alias", "okuma-plc"]);
    env.run_text(["add", md.to_str().unwrap(), "--alias", "truth-tables"]);

    // `--json` flag is accepted on single resolve
    let single = env.run_json(["resolve", "--json", "rpin:okuma-plc#page=18"]);
    assert_eq!(single["mime"], "application/pdf");

    // Multi-reference batch resolve succeeds with exit code 0 when all references resolve
    let batch_ok = env.run_json([
        "resolve",
        "rpin:okuma-plc#page=18",
        "rpin:truth-tables#L1-L2",
    ]);
    assert_eq!(batch_ok["ok"], true);
    assert_eq!(batch_ok["summary"]["total"], 2);
    assert_eq!(batch_ok["summary"]["resolved"], 2);
    assert_eq!(batch_ok["summary"]["failed"], 0);
    assert_eq!(batch_ok["results"][0]["status"], "ok");
    assert_eq!(batch_ok["results"][0]["mime"], "application/pdf");
    assert_eq!(batch_ok["results"][1]["mime"], "text/markdown");

    // Batch resolve with a failing entry still outputs the full JSON report and exits with the error code
    let mixed_out = env.run([
        "resolve",
        "rpin:okuma-plc#page=18",
        "rpin:nonexistent-manual",
        "rpin:okuma-plc#page=0",
    ]);
    assert_eq!(mixed_out.status.code(), Some(20));
    let mixed_json: Value = serde_json::from_slice(&mixed_out.stdout).unwrap();
    assert_eq!(mixed_json["ok"], false);
    assert_eq!(mixed_json["summary"]["total"], 3);
    assert_eq!(mixed_json["summary"]["resolved"], 1);
    assert_eq!(mixed_json["summary"]["failed"], 2);
    assert_eq!(mixed_json["results"][0]["status"], "ok");
    assert_eq!(mixed_json["results"][1]["status"], "error");
    assert_eq!(mixed_json["results"][1]["error"]["kind"], "unknown_asset");
    assert_eq!(mixed_json["results"][1]["error"]["code"], 20);
    assert_eq!(mixed_json["results"][2]["status"], "error");
    assert_eq!(
        mixed_json["results"][2]["error"]["kind"],
        "invalid_reference"
    );
    assert_eq!(mixed_json["results"][2]["error"]["code"], 10);
}

#[test]
fn quarantined_directory_propagates_to_contained_standalone_files_across_overlapping_roots() {
    let env = TestEnv::new();
    let root_dir = env.root().join("manuals");
    let drop_dir = root_dir.join("vendor-drop");
    let nested_dir = drop_dir.join("rev-a");
    fs::create_dir_all(&nested_dir).unwrap();
    let drop_pdf = nested_dir.join("schematic.pdf");
    let safe_pdf = root_dir.join("safe.pdf");
    fs::write(&drop_pdf, blank_pdf(2)).unwrap();
    fs::write(&safe_pdf, b"%PDF-1.7 safe manual").unwrap();

    env.run_text(["root", "add", "manuals", root_dir.to_str().unwrap()]);
    env.run_text([
        "add",
        drop_dir.to_str().unwrap(),
        "--alias",
        "vendor-drop",
        "--sensitivity",
        "confidential",
        "--license",
        "restricted",
        "--quarantine",
    ]);

    // Register a standalone file inside the quarantined directory without policy flags.
    env.run_text([
        "add",
        drop_pdf.to_str().unwrap(),
        "--alias",
        "drop-schematic",
    ]);
    let lookup = env.run_json(["of", drop_pdf.to_str().unwrap()]);
    assert_eq!(lookup["verification"]["status"], "unhashed");
    let resolved = env.run_json(["resolve", "rpin:drop-schematic#page=2"]);
    assert_eq!(lookup["policy"], resolved["policy"]);
    assert_eq!(resolved["policy"]["quarantine"], true);
    assert_eq!(resolved["policy"]["sensitivity"], "confidential");
    assert_eq!(resolved["policy"]["license"], "restricted");
    let plan = env.run_json(["open", "--dry-run", "rpin:drop-schematic#page=2"]);
    assert_eq!(plan["action"], "reveal_in_file_manager");

    // Overlapping root pointing inside the quarantined folder still inherits quarantine.
    env.run_text(["root", "add", "nested-drop", nested_dir.to_str().unwrap()]);
    env.run_text([
        "add",
        drop_pdf.to_str().unwrap(),
        "--alias",
        "nested-schematic",
    ]);
    let nested_plan = env.run_json(["open", "--dry-run", "rpin:nested-schematic#page=2"]);
    assert_eq!(nested_plan["action"], "reveal_in_file_manager");

    let drawings = nested_dir.join("drawings");
    fs::create_dir(&drawings).unwrap();
    env.run_text(["add", drawings.to_str().unwrap(), "--alias", "drawings"]);
    let loose = drawings.join("note.txt");
    fs::write(&loose, b"unregistered member").unwrap();
    let member = env.run_json(["of", loose.to_str().unwrap()]);
    assert_eq!(member["verification"]["status"], "folder_member");
    assert_eq!(member["policy"], resolved["policy"]);

    // Unrelated file outside the quarantined directory stays unquarantined.
    env.run_text(["add", safe_pdf.to_str().unwrap(), "--alias", "safe-manual"]);
    let safe = env.run_json(["resolve", "rpin:safe-manual"]);
    assert_eq!(safe["policy"]["quarantine"], false);
}

#[test]
fn resolve_healthy_file_succeeds_when_unrelated_strict_asset_is_unreadable() {
    let env = TestEnv::new();
    let root_dir = env.root().join("manuals");
    let locked_dir = root_dir.join("locked");
    fs::create_dir_all(&locked_dir).unwrap();
    let secret_pdf = locked_dir.join("secret.pdf");
    let healthy_pdf = root_dir.join("okuma.pdf");
    fs::write(&secret_pdf, b"%PDF-1.7 confidential drop").unwrap();
    fs::write(&healthy_pdf, blank_pdf(1)).unwrap();

    env.run_text(["root", "add", "manuals", root_dir.to_str().unwrap()]);
    env.run_text([
        "add",
        secret_pdf.to_str().unwrap(),
        "--alias",
        "locked-secret",
        "--sensitivity",
        "confidential",
        "--quarantine",
    ]);
    env.run_text(["add", healthy_pdf.to_str().unwrap(), "--alias", "okuma-ok"]);

    #[cfg(windows)]
    let user = std::env::var("USERNAME").unwrap_or_default();
    #[cfg(windows)]
    let denied = !user.is_empty()
        && Command::new("icacls")
            .args([
                locked_dir.to_str().unwrap(),
                "/deny",
                &format!("{user}:(OI)(CI)(RD)"),
            ])
            .output()
            .is_ok_and(|out| out.status.success());

    let resolved = env.run_json(["resolve", "rpin:okuma-ok#page=1"]);
    assert_eq!(resolved["policy"]["quarantine"], false);
    assert_eq!(resolved["verification"]["state"], "verified");

    #[cfg(windows)]
    if denied {
        let restored = Command::new("icacls")
            .args([locked_dir.to_str().unwrap(), "/remove:d", &user])
            .output()
            .unwrap();
        assert!(restored.status.success(), "{restored:?}");
    }
}

#[cfg(unix)]
#[test]
fn resolves_directory_and_inherits_its_policy_with_search_permission_only() {
    use std::os::unix::fs::PermissionsExt;

    let env = TestEnv::new();
    let root = env.root().join("docs");
    let folder = root.join("archive");
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("notes.txt");
    fs::write(&file, "notes").unwrap();
    env.run_text(["root", "add", "docs", root.to_str().unwrap()]);
    env.run_text([
        "add",
        folder.to_str().unwrap(),
        "--alias",
        "archive",
        "--quarantine",
    ]);
    env.run_text(["add", file.to_str().unwrap(), "--alias", "notes"]);
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o111)).unwrap();
    let result = env.run_json(["resolve", "rpin:archive"]);
    let member = env.run_json(["resolve", "rpin:notes"]);
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(result["entry_kind"], "directory");
    assert_eq!(member["policy"]["quarantine"], true);
}

#[test]
fn quarantine_policy_applies_across_hard_links_and_windows_short_aliases() {
    let env = TestEnv::new();
    let root_dir = env.root().join("manuals");
    fs::create_dir_all(&root_dir).unwrap();
    let long_file = root_dir.join("very-long-quarantined-document.pdf");
    let alias_link = root_dir.join("alternate-hardlink-name.pdf");
    fs::write(&long_file, blank_pdf(1)).unwrap();
    fs::hard_link(&long_file, &alias_link).unwrap();

    env.run_text(["root", "add", "manuals", root_dir.to_str().unwrap()]);
    env.run_text([
        "add",
        alias_link.to_str().unwrap(),
        "--alias",
        "quarantined-link",
        "--sensitivity",
        "confidential",
        "--license",
        "restricted",
        "--quarantine",
    ]);
    env.run_text([
        "add",
        long_file.to_str().unwrap(),
        "--alias",
        "long-name-doc",
    ]);

    // Resolving the other filename pointing to the same underlying file must
    // inherit quarantine and stricter policy even with different spellings and
    // zero symlinks.
    let resolved = env.run_json(["resolve", "rpin:long-name-doc#page=1"]);
    assert_eq!(
        env.run_json(["of", long_file.to_str().unwrap()])["policy"],
        resolved["policy"]
    );
    assert_eq!(resolved["policy"]["quarantine"], true);
    assert_eq!(resolved["policy"]["sensitivity"], "confidential");
    assert_eq!(resolved["policy"]["license"], "restricted");
    let plan = env.run_json(["open", "--dry-run", "rpin:long-name-doc#page=1"]);
    assert_eq!(plan["action"], "reveal_in_file_manager");

    // On Windows volumes with 8.3 short-name generation enabled, also verify an
    // asset stored with a short filename enforces quarantine when resolving the
    // long filename.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;

        let short_out = Command::new("cmd")
            .args(["/D", "/V:OFF", "/C"])
            .raw_arg(r#"for %I in ("%RPIN_LONG_FILE%") do @echo %~snxI"#)
            .env("RPIN_LONG_FILE", &long_file)
            .output()
            .unwrap();
        assert!(
            short_out.status.success(),
            "short-name lookup failed: {}",
            String::from_utf8_lossy(&short_out.stderr)
        );
        let short_name = String::from_utf8_lossy(&short_out.stdout).trim().to_owned();
        assert!(!short_name.is_empty(), "short-name lookup returned no name");
        if !short_name.eq_ignore_ascii_case("very-long-quarantined-document.pdf") {
            let env2 = TestEnv::new();
            env2.run_text(["root", "add", "manuals", root_dir.to_str().unwrap()]);
            env2.run_text([
                "add",
                long_file.to_str().unwrap(),
                "--alias",
                "long-via-short",
            ]);
            // Record a separate quarantined row stored under the 8.3 short name
            // (as could arrive from a manifest) and verify resolution catches it.
            let conn = rusqlite::Connection::open(&env2.db_path).unwrap();
            conn.execute(
                "INSERT INTO assets (asset_id, entry_kind, root_name, relative_path, sensitivity, license, quarantine)
                 VALUES ('01ARZ3NDEKTSV4RRFFQ69G5FAV', 'file', 'manuals', ?1, 'confidential', 'restricted', 1)",
                rusqlite::params![short_name],
            )
            .unwrap();
            let resolved_short = env2.run_json(["resolve", "rpin:long-via-short#page=1"]);
            assert_eq!(resolved_short["policy"]["quarantine"], true);
            let plan_short = env2.run_json(["open", "--dry-run", "rpin:long-via-short#page=1"]);
            assert_eq!(plan_short["action"], "reveal_in_file_manager");
        }
    }
}
fn register_annotation_fixture(env: &TestEnv) -> (PathBuf, String) {
    let pdf = env.root().join("annotation-v1.pdf");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/annotation-v1.pdf"),
        &pdf,
    )
    .unwrap();
    env.run_text(["root", "add", "docs", env.root().to_str().unwrap()]);
    let base = env.run_text(["add", pdf.to_str().unwrap()]);
    (pdf, base)
}

#[test]
fn annotation_fixture_matches_v1_locators() {
    let env = TestEnv::new();
    let (pdf, base) = register_annotation_fixture(&env);
    let marks: [Value; 2] =
        serde_json::from_str(include_str!("fixtures/annotation-v1.json")).unwrap();
    for mark in marks {
        let locator = mark["locator"].as_str().unwrap();
        let link = env.run_text(["capture", pdf.to_str().unwrap(), "--annotation", locator]);
        assert_eq!(
            link,
            format!("{base}#annot={locator}"),
            "{}",
            mark["contents"]
        );
        let resolved = env.run_json(["resolve", &link]);
        assert_eq!(resolved["canonical_reference"], link);
        assert_eq!(resolved["fragment"]["page"], 1);
    }
}

#[cfg(windows)]
#[test]
#[ignore = "requires the patched SumatraPDF viewer and a Windows desktop"]
fn annotation_fixture_round_trips_through_sumatra() {
    let env = TestEnv::new();
    let (_, base) = register_annotation_fixture(&env);
    let viewer = std::env::var_os("RPIN_SUMATRAPDF_ANNOTATIONS").map_or_else(
        || {
            PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
                .join("rpin/SumatraPDF/SumatraPDF.exe")
        },
        PathBuf::from,
    );
    fs::copy(viewer, &env.sumatra_exe)
        .expect("install SumatraPDF for Rootpin or set RPIN_SUMATRAPDF_ANNOTATIONS");
    fs::copy(
        env!("CARGO_BIN_EXE_rpin-open"),
        env.sumatra_exe.with_file_name("rpin-open.exe"),
    )
    .unwrap();
    let status = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("editors/sumatrapdf/test-annotations.ps1"))
        .arg(env!("CARGO_BIN_EXE_rpin"))
        .arg(base)
        .arg(env.root())
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_CLIPBOARD_FILE", env.root().join("clipboard.txt"))
        .env(
            "RPIN_SUMATRAPDF_ANNOTATIONS",
            rpin::registry::canonicalize_clean(&env.sumatra_exe).unwrap(),
        )
        .env("RPIN_NO_GUI_DIALOG", "1")
        .status()
        .unwrap();
    assert!(
        status.success(),
        "Sumatra annotation check failed: {status}"
    );
}

#[test]
fn an_annotation_link_opens_its_page_when_no_viewer_can_select_the_mark() {
    let env = TestEnv::new();
    let (_, base) = register_annotation_fixture(&env);
    let marks: [Value; 2] =
        serde_json::from_str(include_str!("fixtures/annotation-v1.json")).unwrap();
    let locator = marks[0]["locator"].as_str().unwrap();
    let link = format!("{base}#annot={locator}");
    let resolved = env.run_json(["resolve", &link]);
    let path = resolved["location"]["resolved_path"].as_str().unwrap();
    let page = resolved["fragment"]["page"].as_u64().unwrap();

    let empty = env.root().join("empty");
    fs::create_dir(&empty).unwrap();
    let page_viewer = env.root().join("bin").join("zathura");
    fs::write(&page_viewer, b"stub viewer").unwrap();
    let open = |configure: &dyn Fn(&mut Command)| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rpin"));
        command
            .args(["open", "--dry-run", &link])
            .env("RPIN_DB", &env.db_path)
            .env("PATH", &empty)
            .env_remove("RPIN_SUMATRAPDF_ANNOTATIONS");
        for variable in PDF_VIEWER_VARIABLES {
            command.env_remove(variable);
        }
        // Hide viewers installed on the machine running the test.
        for install_root in ["LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)"] {
            command.env(install_root, &empty);
        }
        configure(&mut command);
        command.output().unwrap()
    };
    let plan = |output: Output| -> Value {
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    };

    let selecting = plan(open(&|command| {
        command.env("RPIN_SUMATRAPDF_ANNOTATIONS", &env.sumatra_exe);
    }));
    assert_eq!(selecting["handler"], "sumatrapdf");
    assert_eq!(
        selecting["args"],
        serde_json::json!(["-rpin-annotation", locator, path])
    );

    let paged = plan(open(&|command| {
        command.env("RPIN_ZATHURA", &page_viewer);
    }));
    assert_eq!(paged["handler"], "zathura");
    assert_eq!(
        paged["args"],
        serde_json::json!([format!("--page={page}"), path])
    );

    // A configured annotation viewer that is missing is reported, as for every other viewer.
    let misconfigured = open(&|command| {
        command
            .env("RPIN_SUMATRAPDF_ANNOTATIONS", empty.join("gone.exe"))
            .env("RPIN_ZATHURA", &page_viewer);
    });
    assert_eq!(misconfigured.status.code(), Some(30));
    assert_eq!(open(&|_| {}).status.code(), Some(30));
}

#[test]
fn annotation_links_require_one_saved_match_on_the_specified_page() {
    use lopdf::{Document, Object, dictionary};
    use sha2::{Digest, Sha256};

    let env = TestEnv::new();
    let path = env.root().join("drawing.pdf");
    let write_marks = |count| {
        let mut doc = Document::load_mem(&blank_pdf(2)).unwrap();
        let mut marks = Vec::new();
        for _ in 0..count {
            let id = doc.add_object(dictionary! {
                "Type" => "Annot", "Subtype" => "Square", "NM" => Object::string_literal("mark-1"),
                "Rect" => vec![0.into(), 0.into(), 10.into(), 20.into()],
            });
            marks.push(Object::Reference(id));
        }
        doc.get_dictionary_mut((4, 0))
            .unwrap()
            .set("Annots", Object::Array(marks));
        doc.save(&path).unwrap();
    };
    write_marks(1);
    env.run_text(["root", "add", "docs", env.root().to_str().unwrap()]);
    let digest = format!("{:x}", Sha256::digest(b"Square\0Nmark-1"));
    let capture = |page| {
        vec![
            "capture".to_owned(),
            path.to_str().unwrap().to_owned(),
            "--annotation".to_owned(),
            format!("v1.{page}.{digest}"),
        ]
    };
    env.run_err(capture(1), 22, "missing_file");
    let reference = env.run_text(capture(2));
    let mut markdown = capture(2);
    markdown.push("--markdown".to_owned());
    assert_eq!(
        env.run_text(markdown),
        format!("[drawing.pdf · p. 2 · Square]({reference})")
    );
    assert_eq!(env.run_json(["resolve", &reference])["fragment"]["page"], 2);
    write_marks(2);
    let original_asset = reference.split('#').next().unwrap();
    let mut registry = rpin::registry::Registry::open(&env.db_path).unwrap();
    let parsed = rpin::reference::parse(&reference).unwrap();
    let error = registry.resolve(&parsed).unwrap_err();
    assert!(error.detail.contains("multiple"), "{error}");
    assert!(error.content_change.is_none());
    assert_eq!(
        env.run_json(["revalidate", "--dry-run", "--json", original_asset])["changed"],
        true
    );
    env.run_text(["revalidate", reference.split('#').next().unwrap()]);
    let error = env.run_err(["open", "--dry-run", &reference], 22, "missing_file");
    assert!(error.contains("multiple"), "{error}");
    write_marks(0);
    let error = registry.resolve(&parsed).unwrap_err();
    assert!(
        error.detail.contains("could not be found on page 2"),
        "{error}"
    );
    assert!(error.content_change.is_none());
    env.run_text(["revalidate", reference.split('#').next().unwrap()]);
    env.run_err(["resolve", &reference], 22, "missing_file");
}

#[test]
fn unnamed_annotation_survives_object_renumbering_but_detects_a_moved_mark() {
    use lopdf::{Document, Object, dictionary};
    use sha2::{Digest, Sha256};

    let env = TestEnv::new();
    let path = env.root().join("marks.pdf");
    let save = |object_number, x| {
        let mut doc = Document::load_mem(&blank_pdf(1)).unwrap();
        let id = (object_number, 0);
        doc.set_object(
            id,
            dictionary! {
                "Subtype" => "Square", "Rect" => vec![x, 2.into(), 10.into(), 20.into()],
                "CreationDate" => Object::string_literal("D:20260101"),
            },
        );
        doc.max_id = object_number;
        doc.get_dictionary_mut((3, 0))
            .unwrap()
            .set("Annots", Object::Array(vec![Object::Reference(id)]));
        doc.save(&path).unwrap();
    };
    save(4, 1.5.into());
    env.run_text(["root", "add", "docs", env.root().to_str().unwrap()]);
    let mut hash = Sha256::new();
    hash.update(b"Square\0R");
    for coord in [1.5f32, 2.0, 10.0, 20.0] {
        hash.update(coord.to_be_bytes());
    }
    hash.update(b"D:20260101");
    let id = format!("v1.1.{:x}", hash.finalize());
    let link = env.run_text([
        "capture",
        path.to_str().unwrap(),
        "--alias",
        "marks",
        "--annotation",
        &id,
    ]);
    save(7, 1.5.into());
    let parsed = rpin::reference::parse(&link).unwrap();
    let mut registry = rpin::registry::Registry::open(&env.db_path).unwrap();
    let approval = registry
        .resolve(&parsed)
        .unwrap_err()
        .content_change
        .unwrap();
    assert_eq!(approval.matched_annotation_page(), Some(1));
    let before = env.run_json(["revalidate", "--dry-run", "--json", "marks"]);
    save(7, 3.into());
    registry.accept_content_change(&approval).unwrap();
    let moved = registry.resolve(&parsed).unwrap_err();
    assert!(moved.content_change.is_none());
    assert!(moved.detail.contains("could not be found on page 1"));
    assert_eq!(
        env.run_json(["revalidate", "--dry-run", "--json", "marks"])["previous_sha256"],
        before["previous_sha256"]
    );
    save(7, 1.5.into());
    let approval = registry
        .resolve(&parsed)
        .unwrap_err()
        .content_change
        .unwrap();
    registry.accept_content_change(&approval).unwrap();
    assert_eq!(
        env.run_json(["resolve", &link])["canonical_reference"],
        link
    );
    save(7, 3.into());
    env.run_text(["revalidate", "marks"]);
    env.run_err(["resolve", &link], 22, "missing_file");
}
