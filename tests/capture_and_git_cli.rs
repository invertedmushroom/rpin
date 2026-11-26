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
    vscode_exe: PathBuf,
}

impl TestEnv {
    fn new() -> Self {
        let temp = TempDir::new().expect("create temp dir");
        let db_path = temp.path().join("registry").join("rpin.sqlite3");
        let bin_dir = temp.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let sumatra_exe = bin_dir.join("SumatraPDF.exe");
        let vscode_exe = bin_dir.join("Code.exe");
        fs::write(&sumatra_exe, b"stub sumatrapdf binary").unwrap();
        fs::write(&vscode_exe, b"stub vscode binary").unwrap();
        Self {
            temp,
            db_path,
            sumatra_exe,
            vscode_exe,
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
            .env("RPIN_VSCODE", &self.vscode_exe)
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

fn run_git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .expect("invoke git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn synthetic_png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    bytes.extend_from_slice(&13u32.to_be_bytes());
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
    bytes
}

#[test]
fn root_list_asset_list_and_alias_retirement_work_end_to_end() {
    let env = TestEnv::new();
    let manuals_dir = env.root().join("manuals");
    fs::create_dir_all(&manuals_dir).unwrap();
    let pdf_path = manuals_dir.join("okuma.pdf");
    fs::write(&pdf_path, blank_pdf(10)).unwrap();

    env.run_text(["root", "add", "manuals", manuals_dir.to_str().unwrap()]);

    let roots = env.run_json(["root", "list"]);
    let roots_arr = roots.as_array().unwrap();
    assert_eq!(roots_arr.len(), 1);
    assert_eq!(roots_arr[0]["root"], "manuals");
    assert_eq!(roots_arr[0]["exists"], true);

    let added = env.run_text(["add", pdf_path.to_str().unwrap(), "--alias", "old-okuma"]);
    let asset_id = added.strip_prefix("rpin:").unwrap();

    // Assign a new preferred alias and retire the old alias.
    env.run_text(["alias", asset_id, "okuma-svc"]);
    assert_eq!(
        env.run_text(["alias", "retire", "old-okuma"]),
        "rpin:old-okuma"
    );

    // Resolving via the retired alias still succeeds and flags `deprecated_alias: true`.
    let resolved_retired = env.run_json(["resolve", "rpin:old-okuma#page=10"]);
    assert_eq!(resolved_retired["asset_id"], asset_id);
    assert_eq!(
        resolved_retired["aliases"],
        serde_json::json!(["okuma-svc"])
    );
    assert_eq!(
        resolved_retired["retired_aliases"],
        serde_json::json!(["old-okuma"])
    );
    assert_eq!(resolved_retired["deprecated_alias"], true);

    // Resolving via the active alias does not set `deprecated_alias`.
    let resolved_active = env.run_json(["resolve", "rpin:okuma-svc#page=10"]);
    assert!(resolved_active.get("deprecated_alias").is_none());

    // A retired alias can never be reassigned to another asset.
    let other_pdf = manuals_dir.join("other.pdf");
    fs::write(&other_pdf, b"%PDF-1.7 other").unwrap();
    let other_added = env.run_text(["add", other_pdf.to_str().unwrap()]);
    let other_id = other_added.strip_prefix("rpin:").unwrap();
    env.run_err(["alias", other_id, "old-okuma"], 10, "invalid_reference");

    // `rpin list` prefers the active alias `okuma-svc` for `canonical_reference`.
    let assets = env.run_json(["list"]);
    let assets_arr = assets.as_array().unwrap();
    assert_eq!(assets_arr.len(), 2);
    let okuma_entry = assets_arr
        .iter()
        .find(|item| item["asset_id"] == asset_id)
        .unwrap();
    assert_eq!(okuma_entry["canonical_reference"], "rpin:okuma-svc");
    assert_eq!(okuma_entry["aliases"], serde_json::json!(["okuma-svc"]));
    assert_eq!(
        okuma_entry["retired_aliases"],
        serde_json::json!(["old-okuma"])
    );
}

#[test]
fn capture_reuses_existing_assets_preserves_quarantine_and_detects_enclosing_folder_assets() {
    let env = TestEnv::new();
    let jobs_dir = env.root().join("jobs");
    let photos_dir = jobs_dir.join("repair-2026-10").join("photos");
    fs::create_dir_all(&photos_dir).unwrap();
    let photo = photos_dir.join("žica 038.png");
    fs::write(&photo, synthetic_png(400, 300)).unwrap();

    let drop_pdf = jobs_dir.join("vendor.pdf");
    fs::write(&drop_pdf, blank_pdf(7)).unwrap();

    env.run_text(["root", "add", "jobs", jobs_dir.to_str().unwrap()]);

    // 1. Capture `vendor.pdf` with `--quarantine` and `--alias vendor-pdf`.
    let cap1 = env.run_text([
        "capture",
        drop_pdf.to_str().unwrap(),
        "--alias",
        "vendor-pdf",
        "--quarantine",
        "--page",
        "3",
    ]);
    assert_eq!(cap1, "rpin:vendor-pdf#page=3");

    // Re-capturing `vendor.pdf` without policy flags must reuse the asset and NOT clear `quarantine`!
    let cap2 = env.run_text([
        "capture",
        drop_pdf.to_str().unwrap(),
        "--page",
        "7",
        "--markdown",
    ]);
    assert_eq!(cap2, "[vendor.pdf](rpin:vendor-pdf#page=7)");

    let resolved_vendor = env.run_json(["resolve", "rpin:vendor-pdf"]);
    assert_eq!(
        resolved_vendor["policy"]["quarantine"], true,
        "re-capturing an asset must never silently clear quarantine"
    );

    // 2. Register `repair-2026-10/photos` as a folder asset, then capture a file inside it:
    //    - With `--folder-member`, capture addresses the file through the enclosing folder asset
    //      without registering a standalone file asset (`verification.state: "folder_member"`).
    //    - By default (without `--folder-member`), capture gives the individually captured file
    //      its own standalone file asset identity and recorded SHA-256 fingerprint (`verification.state: "verified"`).
    env.run_text([
        "add",
        photos_dir.to_str().unwrap(),
        "--alias",
        "repair-2026-10-photos",
    ]);

    let cap_photo_member = env.run_text([
        "capture",
        photo.to_str().unwrap(),
        "--folder-member",
        "--xywh",
        "10,20,300,200",
        "--markdown",
    ]);
    assert_eq!(
        cap_photo_member,
        "[žica 038.png](rpin:repair-2026-10-photos/%C5%BEica%20038.png#xywh=10,20,300,200)"
    );

    // Verify `rpin list` still has only 2 registered assets after `--folder-member` capture.
    let list_before_standalone = env.run_json(["list"]);
    assert_eq!(list_before_standalone.as_array().unwrap().len(), 2);

    // Default `rpin capture <file>` inside a registered folder creates a standalone file asset.
    let cap_photo_standalone = env.run_json([
        "capture",
        photo.to_str().unwrap(),
        "--alias",
        "wire-038-photo",
        "--xywh",
        "10,20,300,200",
        "--json",
    ]);
    assert_eq!(cap_photo_standalone["created"], true);
    assert_eq!(
        cap_photo_standalone["canonical_reference"],
        "rpin:wire-038-photo#xywh=10,20,300,200"
    );
    let resolved_standalone = env.run_json(["resolve", "rpin:wire-038-photo"]);
    assert_eq!(resolved_standalone["verification"]["state"], "verified");

    let list_after_standalone = env.run_json(["list"]);
    assert_eq!(list_after_standalone.as_array().unwrap().len(), 3);
}

#[test]
fn standalone_capture_persists_content_fingerprint_before_reporting_success() {
    let env = TestEnv::new();
    let root = env.root().join("docs");
    fs::create_dir_all(&root).unwrap();
    let file = root.join("same-size.txt");
    fs::write(&file, b"first").unwrap();
    env.run_text(["root", "add", "docs", root.to_str().unwrap()]);
    env.run_text(["capture", file.to_str().unwrap(), "--alias", "same-size"]);
    fs::write(&file, b"other").unwrap();
    let open_error = env.run_err(["open", "--dry-run", "rpin:same-size"], 22, "missing_file");
    let capture_error = env.run_err(
        [
            "capture",
            file.to_str().unwrap(),
            "--alias",
            "unused",
            "--title",
            "Rejected",
        ],
        22,
        "missing_file",
    );
    let assets = env.run_json(["list"]);
    let id = assets[0]["asset_id"].as_str().unwrap();
    for message in [open_error, capture_error] {
        assert!(
            message.contains(&format!("rpin revalidate {id}")),
            "{message}"
        );
    }
    assert_eq!(assets[0]["aliases"], serde_json::json!(["same-size"]));
    assert!(assets[0]["title"].is_null());
    assert_eq!(
        env.run_json(["history", "--json"])
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

fn commit_all(repo: &Path, message: &str) -> String {
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-m", message]);
    run_git(repo, &["rev-parse", "HEAD"])
}

#[test]
fn git_pinned_text_accepts_crlf_and_keeps_the_raw_working_fingerprint() {
    use sha2::{Digest, Sha256};

    let env = TestEnv::new();
    let repo = env.root().join("repo");
    fs::create_dir(&repo).unwrap();
    run_git(&repo, &["init"]);
    run_git(&repo, &["config", "user.email", "test@example.com"]);
    run_git(&repo, &["config", "user.name", "Test User"]);
    run_git(&repo, &["config", "core.autocrlf", "true"]);
    let file = repo.join("notes.md");
    let working = b"first\r\nsecond\r\n";
    let committed = b"first\nsecond\n";
    fs::write(&file, working).unwrap();
    let commit = commit_all(&repo, "Record notes");
    assert_eq!(run_git(&repo, &["status", "--porcelain"]), "");
    env.run_text(["root", "add", "repo", repo.to_str().unwrap()]);
    let pinned = env.run_text([
        "capture",
        file.to_str().unwrap(),
        "--pin-git",
        "--lines",
        "2",
    ]);
    let (unpinned, revision) = pinned.split_once('@').unwrap();
    assert_eq!(revision, format!("{commit}#L2"));
    for (reference, bytes) in [
        (pinned.as_str(), committed.as_slice()),
        (unpinned, working.as_slice()),
    ] {
        let verification = &env.run_json(["resolve", reference])["verification"];
        assert_eq!(
            verification["sha256"],
            format!("{:x}", Sha256::digest(bytes))
        );
        assert_eq!(verification["size_bytes"], bytes.len());
    }
    let plan = env.run_json(["open", "--dry-run", &pinned]);
    fs::write(&file, b"first\r\nsecond\n").unwrap();
    assert_eq!(
        env.run_text([
            "capture",
            file.to_str().unwrap(),
            "--rev",
            &commit,
            "--lines",
            "2"
        ]),
        pinned
    );
    assert_eq!(
        env.run_json(["of", file.to_str().unwrap()])["verification"]["status"],
        "hash_mismatch"
    );
    for edited in [
        b"First\r\nsecond\r\n".as_slice(),
        b"first\r\nsecond",
        b"first\r\r\nsecond\r\n",
        b"first\r\nsecond \r\n",
    ] {
        fs::write(&file, edited).unwrap();
        env.run_err(
            ["capture", file.to_str().unwrap(), "--rev", &commit],
            22,
            "missing_file",
        );
    }
    assert_eq!(env.run_json(["open", "--dry-run", &pinned]), plan);
    assert_eq!(env.run_json(["history"]).as_array().unwrap().len(), 2);
}

#[test]
fn git_pinned_capture_respects_text_and_binary_boundaries() {
    let env = TestEnv::new();
    let repo = env.root().join("repo");
    let folder = repo.join("docs");
    fs::create_dir_all(&folder).unwrap();
    run_git(&repo, &["init"]);
    run_git(&repo, &["config", "user.email", "test@example.com"]);
    run_git(&repo, &["config", "user.name", "Test User"]);
    run_git(&repo, &["config", "core.autocrlf", "false"]);
    fs::write(
        repo.join(".gitattributes"),
        b"raw.txt -text\nlegacy.txt text eol=crlf\n",
    )
    .unwrap();
    let legacy = folder.join("legacy.txt");
    fs::write(&legacy, b"caf\xe9\r\nnext\r\n").unwrap();
    let strict = [
        ("drawing.pdf", b"one\ntwo".as_slice()),
        ("raw.txt", b"one\ntwo"),
        ("payload.txt", b"one\0\ntwo"),
    ];
    for (name, bytes) in strict {
        fs::write(folder.join(name), bytes).unwrap();
    }
    let commit = commit_all(&repo, "Text and binary fixtures");
    env.run_text(["root", "add", "repo", repo.to_str().unwrap()]);
    env.run_text(["add", folder.to_str().unwrap(), "--alias", "docs"]);
    assert_eq!(
        env.run_text([
            "capture",
            legacy.to_str().unwrap(),
            "--folder-member",
            "--rev",
            &commit,
            "--lines",
            "2"
        ]),
        format!("rpin:docs@{commit}/legacy.txt#L2"),
    );
    for (name, bytes) in strict {
        let file = folder.join(name);
        let reference = env.run_text(["capture", file.to_str().unwrap(), "--pin-git"]);
        let mut changed = bytes.to_vec();
        changed.insert(bytes.iter().position(|b| *b == b'\n').unwrap(), b'\r');
        fs::write(&file, changed).unwrap();
        env.run_err(
            ["capture", file.to_str().unwrap(), "--pin-git"],
            22,
            "missing_file",
        );
        if name == "drawing.pdf" {
            env.run_err(["resolve", &reference], 22, "missing_file");
        }
    }
}

#[test]
fn quarantined_pins_are_denied_before_git_starts() {
    let env = TestEnv::new();
    let repo = env.root().join("repo");
    let docs = repo.join("docs");
    let file = docs.join("steps.txt");
    fs::create_dir_all(&docs).unwrap();
    fs::write(&file, b"one\ntwo\n").unwrap();
    run_git(&repo, &["init"]);
    run_git(&repo, &["config", "user.email", "test@example.com"]);
    run_git(&repo, &["config", "user.name", "Test User"]);
    let commit = commit_all(&repo, "fixture");
    env.run_text(["root", "add", "repo", repo.to_str().unwrap()]);
    env.run_text(["add", docs.to_str().unwrap(), "--alias", "docs"]);
    env.run_text(["add", file.to_str().unwrap(), "--alias", "steps"]);
    let pinned = format!("rpin:steps@{commit}#L1");
    let member = format!("rpin:docs@{commit}/steps.txt#L1");
    let trace = env.root().join("git.trace");
    let clipboard = env.root().join("clipboard.txt");
    fs::write(&clipboard, "previous").unwrap();
    let run = |args: &[&str]| {
        fs::write(&trace, b"").unwrap();
        Command::new(env!("CARGO_BIN_EXE_rpin"))
            .args(args)
            .env("RPIN_DB", &env.db_path)
            .env("RPIN_CLIPBOARD_FILE", &clipboard)
            .env("GIT_TRACE", &trace)
            .output()
            .unwrap()
    };
    assert!(run(&["resolve", &pinned]).status.success());
    assert!(fs::metadata(&trace).unwrap().len() > 0);

    env.run_text(["policy", "docs", "--quarantine"]);
    let new_file = docs.join("new.txt");
    fs::write(&new_file, b"new").unwrap();
    let external = repo.join("other.txt");
    fs::write(&external, b"other").unwrap();
    for args in [
        &["resolve", pinned.as_str()][..],
        &["open", "--dry-run", &member],
        &["capture", new_file.to_str().unwrap(), "--pin-git", "--copy"],
        &[
            "capture",
            file.to_str().unwrap(),
            "--folder-member",
            "--rev",
            &commit,
        ],
        &[
            "capture",
            external.to_str().unwrap(),
            "--pin-git",
            "--quarantine",
        ],
    ] {
        let output = run(args);
        assert!(
            fs::read(&trace).unwrap().is_empty(),
            "Git ran during {args:?}"
        );
        assert_eq!(output.status.code(), Some(31));
        assert!(String::from_utf8_lossy(&output.stderr).contains("policy_denied"));
    }
    assert_eq!(env.run_json(["history"]).as_array().unwrap().len(), 0);
    assert_eq!(env.run_json(["list"]).as_array().unwrap().len(), 2);
    assert_eq!(fs::read_to_string(clipboard).unwrap(), "previous");
}

fn assert_pinned_line_plan(
    env: &TestEnv,
    reference: &str,
    commit: &str,
    resolved: &Value,
) -> Value {
    let plan = env.run_json(["open", "--dry-run", reference]);
    assert_eq!(plan["action"], "viewer");
    assert_eq!(plan["handler"], "vscode");
    assert_eq!(resolved["verification"]["state"], "git_blob");
    assert_eq!(plan["args"][0], resolved["verification"]["repository_path"]);
    assert_eq!(plan["args"][2], "--file-uri");
    let uri = plan["args"][3].as_str().unwrap();
    assert!(uri.starts_with("git:/") && uri.contains(commit) && uri.ends_with("#rpin-L2-L5"));
    plan
}

#[test]
fn vscode_handler_and_git_revision_pinning_enforce_commit_integrity_and_line_bounds() {
    let env = TestEnv::new();
    let plc_root = env.root().join("plc");
    let repo_dir = plc_root.join("machine-17");
    let ladder_dir = repo_dir.join("ladder");
    fs::create_dir_all(&ladder_dir).unwrap();

    let st_file = ladder_dir.join("main.st");
    let v1_content =
        "PROGRAM Main\nVAR\n  spindle_ok : BOOL;\nEND_VAR\nspindle_ok := TRUE;\nEND_PROGRAM\n";
    fs::write(&st_file, v1_content).unwrap();

    // Initialize Git repository inside the `plc` storage root.
    run_git(&repo_dir, &["init"]);
    run_git(&repo_dir, &["config", "user.email", "test@example.com"]);
    run_git(&repo_dir, &["config", "user.name", "Test User"]);
    let commit1_full = commit_all(&repo_dir, "Initial PLC program");
    let commit1_short = &commit1_full[..7];

    // Also create a tag named `deadbeef` (8 hex chars) to verify tag/branch names are never accepted as revisions.
    run_git(&repo_dir, &["tag", "deadbeef"]);

    env.run_text(["root", "add", "plc", plc_root.to_str().unwrap()]);

    // Capture with `--pin-git` and `--lines 2-5`.
    let captured = env.run_text([
        "capture",
        st_file.to_str().unwrap(),
        "--alias",
        "machine-17-ladder",
        "--pin-git",
        "--lines",
        "2-5",
    ]);
    assert_eq!(
        captured,
        format!("rpin:machine-17-ladder@{commit1_full}#L2-L5")
    );
    // Later captures must still use the registered root containing the Git repository.
    env.run_text(["root", "add", "ladder", ladder_dir.to_str().unwrap()]);

    // Resolve using the 7-char abbreviated commit prefix.
    let short_ref = format!("rpin:machine-17-ladder@{commit1_short}#L2-L5");
    let resolved = env.run_json(["resolve", &short_ref]);
    assert_eq!(
        resolved["canonical_reference"],
        format!("rpin:machine-17-ladder@{commit1_full}#L2-L5")
    );
    assert_eq!(resolved["verification"]["revision"], commit1_full);
    assert_eq!(
        resolved["fragment"],
        serde_json::json!({ "type": "lines", "start": 2, "end": 5 })
    );

    let plan = assert_pinned_line_plan(&env, &short_ref, &commit1_full, &resolved);

    // Tag named `deadbeef` must NOT resolve as a commit hash unless the commit OID actually starts with `deadbeef`.
    if !commit1_full.starts_with("deadbeef") {
        env.run_err(
            ["resolve", "rpin:machine-17-ladder@deadbeef#L1-L2"],
            22,
            "missing_file",
        );
    }

    // Out-of-bounds line range (`#L2-L50` on a 6-line file) must fail with `missing_file` (22).
    env.run_err(
        [
            "resolve",
            &format!("rpin:machine-17-ladder@{commit1_short}#L2-L50"),
        ],
        22,
        "missing_file",
    );

    // PDF page selector on a `.st` code file must fail with `unsupported_fragment` (11).
    env.run_err(
        ["open", "--dry-run", "rpin:machine-17-ladder#page=1"],
        11,
        "unsupported_fragment",
    );

    // Old line bounds and bytes belong to the commit, even after all those working lines disappear.
    fs::write(&st_file, "one line\n").unwrap();
    assert_eq!(env.run_json(["open", "--dry-run", &short_ref]), plan);
    env.run_err(
        [
            "capture",
            st_file.to_str().unwrap(),
            "--pin-git",
            "--lines",
            "1",
        ],
        22,
        "missing_file",
    );
    let v2_content = "// Added header line 1\n// Added header line 2\nPROGRAM Main\nVAR\n  spindle_ok : BOOL;\nEND_VAR\nspindle_ok := FALSE;\nEND_PROGRAM\n";
    fs::write(&st_file, v2_content).unwrap();
    env.run_err(
        [
            "resolve",
            &format!("rpin:machine-17-ladder@{commit1_short}#L8"),
        ],
        22,
        "missing_file",
    );

    // Commit v2 and verify a reference pinned to `commit2` resolves and opens cleanly!
    let commit2_full = commit_all(&repo_dir, "Update spindle logic");
    let captured_v2 = env.run_text([
        "capture",
        st_file.to_str().unwrap(),
        "--pin-git",
        "--lines",
        "3-8",
    ]);
    assert_eq!(
        captured_v2,
        format!("rpin:machine-17-ladder@{commit2_full}#L3-L8")
    );
    let resolved_v2 = env.run_json(["resolve", &captured_v2]);
    assert_eq!(resolved_v2["verification"]["revision"], commit2_full);
    env.run_err(["resolve", "rpin:machine-17-ladder"], 22, "missing_file");
}

#[test]
fn unpinned_text_links_open_the_working_file_at_the_first_selected_line() {
    let env = TestEnv::new();
    let file = env.root().join("main.st");
    fs::write(&file, "PROGRAM Main\nVAR\nEND_VAR\n").unwrap();
    env.run_text(["root", "add", "plc", env.root().to_str().unwrap()]);
    env.run_text(["add", file.to_str().unwrap(), "--alias", "ladder"]);
    let path = env.run_json(["resolve", "rpin:ladder"])["location"]["resolved_path"].clone();
    let path = path.as_str().unwrap();

    let whole_file = env.run_json(["open", "--dry-run", "rpin:ladder"]);
    assert_eq!(whole_file["handler"], "vscode");
    assert_eq!(
        whole_file["args"],
        serde_json::json!(["--reuse-window", path])
    );
    let lines = env.run_json(["open", "--dry-run", "rpin:ladder#L2-L3"]);
    assert_eq!(
        lines["args"],
        serde_json::json!(["--reuse-window", "--goto", format!("{path}:2:1")])
    );
    env.run_err(
        ["open", "--dry-run", "rpin:ladder#L2-L4"],
        22,
        "missing_file",
    );
}

#[test]
fn pinned_folder_member_reads_committed_lines_and_honors_quarantine() {
    let env = TestEnv::new();
    let repo = env.root().join("repo");
    let folder = repo.join("manuals");
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("steps.md");
    fs::write(&file, b"one\ntwo\n").unwrap();
    run_git(&repo, &["init"]);
    run_git(&repo, &["config", "user.email", "test@example.com"]);
    run_git(&repo, &["config", "user.name", "Test User"]);
    let commit = commit_all(&repo, "Record steps");
    env.run_text(["root", "add", "test", repo.to_str().unwrap()]);
    env.run_text(["add", folder.to_str().unwrap(), "--alias", "manuals"]);
    fs::write(&file, b"updated").unwrap();
    let reference = format!("rpin:manuals@{commit}/steps.md#L2");
    let resolved = env.run_json(["resolve", &reference]);
    assert_eq!(resolved["verification"]["state"], "git_blob");
    env.run_text(["policy", "manuals", "--quarantine"]);
    env.run_err(["open", "--dry-run", &reference], 31, "policy_denied");
    let manager = env.sumatra_exe.to_str().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_rpin"))
        .args(["open", "--dry-run", "rpin:manuals/steps.md"])
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_FILE_MANAGER", manager)
        .output()
        .unwrap();
    assert!(result.status.success());
    let plan: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(plan["action"], "reveal_in_file_manager");
}

#[test]
fn capture_succeeds_for_unchanged_file_dated_before_1970() {
    use std::time::{Duration, UNIX_EPOCH};

    let env = TestEnv::new();
    let docs_dir = env.root().join("docs");
    fs::create_dir_all(&docs_dir).unwrap();
    let archive_txt = docs_dir.join("legacy-1969.txt");
    fs::write(&archive_txt, b"line 1\nline 2\n").unwrap();

    let pre_epoch = UNIX_EPOCH
        .checked_sub(Duration::from_secs(86_400))
        .expect("1969-12-31 must be representable in SystemTime");
    let file = fs::File::options().write(true).open(&archive_txt).unwrap();
    if file.set_modified(pre_epoch).is_err() {
        return;
    }
    drop(file);

    env.run_text(["root", "add", "docs", docs_dir.to_str().unwrap()]);
    let captured = env.run_json([
        "capture",
        archive_txt.to_str().unwrap(),
        "--alias",
        "legacy-1969",
        "--lines",
        "1-2",
        "--json",
    ]);
    assert_eq!(captured["created"], true);
    assert_eq!(captured["canonical_reference"], "rpin:legacy-1969#L1-L2");

    let history = env.run_json(["history", "--asset", "legacy-1969"]);
    assert_eq!(history.as_array().unwrap().len(), 1);
    let resolved = env.run_json(["resolve", "rpin:legacy-1969#L1-L2"]);
    assert_eq!(resolved["verification"]["state"], "verified");
}
