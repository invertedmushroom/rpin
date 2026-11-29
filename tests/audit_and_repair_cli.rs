use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use rpin::application::{Application, TrackRootRequest};
use serde_json::Value;
use tempfile::TempDir;

#[path = "support/pdf.rs"]
mod pdf;
use pdf::blank_pdf;

struct TestEnv {
    temp: TempDir,
    db_path: PathBuf,
    clipboard_file: PathBuf,
}

impl TestEnv {
    fn new() -> Self {
        let temp = TempDir::new().expect("create temp dir");
        let db_path = temp.path().join("registry").join("rpin.sqlite3");
        let clipboard_file = temp.path().join("clipboard.txt");
        Self {
            temp,
            db_path,
            clipboard_file,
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
            .env("RPIN_CLIPBOARD_FILE", &self.clipboard_file)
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
fn missing_pdf_page_never_reaches_capture_history_clipboard_or_viewer() {
    let env = TestEnv::new();
    let file = env.root().join("manual.pdf");
    fs::write(&file, blank_pdf(1)).unwrap();
    env.run_text(["root", "add", "docs", env.root().to_str().unwrap()]);
    fs::write(&env.clipboard_file, "previous link").unwrap();

    let error = env.run_err(
        [
            "capture",
            file.to_str().unwrap(),
            "--alias",
            "manual",
            "--page",
            "2",
            "--copy",
        ],
        22,
        "missing_file",
    );
    assert!(error.contains("page 2"), "{error}");
    assert!(error.contains("1 page"), "{error}");
    assert_eq!(env.run_json(["history"]), serde_json::json!([]));
    assert_eq!(
        fs::read_to_string(&env.clipboard_file).unwrap(),
        "previous link"
    );
    env.run_err(["resolve", "rpin:manual"], 20, "unknown_asset");

    env.run_text([
        "capture",
        file.to_str().unwrap(),
        "--alias",
        "manual",
        "--page",
        "1",
    ]);
    assert_eq!(
        env.run_err(
            ["open", "--dry-run", "rpin:manual#page=2"],
            22,
            "missing_file"
        ),
        error
    );
}

#[test]
fn pdf_page_bounds_use_physical_pages_and_require_a_readable_tree() {
    let env = TestEnv::new();
    let file = env.root().join("manual.pdf");
    let capture = || {
        env.run_err(
            ["capture", file.to_str().unwrap(), "--page", "2"],
            22,
            "missing_file",
        )
    };
    env.run_text(["root", "add", "docs", env.root().to_str().unwrap()]);
    let pdf = String::from_utf8(blank_pdf(1))
        .unwrap()
        .replace("/Count 1", "/Count 9");
    fs::write(&file, pdf).unwrap();
    assert!(capture().contains("1 page"));
    fs::write(&file, b"unreadable PDF").unwrap();
    assert!(capture().contains("cannot verify PDF page 2"));
    env.run_text(["capture", file.to_str().unwrap()]);
}

#[test]
fn confirmation_applies_only_to_the_file_version_shown() {
    let env = TestEnv::new();
    let file = env.root().join("manual.pdf");
    fs::write(&file, blank_pdf(2)).unwrap();
    env.run_text(["root", "add", "docs", env.root().to_str().unwrap()]);
    let reference = env.run_text([
        "capture",
        file.to_str().unwrap(),
        "--alias",
        "manual",
        "--page",
        "2",
    ]);
    let mismatch = || {
        rpin::open_with_db(&env.db_path, &reference, true)
            .unwrap_err()
            .content_change
            .expect("the GUI can offer this specific version")
    };
    fs::write(&file, blank_pdf(3)).unwrap();
    let first = mismatch();
    fs::write(&file, blank_pdf(4)).unwrap();
    let mut registry = rpin::registry::Registry::open(&env.db_path).unwrap();
    registry.accept_content_change(&first).unwrap();
    let second = mismatch();
    assert_ne!(first, second);
    // A concurrent acceptance changes the baseline, even if the observed bytes return.
    env.run_text(["revalidate", "manual"]);
    fs::write(&file, blank_pdf(3)).unwrap();
    registry.accept_content_change(&first).unwrap();
    let pending = mismatch();
    // A remapped root can contain identical bytes at a different displayed path.
    let moved = env.root().join("remapped");
    fs::create_dir(&moved).unwrap();
    fs::copy(&file, moved.join("manual.pdf")).unwrap();
    env.run_text([
        "root",
        "add",
        "docs",
        moved.to_str().unwrap(),
        "--allow-remap",
    ]);
    registry.accept_content_change(&pending).unwrap();
    let remapped = mismatch();
    assert_ne!(remapped.path(), pending.path());
    registry.accept_content_change(&remapped).unwrap();
    assert_eq!(
        env.run_json(["resolve", &reference])["canonical_reference"],
        reference
    );
}

#[test]
fn failed_capture_history_insert_rolls_back_registration() {
    let env = TestEnv::new();
    let file = env.root().join("manual.txt");
    fs::write(&file, b"manual").unwrap();
    env.run_text(["root", "add", "docs", env.root().to_str().unwrap()]);
    let db = rusqlite::Connection::open(&env.db_path).unwrap();
    db.execute_batch("CREATE TRIGGER fail_history BEFORE INSERT ON capture_history BEGIN SELECT RAISE(ABORT, 'history unavailable'); END;").unwrap();
    let args = [
        "capture",
        file.to_str().unwrap(),
        "--alias",
        "manual",
        "--copy",
        "--json",
    ];
    let error = env.run_err(args, 40, "storage_error");
    assert!(error.contains("history unavailable"), "{error}");
    assert!(!error.contains("Capture saved") && !error.contains("history copy"));
    assert_eq!(env.run_json(["list"]), serde_json::json!([]));
    assert!(!env.clipboard_file.exists());
    db.execute_batch("DROP TRIGGER fail_history").unwrap();
    assert_eq!(env.run_json(args)["created"], true);
}

#[test]
fn track_root_request_exposes_one_reusable_application_operation() {
    let env = TestEnv::new();
    let folder = env.root().join("Machine Documents");
    let capture_file = folder.join("manual.pdf");
    fs::create_dir_all(&folder).unwrap();
    fs::write(&capture_file, b"manual").unwrap();

    let mut request = TrackRootRequest::draft(&folder);
    assert_eq!(request.name, "machine-documents");
    request.name = "manuals".to_owned();
    request.tags = vec!["service".to_owned(), "machine-17".to_owned()];
    request.must_contain = Some(capture_file);

    let tracked = Application::new(&env.db_path)
        .track_root_request(&request)
        .unwrap();
    assert_eq!(tracked.file_name().unwrap(), "Machine Documents");

    let roots = env.run_json(["root", "list"]);
    assert_eq!(roots[0]["root"], "manuals");
    assert_eq!(
        roots[0]["tags"],
        serde_json::json!(["machine-17", "service"])
    );
}

#[test]
fn track_root_request_rejects_a_folder_that_does_not_contain_the_trigger_file() {
    let env = TestEnv::new();
    let folder = env.root().join("chosen");
    let outside_file = env.root().join("outside").join("manual.pdf");
    fs::create_dir_all(&folder).unwrap();
    fs::create_dir_all(outside_file.parent().unwrap()).unwrap();
    fs::write(&outside_file, b"manual").unwrap();

    let mut request = TrackRootRequest::draft(&folder);
    request.name = "chosen".to_owned();
    request.must_contain = Some(outside_file);
    let error = Application::new(&env.db_path)
        .track_root_request(&request)
        .unwrap_err();
    assert_eq!(error.kind, rpin::reference::ErrorKind::InvalidReference);
    assert_eq!(env.run_json(["root", "list"]), serde_json::json!([]));
}

#[test]
fn capture_json_clipboard_copy_and_windowless_rpin_open_capture_work_end_to_end() {
    let env = TestEnv::new();
    let manuals_dir = env.root().join("manuals");
    fs::create_dir_all(&manuals_dir).unwrap();
    let pdf = manuals_dir.join("spindle.pdf");
    fs::write(&pdf, blank_pdf(142)).unwrap();

    env.run_text(["root", "add", "manuals", manuals_dir.to_str().unwrap()]);

    // First capture creates the asset (`created: true`) and copies the Markdown link to the clipboard.
    let first = env.run_json([
        "capture",
        pdf.to_str().unwrap(),
        "--alias",
        "spindle-svc",
        "--page",
        "42",
        "--markdown",
        "--json",
        "--copy",
    ]);
    assert_eq!(first["schema_version"], 1);
    assert_eq!(first["created"], true);
    assert_eq!(first["canonical_reference"], "rpin:spindle-svc#page=42");
    assert_eq!(
        first["markdown_link"],
        "[spindle.pdf](rpin:spindle-svc#page=42)"
    );
    let clip_contents = fs::read_to_string(&env.clipboard_file).unwrap();
    assert_eq!(clip_contents, "[spindle.pdf](rpin:spindle-svc#page=42)");

    // Second capture reuses the existing asset (`created: false`) and copies the plain URI.
    let second = env.run_json([
        "capture",
        pdf.to_str().unwrap(),
        "--page",
        "100",
        "--json",
        "--copy",
    ]);
    assert_eq!(second["created"], false);
    assert_eq!(second["asset_id"], first["asset_id"]);
    assert_eq!(second["canonical_reference"], "rpin:spindle-svc#page=100");
    let clip_contents_2 = fs::read_to_string(&env.clipboard_file).unwrap();
    assert_eq!(clip_contents_2, "rpin:spindle-svc#page=100");

    // Windowless `rpin-open capture` (used by Explorer context menu and SumatraPDF ExternalViewers)
    // copies to the clipboard silently without stdout noise.
    let windowless = Command::new(env!("CARGO_BIN_EXE_rpin-open"))
        .args([
            "capture",
            pdf.to_str().unwrap(),
            "--page",
            "142",
            "--markdown",
            "--copy",
        ])
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_CLIPBOARD_FILE", &env.clipboard_file)
        .env("RPIN_NO_GUI_DIALOG", "1")
        .output()
        .unwrap();
    assert_eq!(windowless.status.code(), Some(0));
    let clip_contents_3 = fs::read_to_string(&env.clipboard_file).unwrap();
    assert_eq!(clip_contents_3, "[spindle.pdf](rpin:spindle-svc#page=142)");

    let history = env.run_json(["history", "--asset", "spindle-svc"]);
    let events = history.as_array().unwrap();
    assert_eq!(events.len(), 3);
    assert_eq!(
        events[0]["canonical_reference"],
        "rpin:spindle-svc#page=142"
    );
    assert_eq!(events[0]["source"], "windowless");
    assert_eq!(events[0]["copied_form"], "markdown");
    assert_eq!(events[1]["source"], "cli");
    assert_eq!(events[1]["copied_form"], "uri");
    assert_eq!(events[2]["asset_created"], true);
    assert_eq!(events[2]["source"], "cli");

    // When `rpin-open capture` fails (e.g. file outside any registered root), it exits with 21
    // and appends the error to `rpin-open.log`.
    let outside_file = env.root().join("unmapped.pdf");
    fs::write(&outside_file, b"%PDF-1.7 outside").unwrap();
    let failed_gui = Command::new(env!("CARGO_BIN_EXE_rpin-open"))
        .args(["capture", outside_file.to_str().unwrap(), "--copy"])
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_CLIPBOARD_FILE", &env.clipboard_file)
        .env("RPIN_NO_GUI_DIALOG", "1")
        .output()
        .unwrap();
    assert_eq!(failed_gui.status.code(), Some(21));
    let log_path = env.db_path.parent().unwrap().join("rpin-open.log");
    let log_text = fs::read_to_string(&log_path).unwrap();
    assert!(log_text.contains("unmapped_root:"), "log: {log_text}");
}

#[test]
fn capture_history_survives_a_later_clipboard_failure() {
    let env = TestEnv::new();
    let manuals_dir = env.root().join("manuals");
    fs::create_dir_all(&manuals_dir).unwrap();
    let pdf = manuals_dir.join("history.pdf");
    fs::write(&pdf, blank_pdf(9)).unwrap();
    env.run_text(["root", "add", "manuals", manuals_dir.to_str().unwrap()]);

    let unusable_clipboard = env.root().join("clipboard-directory");
    fs::create_dir_all(&unusable_clipboard).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_rpin"))
        .args([
            "capture",
            pdf.to_str().unwrap(),
            "--alias",
            "history",
            "--page",
            "4",
            "--markdown",
            "--copy",
        ])
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_CLIPBOARD_FILE", &unusable_clipboard)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(30));
    assert_eq!(output.stdout, b"");

    let history = env.run_json(["history", "--asset", "history"]);
    assert_eq!(history.as_array().unwrap().len(), 1);
    assert_eq!(history[0]["canonical_reference"], "rpin:history#page=4");
    assert_eq!(history[0]["copy_requested"], true);
    let id = history[0]["event_id"].to_string();
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        error.contains("Capture saved as rpin:history#page=4"),
        "{error}"
    );
    assert!(
        error.contains("rpin --db ") && error.ends_with(&format!("history copy {id}\n")),
        "{error}"
    );

    // A later capture for the same asset must not change what a retry copies.
    env.run_text(["capture", pdf.to_str().unwrap(), "--page", "9"]);
    fs::remove_file(pdf).unwrap();
    let before = env.run_json(["history"]);
    let latest = before[0]["event_id"].to_string();
    env.run_text(["history", "copy", &id]);
    assert_eq!(
        fs::read_to_string(&env.clipboard_file).unwrap(),
        history[0]["markdown_link"].as_str().unwrap()
    );
    env.run_text(["history", "copy", &latest]);
    assert_eq!(
        fs::read_to_string(&env.clipboard_file).unwrap(),
        "rpin:history#page=9"
    );
    env.run_err(["history", "copy", "999999"], 10, "invalid_reference");
    assert_eq!(
        fs::read_to_string(&env.clipboard_file).unwrap(),
        "rpin:history#page=9"
    );
    assert_eq!(env.run_json(["history"]), before);
}

#[cfg(target_os = "linux")]
fn linux_windowless_dialog(env: &TestEnv, executable: &Path, script: &str) -> Command {
    use std::os::unix::fs::PermissionsExt;

    let helper = env.root().join("kdialog");
    fs::write(&helper, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
    let mut command = Command::new(executable);
    command
        .env("PATH", env.root())
        .env("WAYLAND_DISPLAY", "test-wayland")
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_CLIPBOARD_FILE", &env.clipboard_file)
        .env_remove("RPIN_NO_GUI_DIALOG")
        .env_remove("RPIN_TRACK_ROOT_NAME")
        .env_remove("RPIN_TRACK_ROOT_TAGS")
        .env_remove("RPIN_TRACK_ROOT_FOLDER");
    command
}

#[cfg(target_os = "linux")]
#[test]
fn linux_windowless_uses_the_sibling_qt_form_for_folder_details() {
    use std::os::unix::fs::PermissionsExt;

    let env = TestEnv::new();
    let folder = env.root().join("Project Docs");
    fs::create_dir(&folder).unwrap();
    let built_opener = Path::new(env!("CARGO_BIN_EXE_rpin-open"));
    let installed = TempDir::new_in(built_opener.parent().unwrap()).unwrap();
    let opener = installed.path().join("rpin-open");
    // A link keeps the executable read-only throughout setup while other tests spawn processes.
    fs::hard_link(built_opener, &opener).unwrap();
    let helper = installed.path().join("rpin-dialog");
    fs::write(
        &helper,
        r#"#!/bin/sh
[ "$#" = 2 ] && [ "$1" = "$RPIN_TEST_FOLDER" ] && [ "$2" = "project-docs" ] || exit 4
case "$RPIN_TEST_RESULT" in
    cancel) exit 1 ;;
    malformed) printf 'invalid response\n' ;;
    accept) printf '["project-qt","engineering, reference"]\n' ;;
    *) exit 4 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
    let invoke = |result| {
        linux_windowless_dialog(&env, &opener, "exit 4")
            .arg("track-folder")
            .arg(&folder)
            .env("RPIN_TEST_FOLDER", &folder)
            .env("RPIN_TEST_RESULT", result)
            .output()
            .unwrap()
    };
    let cancelled = invoke("cancel");
    assert!(
        cancelled.status.success(),
        "{}",
        String::from_utf8_lossy(&cancelled.stderr)
    );
    assert!(!env.db_path.exists());

    let malformed = invoke("malformed");
    assert_eq!(malformed.status.code(), Some(30));
    assert!(String::from_utf8_lossy(&malformed.stderr).contains("rpin-dialog"));
    assert!(!env.db_path.exists());

    let tracked = invoke("accept");
    assert!(
        tracked.status.success(),
        "{}",
        String::from_utf8_lossy(&tracked.stderr)
    );
    let roots = env.run_json(["root", "list"]);
    assert_eq!(roots[0]["root"], "project-qt");
    assert_eq!(
        Path::new(roots[0]["local_path"].as_str().unwrap()),
        fs::canonicalize(&folder).unwrap()
    );
    assert_eq!(
        roots[0]["tags"],
        serde_json::json!(["engineering", "reference"])
    );
    assert!(!env.clipboard_file.exists());
}

#[cfg(target_os = "linux")]
#[test]
fn linux_windowless_tracks_folder_after_name_and_tags_are_accepted() {
    let env = TestEnv::new();
    let folder = env.root().join("Projekt žaga");
    fs::create_dir(&folder).unwrap();
    let source = r#"
case "$*" in
    *'Folder name'*) printf 'project-docs\n' ;;
    *'Folder tags'*) [ "$RPIN_TEST_CANCEL" = yes ] && exit 1
                     printf 'engineering, reference\n' ;;
    *) exit 4 ;;
esac
"#;
    let invoke = |cancel| {
        linux_windowless_dialog(&env, Path::new(env!("CARGO_BIN_EXE_rpin-open")), source)
            .arg("track-folder")
            .arg(&folder)
            .env("RPIN_TEST_CANCEL", cancel)
            .output()
            .unwrap()
    };

    let cancelled = invoke("yes");
    assert!(
        cancelled.status.success(),
        "{}",
        String::from_utf8_lossy(&cancelled.stderr)
    );
    assert!(!env.db_path.exists());

    let tracked = invoke("no");
    assert!(
        tracked.status.success(),
        "{}",
        String::from_utf8_lossy(&tracked.stderr)
    );
    let roots = env.run_json(["root", "list"]);
    assert_eq!(roots[0]["root"], "project-docs");
    assert_eq!(
        Path::new(roots[0]["local_path"].as_str().unwrap()),
        fs::canonicalize(&folder).unwrap()
    );
    assert_eq!(
        roots[0]["tags"],
        serde_json::json!(["engineering", "reference"])
    );
    assert!(!env.clipboard_file.exists());
}

#[cfg(target_os = "linux")]
#[test]
fn linux_windowless_capture_checks_the_picked_root_before_retrying() {
    let env = TestEnv::new();
    let containing = env.root().join("Projekt žaga");
    let unrelated = env.root().join("Other folder");
    fs::create_dir(&containing).unwrap();
    fs::create_dir(&unrelated).unwrap();
    let file = containing.join("drawing.pdf");
    fs::write(&file, blank_pdf(2)).unwrap();
    let script = r#"
case "$*" in
    *--getexistingdirectory*) [ "$RPIN_TEST_FOLDER" ] || exit 1
                              printf '%s\n' "$RPIN_TEST_FOLDER" ;;
    *'Folder name'*) printf 'drawings\n' ;;
    *'Folder tags'*) printf 'reference\n' ;;
    *) exit 4 ;;
esac
"#;
    let invoke = |folder| {
        linux_windowless_dialog(&env, Path::new(env!("CARGO_BIN_EXE_rpin-open")), script)
            .arg("capture")
            .arg(&file)
            .args(["--page", "2", "--markdown", "--copy"])
            .env("RPIN_TEST_FOLDER", folder)
            .output()
            .unwrap()
    };
    let cancelled = invoke(Path::new(""));
    assert!(
        cancelled.status.success(),
        "{}",
        String::from_utf8_lossy(&cancelled.stderr)
    );
    let refused = invoke(&unrelated);
    assert_eq!(refused.status.code(), Some(10));
    assert_eq!(env.run_json(["root", "list"]), serde_json::json!([]));
    assert_eq!(env.run_json(["history"]), serde_json::json!([]));
    assert!(!env.clipboard_file.exists());

    let copied = invoke(&containing);
    assert!(
        copied.status.success(),
        "{}",
        String::from_utf8_lossy(&copied.stderr)
    );
    let history = env.run_json(["history"]);
    assert_eq!(history.as_array().unwrap().len(), 1);
    assert_eq!(history[0]["root"], "drawings");
    assert_eq!(history[0]["relative_path"], "drawing.pdf");
    let link = fs::read_to_string(&env.clipboard_file).unwrap();
    assert_eq!(history[0]["markdown_link"], link);
    assert!(link.ends_with("#page=2)"));
}

#[cfg(target_os = "linux")]
#[test]
fn linux_windowless_changed_file_requires_an_explicit_accept_choice() {
    let env = TestEnv::new();
    let file = env.root().join("a & b.pdf");
    fs::write(&file, blank_pdf(1)).unwrap();
    env.run_text(["root", "add", "docs", env.root().to_str().unwrap()]);
    env.run_text(["capture", file.to_str().unwrap(), "--copy"]);
    let prior = fs::read(&env.clipboard_file).unwrap();
    fs::write(&file, blank_pdf(2)).unwrap();
    let script = r#"
case "$*" in
    *'--default Cancel --menu'*'a &amp; b.pdf'*'Accept and retry'*) printf '%s\n' "$RPIN_TEST_CHOICE" ;;
    *) exit 4 ;;
esac
"#;
    let invoke = |choice| {
        linux_windowless_dialog(&env, Path::new(env!("CARGO_BIN_EXE_rpin-open")), script)
            .arg("capture")
            .arg(&file)
            .args(["--page", "2", "--markdown", "--copy"])
            .env("RPIN_TEST_CHOICE", choice)
            .output()
            .unwrap()
    };
    let cancelled = invoke("cancel");
    assert!(
        cancelled.status.success(),
        "{}",
        String::from_utf8_lossy(&cancelled.stderr)
    );
    let unexpected = invoke("unexpected");
    assert_eq!(unexpected.status.code(), Some(30));
    assert_eq!(fs::read(&env.clipboard_file).unwrap(), prior);
    assert_eq!(env.run_json(["history"]).as_array().unwrap().len(), 1);

    let accepted = invoke("accept");
    assert!(
        accepted.status.success(),
        "{}",
        String::from_utf8_lossy(&accepted.stderr)
    );
    let link = fs::read_to_string(&env.clipboard_file).unwrap();
    assert!(link.ends_with("#page=2)"));
    assert_eq!(env.run_json(["history"]).as_array().unwrap().len(), 2);
    let uri = link.split_once("](").unwrap().1.strip_suffix(')').unwrap();
    assert_eq!(
        env.run_json(["resolve", uri])["verification"]["state"],
        "verified"
    );
}

#[cfg(windows)]
#[test]
fn windowless_capture_tracks_only_a_confirmed_containing_folder() {
    let env = TestEnv::new();
    let root = env.root().join("Projekt žaga");
    let parent = root.join("parts");
    let sibling = env.root().join("Projekt");
    fs::create_dir_all(&parent).unwrap();
    fs::create_dir(&sibling).unwrap();
    let file = parent.join("skica.pdf");
    fs::write(&file, blank_pdf(7)).unwrap();
    let capture = |folder: &Path, name: Option<&str>, tags: Option<&str>| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rpin-open"));
        cmd.args([
            "capture",
            file.to_str().unwrap(),
            "--alias",
            "skica",
            "--page",
            "7",
            "--markdown",
            "--copy",
        ])
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_CLIPBOARD_FILE", &env.clipboard_file)
        .env("RPIN_NO_GUI_DIALOG", "1")
        .env("RPIN_TRACK_ROOT_FOLDER", folder)
        .env_remove("RPIN_TRACK_ROOT_NAME")
        .env_remove("RPIN_TRACK_ROOT_TAGS");
        if let Some(name) = name {
            cmd.env("RPIN_TRACK_ROOT_NAME", name);
        }
        if let Some(tags) = tags {
            cmd.env("RPIN_TRACK_ROOT_TAGS", tags);
        }
        cmd.output().unwrap().status.code()
    };

    assert_eq!(capture(Path::new(""), Some("work"), Some("parts")), Some(0)); // Cancel picker
    assert_eq!(capture(&root, None, Some("parts")), Some(0)); // Cancel form
    assert_eq!(capture(&sibling, Some("work"), Some("parts")), Some(10));
    assert_eq!(env.run_json(["root", "list"]), serde_json::json!([]));
    assert_eq!(env.run_json(["history"]), serde_json::json!([]));
    assert!(!env.clipboard_file.exists());

    assert_eq!(capture(&root, Some("work"), Some("parts")), Some(0));
    assert_eq!(
        env.run_json(["root", "list"])[0]["tags"],
        serde_json::json!(["parts"])
    );
    let history = env.run_json(["history"]);
    assert_eq!(history.as_array().unwrap().len(), 1);
    assert_eq!(history[0]["root"], "work");
    assert_eq!(history[0]["relative_path"], "parts/skica.pdf");
    assert_eq!(
        fs::read_to_string(&env.clipboard_file).unwrap(),
        "[skica.pdf](rpin:skica#page=7)"
    );
}

#[cfg(windows)]
#[test]
fn windowless_track_folder_registers_root_with_name_and_tags() {
    let env = TestEnv::new();
    let project = env.root().join("Project Docs");
    fs::create_dir_all(&project).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_rpin-open"))
        .args(["track-folder", project.to_str().unwrap()])
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_TRACK_ROOT_NAME", "project-docs")
        .env("RPIN_TRACK_ROOT_TAGS", "engineering, reference")
        .env("RPIN_NO_GUI_DIALOG", "1")
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let roots = env.run_json(["root", "list"]);
    assert_eq!(roots.as_array().unwrap().len(), 1);
    assert_eq!(roots[0]["root"], "project-docs");
    assert_eq!(
        roots[0]["tags"],
        serde_json::json!(["engineering", "reference"])
    );

    let other = env.root().join("Other Docs");
    fs::create_dir_all(&other).unwrap();
    let conflict = Command::new(env!("CARGO_BIN_EXE_rpin-open"))
        .args(["track-folder", other.to_str().unwrap()])
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_TRACK_ROOT_NAME", "project-docs")
        .env("RPIN_TRACK_ROOT_TAGS", "")
        .env("RPIN_NO_GUI_DIALOG", "1")
        .output()
        .unwrap();
    assert_eq!(conflict.status.code(), Some(31));
}

#[test]
fn overlapping_roots_preserve_existing_links_and_place_new_files_under_the_deepest_root() {
    let env = TestEnv::new();
    let docs = env.root().join("docs");
    let manuals = docs.join("manuals");
    fs::create_dir_all(&manuals).unwrap();
    let file = manuals.join("note.txt");
    fs::write(&file, "original").unwrap();
    let path = file.to_str().unwrap();
    env.run_text(["root", "add", "docs", docs.to_str().unwrap()]);
    let original = env.run_json(["capture", path, "--alias", "manual", "--json"]);
    env.run_text(["root", "add", "manuals", manuals.to_str().unwrap()]);

    let lookup = env.run_json(["of", path]);
    let capture = env.run_json(["capture", path, "--json"]);
    for result in [&lookup, &capture] {
        assert_eq!(result["asset_id"], original["asset_id"]);
        assert_eq!(result["canonical_reference"], "rpin:manual");
        assert_eq!(result["root"], "docs");
        assert_eq!(result["relative_path"], "manuals/note.txt");
    }
    assert_eq!(capture["created"], false);
    env.run_text(["add", path, "--alias", "second-name"]);
    assert_eq!(
        env.run_json(["resolve", "rpin:second-name"])["asset_id"],
        original["asset_id"]
    );
    assert_eq!(env.run_json(["list"]).as_array().unwrap().len(), 1);

    let new_file = manuals.join("new.txt");
    fs::write(&new_file, "new").unwrap();
    let new = env.run_json(["capture", new_file.to_str().unwrap(), "--json"]);
    assert_eq!(new["created"], true);
    assert_eq!(new["root"], "manuals");
    assert_eq!(new["relative_path"], "new.txt");
}

#[test]
fn overlapping_roots_report_conflicting_ids_without_changing_either_asset() {
    let env = TestEnv::new();
    let docs = env.root().join("docs");
    let nested = docs.join("manuals");
    let other = env.root().join("other");
    fs::create_dir_all(&nested).unwrap();
    fs::create_dir(&other).unwrap();
    let file = nested.join("note.txt");
    let other_file = other.join("note.txt");
    fs::write(&file, "same bytes").unwrap();
    fs::copy(&file, &other_file).unwrap();
    env.run_text(["root", "add", "docs", docs.to_str().unwrap()]);
    env.run_text(["root", "add", "other", other.to_str().unwrap()]);
    let path = file.to_str().unwrap();
    let first = env.run_text(["add", path, "--alias", "first"]);
    let second = env.run_text(["add", other_file.to_str().unwrap(), "--alias", "second"]);
    let folder_ids = [&nested, &other].map(|root| {
        let folder = root.join("sections");
        fs::create_dir(&folder).unwrap();
        env.run_text(["add", folder.to_str().unwrap()])
    });
    let member = nested.join("sections").join("section.txt");
    fs::write(&member, "a section").unwrap();
    env.run_text([
        "root",
        "add",
        "other",
        nested.to_str().unwrap(),
        "--allow-remap",
    ]);

    let before = env.run_json(["list"]);
    fs::write(&env.clipboard_file, "prior").unwrap();
    for args in [
        vec!["of", path],
        vec!["add", path, "--title", "changed"],
        vec!["capture", path, "--copy"],
        vec!["capture", path, "--folder-member"],
    ] {
        let error = env.run_err(args, 24, "ambiguous_asset");
        assert!(error.contains(&first) && error.contains(&second), "{error}");
    }
    let member = member.to_str().unwrap();
    for args in [
        vec!["of", member],
        vec!["capture", member, "--folder-member"],
    ] {
        let error = env.run_err(args, 24, "ambiguous_asset");
        assert!(folder_ids.iter().all(|id| error.contains(id)), "{error}");
    }
    assert_eq!(env.run_json(["list"]), before);
    assert_eq!(env.run_json(["history"]), serde_json::json!([]));
    assert_eq!(fs::read_to_string(&env.clipboard_file).unwrap(), "prior");
    for (alias, id) in [("rpin:first", first), ("rpin:second", second)] {
        assert_eq!(
            env.run_json(["resolve", alias])["asset_id"],
            id.trim_start_matches("rpin:")
        );
    }
}

#[test]
fn overlapping_roots_find_the_nearest_registered_folder_for_member_links() {
    let env = TestEnv::new();
    let docs = env.root().join("docs");
    let manuals = docs.join("manuals");
    let sections = manuals.join("sections");
    fs::create_dir_all(&sections).unwrap();
    let file = sections.join("note.txt");
    fs::write(&file, "a note").unwrap();
    let path = file.to_str().unwrap();
    env.run_text(["root", "add", "docs", docs.to_str().unwrap()]);
    env.run_text(["add", manuals.to_str().unwrap(), "--alias", "manual"]);
    env.run_text(["root", "add", "nested", manuals.to_str().unwrap()]);

    assert_eq!(
        env.run_json(["of", manuals.to_str().unwrap()])["canonical_reference"],
        "rpin:manual"
    );
    for args in [
        vec!["of", path],
        vec!["capture", path, "--folder-member", "--json"],
    ] {
        let member = env.run_json(args);
        assert_eq!(
            member["canonical_reference"],
            "rpin:manual/sections/note.txt"
        );
        assert_eq!(member["root"], "docs");
        assert_eq!(member["relative_path"], "manuals/sections/note.txt");
    }
    env.run_text(["add", sections.to_str().unwrap(), "--alias", "sections"]);
    assert_eq!(
        env.run_json(["of", path])["canonical_reference"],
        "rpin:sections/note.txt"
    );
    env.run_text(["add", path, "--alias", "note"]);
    assert_eq!(
        env.run_json(["of", path])["canonical_reference"],
        "rpin:note"
    );
    assert_eq!(
        env.run_json(["capture", path, "--folder-member", "--json"])["canonical_reference"],
        "rpin:sections/note.txt"
    );
}

#[test]
fn reverse_lookup_audit_repair_and_revalidate_handle_offline_roots_moves_and_edits() {
    let env = TestEnv::new();
    let manuals_dir = env.root().join("manuals");
    let archive_dir = env.root().join("archive");
    let photos_dir = manuals_dir.join("photos");
    fs::create_dir_all(&photos_dir).unwrap();
    fs::create_dir_all(&archive_dir).unwrap();

    let okuma_pdf = manuals_dir.join("okuma.pdf");
    let archive_pdf = archive_dir.join("old-machine.pdf");
    let photo_file = photos_dir.join("038.jpg");
    fs::write(&okuma_pdf, b"%PDF-1.7 okuma original bytes").unwrap();
    fs::write(&archive_pdf, b"%PDF-1.7 archive manual bytes").unwrap();
    fs::write(&photo_file, b"jpeg photo bytes").unwrap();

    env.run_text(["root", "add", "manuals", manuals_dir.to_str().unwrap()]);
    env.run_text(["root", "add", "archive", archive_dir.to_str().unwrap()]);

    env.run_text(["add", okuma_pdf.to_str().unwrap(), "--alias", "okuma-svc"]);
    env.run_text([
        "add",
        archive_pdf.to_str().unwrap(),
        "--alias",
        "old-machine",
    ]);
    env.run_text([
        "add",
        photos_dir.to_str().unwrap(),
        "--alias",
        "repair-photos",
    ]);

    // 1. Reverse lookup (`rpin of <path>`) before and after first resolve.
    let of_unhashed = env.run_json(["of", okuma_pdf.to_str().unwrap()]);
    assert_eq!(of_unhashed["match_kind"], "exact_asset");
    assert_eq!(of_unhashed["canonical_reference"], "rpin:okuma-svc");
    assert_eq!(of_unhashed["verification"]["status"], "unhashed");

    // Resolve once to record lazy SHA-256.
    env.run_json(["resolve", "rpin:okuma-svc"]);

    let of_verified = env.run_json(["of", okuma_pdf.to_str().unwrap()]);
    assert_eq!(of_verified["verification"]["status"], "verified");

    // Reverse lookup on a file inside a registered folder asset.
    let of_member = env.run_json(["of", photo_file.to_str().unwrap()]);
    assert_eq!(of_member["match_kind"], "folder_member");
    assert_eq!(
        of_member["canonical_reference"],
        "rpin:repair-photos/038.jpg"
    );
    assert_eq!(of_member["members"], serde_json::json!(["038.jpg"]));
    assert_eq!(of_member["verification"]["status"], "folder_member");

    // Reverse lookup on an unregistered file inside a root -> `unknown_asset` (20).
    let unregistered = manuals_dir.join("untracked.pdf");
    fs::write(&unregistered, b"untracked").unwrap();
    env.run_err(["of", unregistered.to_str().unwrap()], 20, "unknown_asset");
    fs::remove_file(&unregistered).unwrap();

    // 2. Healthy audit check (both text and JSON).
    let audit_text = env.run_text(["audit"]);
    assert!(audit_text.starts_with("audit: HEALTHY"), "{audit_text}");
    let audit_ok = env.run_json(["audit", "--json"]);
    assert_eq!(audit_ok["healthy"], true);
    assert_eq!(audit_ok["summary"]["ok_assets"], 3);

    // 3. Simulate an offline volume by renaming `archive_dir`.
    let archive_offline = env.root().join("archive_unmounted");
    fs::rename(&archive_dir, &archive_offline).unwrap();

    let audit_offline = env.run_json(["audit", "--json"]);
    assert_eq!(audit_offline["healthy"], false);
    assert_eq!(audit_offline["summary"]["offline_roots"], 1);
    assert_eq!(
        audit_offline["summary"]["offline_root_assets"], 1,
        "offline root must be reported as offline_root, never missing_file"
    );
    assert_eq!(audit_offline["summary"]["missing_file_assets"], 0);

    // Restore the archive volume.
    fs::rename(&archive_offline, &archive_dir).unwrap();
}

#[test]
fn repair_dry_run_ambiguity_and_revalidate_handle_moves_and_in_place_edits() {
    let env = TestEnv::new();
    let manuals_dir = env.root().join("manuals");
    fs::create_dir_all(&manuals_dir).unwrap();
    let okuma_pdf = manuals_dir.join("okuma.pdf");
    fs::write(&okuma_pdf, b"%PDF-1.7 okuma original bytes").unwrap();

    env.run_text(["root", "add", "manuals", manuals_dir.to_str().unwrap()]);
    env.run_text(["add", okuma_pdf.to_str().unwrap(), "--alias", "okuma-svc"]);
    env.run_json(["resolve", "rpin:okuma-svc"]);

    // 1. Move `okuma.pdf` within `manuals` and test `repair --dry-run` + ambiguity refusal + repair.
    let moved_dir = manuals_dir.join("relocated");
    fs::create_dir_all(&moved_dir).unwrap();
    let moved_pdf = moved_dir.join("okuma-moved.pdf");
    fs::rename(&okuma_pdf, &moved_pdf).unwrap();

    let audit_missing = env.run_json(["audit", "--json"]);
    assert_eq!(audit_missing["summary"]["missing_file_assets"], 1);

    let dry_unique = env.run_json(["repair", "--dry-run", "okuma-svc"]);
    assert_eq!(dry_unique["dry_run"], true);
    assert_eq!(
        dry_unique["entries"][0]["outcome"],
        "unique_candidate_found"
    );
    assert_eq!(
        dry_unique["entries"][0]["candidates"],
        serde_json::json!(["relocated/okuma-moved.pdf"])
    );

    let preview = env.run_text(["repair", "okuma-svc", "--text", "--dry-run"]);
    assert!(preview.contains("One matching file"));
    assert!(preview.contains("relocated/okuma-moved.pdf"));

    // Create a duplicate copy so repair encounters ambiguity.
    let dup_pdf = manuals_dir.join("dup-okuma.pdf");
    fs::write(&dup_pdf, b"%PDF-1.7 okuma original bytes").unwrap();

    let dry_ambig = env.run_json(["repair", "--dry-run", "okuma-svc"]);
    assert_eq!(dry_ambig["entries"][0]["outcome"], "ambiguous_candidates");
    assert_eq!(
        dry_ambig["entries"][0]["candidates"],
        serde_json::json!(["dup-okuma.pdf", "relocated/okuma-moved.pdf"])
    );

    // Non-dry-run `repair` must fail closed with `ambiguous_relocation` (23).
    let blocked = env.run_err(["repair", "okuma-svc"], 23, "ambiguous_relocation");
    let preview = env.run_text(["repair", "--dry-run", "--text", "okuma-svc"]);
    for message in [&preview, &blocked] {
        assert!(message.contains("2 matching files"));
        assert!(message.contains("dup-okuma.pdf"));
        assert!(message.contains("relocated/okuma-moved.pdf"));
        assert!(message.contains("rpin relink"));
    }

    // Remove the duplicate and run `rpin repair okuma-svc`.
    fs::remove_file(&dup_pdf).unwrap();
    let repaired = env.run_json(["repair", "okuma-svc"]);
    assert_eq!(repaired["entries"][0]["outcome"], "repaired");
    assert_eq!(
        repaired["entries"][0]["repaired_relative_path"],
        "relocated/okuma-moved.pdf"
    );

    // 5. Simulate an in-place PDF annotation save (`hash_mismatch`) and explicit `rpin revalidate`.
    fs::write(&moved_pdf, blank_pdf(1)).unwrap();

    // `resolve` must refuse to silently open modified content (`missing_file` 22).
    env.run_err(["resolve", "rpin:okuma-svc"], 22, "missing_file");

    // `audit --json` and `of <path>` both identify `hash_mismatch`.
    let audit_mismatch = env.run_json(["audit", "--json"]);
    assert_eq!(audit_mismatch["summary"]["hash_mismatch_assets"], 1);
    let of_mismatch = env.run_json(["of", moved_pdf.to_str().unwrap()]);
    assert_eq!(of_mismatch["verification"]["status"], "hash_mismatch");

    // Preview `rpin revalidate --dry-run okuma-svc`: compares old vs. new SHA-256 and size without mutating SQLite.
    let reval_preview = env.run_json(["revalidate", "--dry-run", "okuma-svc"]);
    assert_eq!(reval_preview["schema_version"], 1);
    assert_eq!(reval_preview["dry_run"], true);
    assert_eq!(reval_preview["changed"], true);
    assert_eq!(reval_preview["canonical_reference"], "rpin:okuma-svc");
    assert_ne!(
        reval_preview["previous_sha256"],
        reval_preview["new_sha256"]
    );
    assert_ne!(
        reval_preview["previous_size_bytes"],
        reval_preview["new_size_bytes"]
    );

    // Because `--dry-run` did not mutate the database, `resolve` still refuses the unaccepted edit.
    env.run_err(["resolve", "rpin:okuma-svc"], 22, "missing_file");

    // Explicit `rpin revalidate --json okuma-svc` accepts the updated document revision while preserving identity.
    let reval_applied = env.run_json(["revalidate", "--json", "okuma-svc"]);
    assert_eq!(reval_applied["dry_run"], false);
    assert_eq!(reval_applied["changed"], true);
    assert_eq!(reval_applied["new_sha256"], reval_preview["new_sha256"]);

    let resolved_after = env.run_json(["resolve", "rpin:okuma-svc#page=1"]);
    assert_eq!(resolved_after["verification"]["state"], "verified");
    let audit_clean = env.run_json(["audit", "--json"]);
    assert_eq!(audit_clean["healthy"], true);
}

#[test]
fn relocation_only_offers_paths_available_to_the_missing_asset() {
    let env = TestEnv::new();
    let root = env.root().join("docs");
    fs::create_dir(&root).unwrap();
    env.run_text(["root", "add", "docs", root.to_str().unwrap()]);
    let original = root.join("original.txt");
    let registered_path = root.join("owned.txt");
    fs::write(&original, b"same bytes").unwrap();
    fs::copy(&original, &registered_path).unwrap();
    env.run_text(["add", original.to_str().unwrap(), "--alias", "original"]);
    env.run_json(["resolve", "rpin:original"]);
    let owner = env.run_text(["add", registered_path.to_str().unwrap()]);
    fs::remove_file(&original).unwrap();

    for args in [
        vec!["repair", "--dry-run", "original"],
        vec!["repair", "original"],
    ] {
        let report = env.run_json(args);
        let entry = &report["entries"][0];
        assert_eq!(entry["outcome"], "no_candidates");
        assert_eq!(entry["candidates"], serde_json::json!([]));
        assert_eq!(entry["registered_matches"]["owned.txt"], owner);
    }
    let text = env.run_text(["repair", "--dry-run", "--text", "original"]);
    assert!(
        text.contains("owned.txt") && text.contains(&owner),
        "{text}"
    );
    env.run_err(["relink", "original", "--scan"], 22, "missing_file");

    let free = root.join("free.txt");
    fs::copy(&registered_path, &free).unwrap();
    let preview = env.run_json(["repair", "--dry-run", "original"]);
    assert_eq!(
        preview["entries"][0]["candidates"],
        serde_json::json!(["free.txt"])
    );
    let applied = env.run_json(["repair", "original"]);
    assert_eq!(applied["entries"][0]["repaired_relative_path"], "free.txt");
    fs::rename(free, &original).unwrap();
    env.run_text(["relink", "original", "--scan"]);
    for (reference, name) in [
        ("rpin:original", "original.txt"),
        (owner.as_str(), "owned.txt"),
    ] {
        assert_eq!(
            env.run_json(["resolve", reference])["location"]["relative_path"],
            name
        );
    }
}

#[test]
fn batch_repair_reports_when_two_assets_need_the_same_path() {
    let env = TestEnv::new();
    let root = env.root().join("docs");
    fs::create_dir(&root).unwrap();
    env.run_text(["root", "add", "docs", root.to_str().unwrap()]);
    for name in ["a", "b"] {
        let path = root.join(name);
        fs::write(&path, b"identical").unwrap();
        env.run_json(["capture", path.to_str().unwrap(), "--alias", name, "--json"]);
        fs::remove_file(path).unwrap();
    }
    fs::write(root.join("replacement"), b"identical").unwrap();
    let preview = env.run_json(["repair", "--dry-run"]);
    let entries = preview["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    for entry in entries {
        assert_eq!(entry["outcome"], "shared_candidate");
        assert_eq!(entry["candidates"], serde_json::json!(["replacement"]));
    }
    let error = env.run_err(["repair"], 23, "ambiguous_relocation");
    assert!(error.contains("replacement"), "{error}");
    assert_eq!(
        env.run_json(["audit", "--json"])["summary"]["missing_file_assets"],
        2
    );
    assert_eq!(
        env.run_json(["repair", "a"])["entries"][0]["outcome"],
        "repaired"
    );
    assert_eq!(
        env.run_json(["repair", "b"])["entries"][0]["outcome"],
        "no_candidates"
    );
}

#[test]
fn repair_rolls_back_if_a_destination_is_claimed_after_preflight() {
    let env = TestEnv::new();
    let root = env.root().join("docs");
    fs::create_dir(&root).unwrap();
    env.run_text(["root", "add", "docs", root.to_str().unwrap()]);
    for name in ["a", "b", "owner"] {
        let path = root.join(name);
        fs::write(&path, name).unwrap();
        env.run_json(["capture", path.to_str().unwrap(), "--alias", name, "--json"]);
    }
    for name in ["a", "b"] {
        fs::rename(root.join(name), root.join(format!("{name}-moved"))).unwrap();
    }
    // Make the second destination change hands after the first write in the batch.
    let db = rusqlite::Connection::open(&env.db_path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER claim_destination AFTER UPDATE OF relative_path ON assets
         WHEN NEW.relative_path = 'a-moved' BEGIN
             UPDATE assets SET relative_path = 'b-moved' WHERE relative_path = 'owner';
         END;",
    )
    .unwrap();
    let error = env.run_err(["repair"], 23, "ambiguous_relocation");
    assert!(
        error.contains("docs/b-moved") && error.contains("registered to rpin:"),
        "{error}"
    );
    assert_eq!(
        env.run_json(["audit", "--json"])["summary"]["missing_file_assets"],
        2
    );
    env.run_json(["resolve", "rpin:owner"]);
}

#[test]
fn repair_all_assets_rolls_back_when_any_candidate_is_ambiguous() {
    let env = TestEnv::new();
    let manuals = env.root().join("manuals");
    fs::create_dir_all(&manuals).unwrap();
    let unique_original = manuals.join("unique.pdf");
    let ambiguous_original = manuals.join("ambiguous.pdf");
    fs::write(&unique_original, b"unique repair bytes").unwrap();
    fs::write(&ambiguous_original, b"ambiguous repair bytes").unwrap();

    env.run_text(["root", "add", "manuals", manuals.to_str().unwrap()]);
    env.run_text([
        "add",
        unique_original.to_str().unwrap(),
        "--alias",
        "unique",
    ]);
    env.run_text([
        "add",
        ambiguous_original.to_str().unwrap(),
        "--alias",
        "ambiguous",
    ]);
    env.run_json(["resolve", "rpin:unique"]);
    env.run_json(["resolve", "rpin:ambiguous"]);

    let moved = manuals.join("moved");
    let copies_a = manuals.join("copies-a");
    let copies_b = manuals.join("copies-b");
    fs::create_dir_all(&moved).unwrap();
    fs::create_dir_all(&copies_a).unwrap();
    fs::create_dir_all(&copies_b).unwrap();
    fs::rename(&unique_original, moved.join("unique.pdf")).unwrap();
    fs::rename(&ambiguous_original, copies_a.join("ambiguous.pdf")).unwrap();
    fs::write(copies_b.join("ambiguous.pdf"), b"ambiguous repair bytes").unwrap();

    env.run_err(["repair"], 23, "ambiguous_relocation");
    env.run_err(["resolve", "rpin:unique"], 22, "missing_file");
    let dry_unique = env.run_json(["repair", "--dry-run", "unique"]);
    assert_eq!(
        dry_unique["entries"][0]["previous_relative_path"],
        "unique.pdf"
    );
}

#[cfg(windows)]
#[test]
fn audit_reports_a_locked_file_and_finishes_checking_other_assets() {
    use std::os::windows::fs::OpenOptionsExt as _;

    let env = TestEnv::new();
    let root = env.root().join("docs");
    fs::create_dir(&root).unwrap();
    env.run_text(["root", "add", "docs", root.to_str().unwrap()]);
    for name in ["a-locked.txt", "b-readable.txt"] {
        let file = root.join(name);
        fs::write(&file, name).unwrap();
        env.run_json(["capture", file.to_str().unwrap(), "--json"]);
    }
    let lock = fs::File::options()
        .read(true)
        .share_mode(0)
        .open(root.join("a-locked.txt"))
        .unwrap();
    let report = env.run_json(["audit", "--json"]);
    assert_eq!(report["healthy"], false);
    assert_eq!(report["summary"]["unreadable_assets"], 1);
    assert_eq!(report["summary"]["ok_assets"], 1);
    let locked = &report["assets"][0];
    assert_eq!(locked["relative_path"], "a-locked.txt");
    assert_eq!(locked["status"], "unreadable");
    assert!(locked["detail"].as_str().unwrap().contains("a-locked.txt"));
    assert!(locked["recorded_sha256"].is_string() && locked.get("current_sha256").is_none());
    assert_eq!(report["assets"][1]["status"], "ok");
    assert!(env.run_text(["audit"]).contains("[unreadable]"));
    drop(lock);
    let recovered = env.run_json(["audit", "--json"]);
    assert_eq!(recovered["healthy"], true);
    assert_eq!(
        recovered["assets"][0]["current_sha256"],
        locked["recorded_sha256"]
    );
}

#[cfg(windows)]
#[test]
fn repair_explains_why_a_match_is_insufficient_when_another_file_is_locked() {
    use std::os::windows::fs::OpenOptionsExt as _;

    let env = TestEnv::new();
    let root = env.root().join("manuals");
    fs::create_dir(&root).unwrap();
    let original = root.join("original.pdf");
    fs::write(&original, b"abcd").unwrap();
    env.run_text(["root", "add", "manuals", root.to_str().unwrap()]);
    env.run_json([
        "capture",
        original.to_str().unwrap(),
        "--alias",
        "manual",
        "--json",
    ]);
    fs::rename(original, root.join("moved.pdf")).unwrap();
    let other = root.join("other.pdf");
    fs::write(&other, b"1234").unwrap();
    let lock = fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&other)
        .unwrap();

    for args in [
        vec!["repair", "--dry-run", "manual"],
        vec!["repair", "manual"],
    ] {
        let error = env.run_err(args, 22, "missing_file");
        assert!(error.contains("incomplete scan"), "{error}");
        assert!(
            error.contains("rpin:manual") && error.contains("other.pdf"),
            "{error}"
        );
        assert!(error.contains("cannot establish a unique match"), "{error}");
    }
    drop(lock);
    let preview = env.run_json(["repair", "--dry-run", "manual"]);
    assert_eq!(
        preview["entries"][0]["previous_relative_path"],
        "original.pdf"
    );
    assert_eq!(preview["entries"][0]["outcome"], "unique_candidate_found");
    let applied = env.run_text(["repair", "manual", "--text"]);
    assert!(applied.contains("Updated the registry path") && applied.contains("moved.pdf"));
}

#[cfg(windows)]
#[test]
fn repair_refuses_registered_file_paths_that_resolve_outside_the_root() {
    let env = TestEnv::new();
    let manuals = env.root().join("manuals");
    let outside = env.root().join("outside");
    fs::create_dir_all(&manuals).unwrap();
    fs::create_dir_all(&outside).unwrap();
    let registered = manuals.join("manual.pdf");
    let external = outside.join("manual.pdf");
    let content = b"same content outside root";
    fs::write(&registered, content).unwrap();
    fs::write(&external, content).unwrap();

    env.run_text(["root", "add", "manuals", manuals.to_str().unwrap()]);
    env.run_text(["add", registered.to_str().unwrap(), "--alias", "manual"]);
    env.run_json(["resolve", "rpin:manual"]);
    fs::remove_file(&registered).unwrap();
    if std::os::windows::fs::symlink_file(&external, &registered).is_err() {
        return;
    }

    env.run_err(["repair", "manual"], 22, "missing_file");
}

#[cfg(windows)]
#[test]
fn protocol_installer_and_uninstaller_refuse_foreign_handler() {
    let env = TestEnv::new();
    let pid = std::process::id();
    let foreign_key = format!(r"HKCU\Software\Classes\rpin-test-foreign-{pid}");
    let foreign_cmd_key = format!(r"{foreign_key}\shell\open\command");

    // A foreign executable containing the expected token is still not ours.
    let seed = Command::new("reg.exe")
        .args([
            "add",
            &foreign_cmd_key,
            "/ve",
            "/t",
            "REG_SZ",
            "/d",
            r#""C:\OtherVendor\rpin-open-helper.exe" "%1""#,
            "/f",
        ])
        .output()
        .unwrap();
    assert!(seed.status.success());

    // Both `install-protocol` and `uninstall-protocol` must refuse with `policy_denied` (31).
    for subcmd in ["install-protocol", "uninstall-protocol"] {
        let out = Command::new(env!("CARGO_BIN_EXE_rpin"))
            .args([subcmd])
            .env("RPIN_DB", &env.db_path)
            .env("RPIN_PROTOCOL_REG_KEY", &foreign_key)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(31), "{subcmd}");
        assert!(
            String::from_utf8_lossy(&out.stderr).starts_with("policy_denied: "),
            "{subcmd}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let cleanup = Command::new("reg.exe")
        .args(["delete", &foreign_key, "/f"])
        .output()
        .unwrap();
    assert!(cleanup.status.success());
}

#[cfg(windows)]
#[test]
fn protocol_uninstall_refuses_base_key_without_owned_command() {
    let env = TestEnv::new();
    let key = format!(
        r"HKCU\Software\Classes\rpin-test-unowned-{}",
        std::process::id()
    );
    let seed = Command::new("reg.exe")
        .args([
            "add",
            &key,
            "/v",
            "ForeignValue",
            "/t",
            "REG_SZ",
            "/d",
            "keep me",
            "/f",
        ])
        .output()
        .unwrap();
    assert!(seed.status.success());

    let output = Command::new(env!("CARGO_BIN_EXE_rpin"))
        .args(["uninstall-protocol"])
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_PROTOCOL_REG_KEY", &key)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(31));
    let query = Command::new("reg.exe")
        .args(["query", &key, "/v", "ForeignValue"])
        .output()
        .unwrap();
    assert!(query.status.success());
    let _ = Command::new("reg.exe")
        .args(["delete", &key, "/f"])
        .output();
}

#[test]
fn commands_that_need_an_existing_registry_report_its_absence_without_creating_it() {
    let env = TestEnv::new();
    let missing_dir = env.root().join("mistyped");
    let missing = missing_dir.join("registry.sqlite3");
    let db_arg = ["--db", missing.to_str().unwrap()];
    for args in [
        &["list"][..],
        &["root", "list"],
        &["of", "."],
        &["history"],
        &["history", "copy", "1"],
        &["audit", "--json"],
        &["resolve", "rpin:manual"],
        &["resolve", "--batch", "rpin:manual"],
        &["open", "--dry-run", "rpin:manual"],
        &["export"],
        &["repair", "--dry-run"],
        &["revalidate", "--dry-run", "manual"],
        &["meta", "manual", "--title", "Manual"],
        &["policy", "manual", "--quarantine"],
        &["alias", "manual", "handbook"],
        &["alias", "retire", "manual"],
        &["relink", "manual", "--scan"],
    ] {
        let output = env.run(db_arg.iter().chain(args));
        assert_eq!(output.status.code(), Some(22), "{args:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            stderr.starts_with("missing_file:") && stderr.contains(missing.to_str().unwrap()),
            "{stderr}"
        );
        assert!(
            !missing_dir.exists(),
            "{args:?} created the registry directory"
        );
    }
    let protocol = Command::new(env!("CARGO_BIN_EXE_rpin-open"))
        .arg("rpin:manual")
        .env("RPIN_DB", &missing)
        .env("RPIN_NO_GUI_DIALOG", "1")
        .output()
        .unwrap();
    assert_eq!(protocol.status.code(), Some(22));
    assert!(
        !missing_dir.exists(),
        "the protocol handler created the override directory"
    );

    fs::create_dir(&missing_dir).unwrap();
    env.run_err(db_arg.iter().chain(&["list"]), 22, "missing_file");
    assert!(!missing.exists());
}

#[test]
fn a_failed_link_click_reports_its_error_on_stderr() {
    let env = TestEnv::new();
    let output = Command::new(env!("CARGO_BIN_EXE_rpin-open"))
        .arg("rpin:manual")
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_NO_GUI_DIALOG", "1")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(22));
    assert_eq!(output.stdout, b"");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.starts_with("missing_file: ") && stderr.contains(env.db_path.to_str().unwrap()),
        "{stderr}"
    );
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_failed_link_click_shows_a_desktop_notification() {
    use std::os::unix::fs::PermissionsExt;

    let env = TestEnv::new();
    let bin = env.root().join("bin");
    fs::create_dir(&bin).unwrap();
    let notifier = bin.join("notify-send");
    let shown = env.root().join("notification.txt");
    fs::write(
        &notifier,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$RPIN_TEST_NOTIFICATION\"\n",
    )
    .unwrap();
    fs::set_permissions(&notifier, fs::Permissions::from_mode(0o755)).unwrap();
    let db = env.root().join("R&D <notes>").join("rpin.sqlite3");
    let click = |automated: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rpin-open"));
        command
            .arg("rpin:manual")
            .env("RPIN_DB", &db)
            .env("PATH", &bin)
            .env("RPIN_TEST_NOTIFICATION", &shown)
            .env_remove("RPIN_NO_GUI_DIALOG");
        if automated {
            command.env("RPIN_NO_GUI_DIALOG", "1");
        }
        assert_eq!(command.output().unwrap().status.code(), Some(22));
    };

    click(true);
    assert!(!shown.exists(), "automation raised a notification");

    click(false);
    let notification = fs::read_to_string(&shown).unwrap();
    assert!(notification.contains("Rootpin"), "{notification}");
    // Notification servers render body markup, so the path must not read as a tag.
    assert!(
        notification.contains("missing_file: registry database does not exist")
            && notification.contains("R&amp;D &lt;notes&gt;"),
        "{notification}"
    );
}

#[test]
fn import_reports_an_unreadable_existing_record() {
    let env = TestEnv::new();
    let file = env.root().join("note.txt");
    fs::write(&file, "original").unwrap();
    env.run_text(["root", "add", "docs", env.root().to_str().unwrap()]);
    let reference = env.run_text(["add", file.to_str().unwrap()]);
    let manifest = env.root().join("export.json");
    env.run_text(["export", "--out", manifest.to_str().unwrap()]);
    let db = rusqlite::Connection::open(&env.db_path).unwrap();
    db.execute("UPDATE assets SET size_bytes = -1", []).unwrap();

    for args in [
        vec!["import", "--dry-run", manifest.to_str().unwrap()],
        vec!["import", manifest.to_str().unwrap()],
        vec!["open", "--dry-run", &reference],
    ] {
        let error = env.run_err(args, 40, "storage_error");
        assert!(error.contains("negative size_bytes"), "{error}");
    }
}

#[test]
fn inspection_never_initializes_an_unrelated_sqlite_database() {
    let env = TestEnv::new();
    let database = env.root().join("other.sqlite3");
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute_batch("CREATE TABLE example (value TEXT);")
        .unwrap();
    let original = fs::read(&database).unwrap();
    let db_arg = ["--db", database.to_str().unwrap()];
    for args in [
        &["list"][..],
        &["history"],
        &["audit"],
        &["resolve", "rpin:manual"],
        &["export"],
    ] {
        let error = env.run_err(db_arg.iter().chain(args), 40, "storage_error");
        assert!(error.contains("no such table"), "{error}");
        assert_eq!(fs::read(&database).unwrap(), original);
    }

    let batch =
        env.run(
            db_arg
                .iter()
                .chain(&["resolve", "--batch", "rpin:manual", "rpin:x#page=0"]),
        );
    assert_eq!(batch.status.code(), Some(40));
    let report: Value = serde_json::from_slice(&batch.stdout).unwrap();
    let errors = &report["results"];
    assert_eq!(errors[0]["error"]["kind"], "storage_error");
    assert_eq!(errors[0]["error"]["code"], 40);
    assert_eq!(errors[1]["error"]["kind"], "invalid_reference");
    assert_eq!(errors[1]["error"]["code"], 10);
}

#[cfg(windows)]
fn invoke_explorer_folder_verb(
    env: &TestEnv,
    classes: &winreg::RegKey,
    verb: &str,
    placeholder: &str,
    path: &Path,
    name: &str,
) -> Output {
    use std::os::windows::process::CommandExt;

    let command: String = classes
        .open_subkey(format!(r"{verb}\command"))
        .unwrap()
        .get_value("")
        .unwrap();
    let (exe, template) = command
        .strip_prefix('"')
        .unwrap()
        .split_once("\" ")
        .unwrap();
    assert_eq!(
        Path::new(exe),
        rpin::registry::canonicalize_clean(Path::new(env!("CARGO_BIN_EXE_rpin-open"))).unwrap()
    );
    let path_arg = format!("{}\\", path.display().to_string().trim_end_matches('\\'));
    Command::new(exe)
        .raw_arg(template.replace(placeholder, &path_arg))
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_NO_GUI_DIALOG", "1")
        .env("RPIN_CLIPBOARD_FILE", &env.clipboard_file)
        .env("RPIN_TRACK_ROOT_NAME", name)
        .output()
        .unwrap()
}

#[cfg(windows)]
#[test]
fn explorer_tracks_drive_roots_and_folders_with_trailing_separators() {
    let env = TestEnv::new();
    let subkey = format!(r"Software\Classes\rpin-track-args-{}", std::process::id());
    let classes_root = format!(r"HKCU\{subkey}");
    let helper =
        rpin::registry::canonicalize_clean(Path::new(env!("CARGO_BIN_EXE_rpin-open"))).unwrap();
    let (classes, _) = winreg::HKCU.create_subkey(&subkey).unwrap();
    let folder = env.root().join("Folder with spaces");
    fs::create_dir(&folder).unwrap();
    let drive = folder.ancestors().last().unwrap();
    let verbs = [
        (
            r"Directory\Background\shell\rpin.track",
            "%V",
            drive,
            "test-drive",
        ),
        (
            r"Directory\shell\rpin.track",
            "%1",
            folder.as_path(),
            "test-folder",
        ),
    ];
    let menu = |operation| {
        Command::new(env!("CARGO_BIN_EXE_rpin"))
            .arg(operation)
            .env("RPIN_CONTEXT_MENU_REG_ROOT", &classes_root)
            .env("RPIN_OPEN_EXE", &helper)
            .output()
            .unwrap()
    };
    assert!(menu("install-context-menu").status.success());
    // Recreate the commands written by older versions, then upgrade in place.
    for (verb, placeholder, _, _) in verbs {
        let (command, _) = classes.create_subkey(format!(r"{verb}\command")).unwrap();
        command
            .set_value(
                "",
                &format!(r#""{}" track-folder "{placeholder}""#, helper.display()),
            )
            .unwrap();
    }
    let install = menu("install-context-menu");
    assert!(
        install.status.success(),
        "{}",
        String::from_utf8_lossy(&install.stderr)
    );
    let invoke = |verb, placeholder, path: &Path, name| {
        invoke_explorer_folder_verb(&env, &classes, verb, placeholder, path, name)
    };
    let mut results = Vec::from(
        verbs.map(|(verb, placeholder, path, name)| invoke(verb, placeholder, path, name)),
    );
    let child = folder.join("Project Notes");
    fs::create_dir(&child).unwrap();
    for verb in [
        r"Directory\shell\rpin.copy",
        r"Directory\shell\rpin.copy.md",
    ] {
        results.push(invoke(verb, "%1", &child, "unused"));
    }
    let uninstall = menu("uninstall-context-menu");
    drop(classes);
    winreg::HKCU.delete_subkey_all(&subkey).unwrap();
    assert!(uninstall.status.success());
    for result in results {
        assert!(
            result.status.success(),
            "rpin-open {}: {:?}",
            result.status,
            fs::read_to_string(env.db_path.parent().unwrap().join("rpin-open.log"))
        );
    }
    let roots = env.run_json(["root", "list"]);
    for (_, _, path, name) in verbs {
        let entry = roots
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["root"] == name)
            .unwrap();
        assert_eq!(
            Path::new(entry["local_path"].as_str().unwrap()),
            rpin::registry::canonicalize_clean(path).unwrap()
        );
    }
    let lookup = env.run_json(["of", child.to_str().unwrap()]);
    let reference = lookup["canonical_reference"].as_str().unwrap();
    assert_eq!(
        fs::read_to_string(env.clipboard_file).unwrap(),
        format!("[Project Notes]({reference})")
    );
}

#[cfg(windows)]
#[test]
fn context_menu_installer_and_uninstaller_round_trip_and_protect_foreign_verbs() {
    let env = TestEnv::new();
    let pid = std::process::id();
    let classes_root = format!(r"HKCU\Software\Classes\rpin-ctx-test-{pid}");
    let obsolete_pdf_cmd =
        format!(r"{classes_root}\SystemFileAssociations\.pdf\shell\rpin.copy.page\command");
    let current_rpin =
        rpin::registry::canonicalize_clean(Path::new(env!("CARGO_BIN_EXE_rpin"))).unwrap();
    let obsolete_value = format!(
        "\"{}\" capture \"%1\" --prompt-page --markdown --copy",
        current_rpin.display()
    );

    // Seed the obsolete PDF page verb owned by rpin to verify `install-context-menu` cleans it up.
    let seed_obsolete = Command::new("reg.exe")
        .args([
            "add",
            &obsolete_pdf_cmd,
            "/ve",
            "/t",
            "REG_SZ",
            "/d",
            &obsolete_value,
            "/f",
        ])
        .output()
        .unwrap();
    assert!(seed_obsolete.status.success());

    let run_menu = |operation| {
        Command::new(env!("CARGO_BIN_EXE_rpin"))
            .arg(operation)
            .env("RPIN_DB", &env.db_path)
            .env("RPIN_CONTEXT_MENU_REG_ROOT", &classes_root)
            .output()
            .unwrap()
    };
    let install_out = run_menu("install-context-menu");
    assert_eq!(
        install_out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&install_out.stderr)
    );
    let installed_keys: Value = serde_json::from_slice(&install_out.stdout).unwrap();
    assert_eq!(installed_keys.as_array().unwrap().len(), 6);

    assert!(run_menu("install-context-menu").status.success());

    // Verify the installed command points to the windowless `rpin-open.exe` and that the obsolete PDF verb is removed.
    let copy_cmd_key = format!(r"{classes_root}\*\shell\rpin.copy\command");
    let query_copy = Command::new("reg.exe")
        .args(["query", &copy_cmd_key, "/ve"])
        .output()
        .unwrap();
    assert!(query_copy.status.success());
    let copy_stdout = String::from_utf8_lossy(&query_copy.stdout).to_ascii_lowercase();
    assert!(
        copy_stdout.contains("rpin-open.exe"),
        "context menu must invoke windowless rpin-open.exe: {copy_stdout}"
    );
    let track_cmd_key = format!(r"{classes_root}\Directory\shell\rpin.track\command");
    let query_track = Command::new("reg.exe")
        .args(["query", &track_cmd_key, "/ve"])
        .output()
        .unwrap();
    assert!(query_track.status.success());
    assert!(String::from_utf8_lossy(&query_track.stdout).contains("track-folder"));

    let query_obsolete = Command::new("reg.exe")
        .args([
            "query",
            &format!(r"{classes_root}\SystemFileAssociations\.pdf\shell\rpin.copy.page"),
        ])
        .output()
        .unwrap();
    assert!(!query_obsolete.status.success());

    // A customized final verb must also protect earlier verbs in the same uninstall.
    let key_path = classes_root.strip_prefix(r"HKCU\").unwrap();
    let classes = winreg::HKCU.open_subkey(key_path).unwrap();
    let last = classes
        .open_subkey_with_flags(
            r"Directory\Background\shell\rpin.track",
            winreg::enums::KEY_READ | winreg::enums::KEY_WRITE,
        )
        .unwrap();
    let label: String = last.get_value("").unwrap();
    last.set_value("", &"Custom label").unwrap();
    let blocked = run_menu("uninstall-context-menu");
    assert_eq!(blocked.status.code(), Some(31));
    assert!(classes.open_subkey(r"*\shell\rpin.copy\command").is_ok());
    assert_eq!(last.get_value::<String, _>("").unwrap(), "Custom label");
    last.set_value("", &label).unwrap();
    drop(last);

    assert!(run_menu("uninstall-context-menu").status.success());
    for key in installed_keys.as_array().unwrap() {
        let subkey = key.as_str().unwrap().strip_prefix(r"HKCU\").unwrap();
        assert_eq!(
            winreg::HKCU.open_subkey(subkey).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
    }
    assert!(run_menu("uninstall-context-menu").status.success());
    drop(classes);

    let _ = Command::new("reg.exe")
        .args(["delete", &classes_root, "/f"])
        .output();
}

#[cfg(windows)]
#[test]
fn obsolete_context_menu_cleanup_refuses_same_named_foreign_binary() {
    let env = TestEnv::new();
    let classes_root = format!(
        r"HKCU\Software\Classes\rpin-ctx-foreign-{}",
        std::process::id()
    );
    let command_key =
        format!(r"{classes_root}\SystemFileAssociations\.pdf\shell\rpin.copy.page\command");
    let seed = Command::new("reg.exe")
        .args([
            "add",
            &command_key,
            "/ve",
            "/t",
            "REG_SZ",
            "/d",
            r#""C:\OtherVendor\rpin.exe" capture "%1" --prompt-page --markdown --copy"#,
            "/f",
        ])
        .output()
        .unwrap();
    assert!(seed.status.success());

    let output = Command::new(env!("CARGO_BIN_EXE_rpin"))
        .args(["install-context-menu"])
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_CONTEXT_MENU_REG_ROOT", &classes_root)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(31));

    let _ = Command::new("reg.exe")
        .args(["delete", &classes_root, "/f"])
        .output();
}

#[cfg(windows)]
#[test]
fn context_menu_install_refuses_foreign_verb_without_command() {
    let env = TestEnv::new();
    let classes_root = format!(
        r"HKCU\Software\Classes\rpin-ctx-commandless-{}",
        std::process::id()
    );
    let verb_key = format!(r"{classes_root}\Directory\shell\rpin.track");
    let seed = Command::new("reg.exe")
        .args([
            "add",
            &verb_key,
            "/ve",
            "/t",
            "REG_SZ",
            "/d",
            "Foreign Track Folder",
            "/f",
        ])
        .output()
        .unwrap();
    assert!(seed.status.success());

    let output = Command::new(env!("CARGO_BIN_EXE_rpin"))
        .args(["install-context-menu"])
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_CONTEXT_MENU_REG_ROOT", &classes_root)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(31));

    let query = Command::new("reg.exe")
        .args(["query", &verb_key, "/ve"])
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&query.stdout).contains("Foreign Track Folder"),
        "foreign verb must remain unchanged"
    );
    let _ = Command::new("reg.exe")
        .args(["delete", &classes_root, "/f"])
        .output();
}

#[test]
fn policy_command_tightens_sensitivity_license_and_quarantine_and_refuses_downgrades() {
    let env = TestEnv::new();
    let manuals_dir = env.root().join("manuals");
    fs::create_dir_all(&manuals_dir).unwrap();
    let vendor_pdf = manuals_dir.join("vendor-drop.pdf");
    fs::write(&vendor_pdf, blank_pdf(1)).unwrap();

    env.run_text(["root", "add", "manuals", manuals_dir.to_str().unwrap()]);
    let added = env.run_text(["add", vendor_pdf.to_str().unwrap(), "--alias", "vendor-pdf"]);

    // Default policy on `rpin add` is `internal`, `unrestricted`, `quarantine: false`.
    // Trying to downgrade `internal` -> `public` must fail closed with `policy_denied` (31).
    env.run_err(
        ["policy", "vendor-pdf", "--sensitivity", "public"],
        31,
        "policy_denied",
    );

    // Tighten to `confidential`, `restricted`, and `quarantine` after capture.
    let updated = env.run_json([
        "policy",
        "vendor-pdf",
        "--sensitivity",
        "confidential",
        "--license",
        "restricted",
        "--quarantine",
        "--json",
    ]);
    assert_eq!(updated["schema_version"], 1);
    assert_eq!(updated["changed"], true);
    assert_eq!(updated["canonical_reference"], "rpin:vendor-pdf");
    assert_eq!(updated["previous_policy"]["sensitivity"], "internal");
    assert_eq!(updated["previous_policy"]["license"], "unrestricted");
    assert_eq!(updated["previous_policy"]["quarantine"], false);
    assert_eq!(updated["policy"]["sensitivity"], "confidential");
    assert_eq!(updated["policy"]["license"], "restricted");
    assert_eq!(updated["policy"]["quarantine"], true);

    // Re-running with the same policy is idempotent (`changed: false`) and text mode returns `rpin:<asset_id>`.
    let repeat_json = env.run_json(["policy", "vendor-pdf", "--quarantine", "--json"]);
    assert_eq!(repeat_json["changed"], false);
    let repeat_text = env.run_text(["policy", "vendor-pdf", "--quarantine"]);
    assert_eq!(repeat_text, added);

    // Attempting to downgrade `license` from `restricted` -> `unrestricted` fails with `policy_denied` (31).
    env.run_err(
        ["policy", "vendor-pdf", "--license", "unrestricted"],
        31,
        "policy_denied",
    );

    // Re-registration must also preserve the stricter policy.
    env.run_text([
        "add",
        vendor_pdf.to_str().unwrap(),
        "--sensitivity",
        "public",
        "--license",
        "unrestricted",
    ]);
    let preserved = env.run_json(["resolve", "rpin:vendor-pdf"]);
    assert_eq!(preserved["policy"]["sensitivity"], "confidential");
    assert_eq!(preserved["policy"]["license"], "restricted");
    assert_eq!(preserved["policy"]["quarantine"], true);

    env.run_err(
        ["policy", "vendor-pdf", "--sensitivity", "public", "--admin"],
        10,
        "invalid_reference",
    );
    let downgraded = env.run_json([
        "policy",
        "vendor-pdf",
        "--sensitivity",
        "public",
        "--license",
        "unrestricted",
        "--unquarantine",
        "--admin",
        "--reason",
        "approved vendor document after manual review",
        "--json",
    ]);
    assert_eq!(downgraded["admin_override"], true);
    assert_eq!(downgraded["policy"]["sensitivity"], "public");
    assert_eq!(downgraded["policy"]["license"], "unrestricted");
    assert_eq!(downgraded["policy"]["quarantine"], false);
    let conn = rusqlite::Connection::open(&env.db_path).unwrap();
    let (admin_override, reason): (i64, String) = conn
        .query_row(
            "SELECT admin_override, reason
             FROM policy_events
             ORDER BY event_id DESC
             LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(admin_override, 1);
    assert_eq!(reason, "approved vendor document after manual review");

    // Opening the newly quarantined PDF must only reveal in Explorer and never launch SumatraPDF.
    env.run_text(["policy", "vendor-pdf", "--quarantine"]);
    let launch_plan = env.run_json(["open", "--dry-run", "rpin:vendor-pdf#page=1"]);
    assert_eq!(launch_plan["action"], "reveal_in_file_manager");
}

#[test]
fn descriptive_metadata_supports_root_tags_frontmatter_curation_and_filtered_list() {
    let env = TestEnv::new();
    let manuals_dir = env.root().join("manuals");
    fs::create_dir_all(&manuals_dir).unwrap();
    let sheet_md = manuals_dir.join("atc-alarm-501.md");
    fs::write(
        &sheet_md,
        b"---\ntitle: \"Okuma ATC Alarm 501 Cheatsheet\"\ntags: [Okuma, atc]\n---\n# Step 14\nCheck ARM_HOME\n",
    )
    .unwrap();
    let okuma_pdf = manuals_dir.join("osp-p300.pdf");
    fs::write(&okuma_pdf, b"%PDF-1.7 okuma osp-p300").unwrap();

    // 1. Register root with default inherited tags (`cheatpaths` pattern).
    env.run_text([
        "root",
        "add",
        "manuals",
        manuals_dir.to_str().unwrap(),
        "--tag",
        "cnc;manual",
    ]);
    let roots = env.run_json(["root", "list"]);
    assert_eq!(roots[0]["tags"], serde_json::json!(["cnc", "manual"]));

    // 2. Capturing the `.md` file automatically extracts YAML frontmatter `title` and `tags`
    // and merges them with the root's inherited tags.
    let cap_md = env.run_json([
        "capture",
        sheet_md.to_str().unwrap(),
        "--alias",
        "atc-501",
        "--lines",
        "5-6",
        "--json",
    ]);
    assert_eq!(cap_md["title"], "Okuma ATC Alarm 501 Cheatsheet");
    assert_eq!(
        cap_md["markdown_link"],
        "[Okuma ATC Alarm 501 Cheatsheet](rpin:atc-501#L5-L6)"
    );
    assert_eq!(
        cap_md["tags"],
        serde_json::json!(["atc", "cnc", "manual", "okuma"])
    );
    assert!(cap_md["captured_at"].as_u64().unwrap() > 0);

    // 3. Register the PDF and curate its metadata post-capture via `rpin meta`.
    env.run_text(["add", okuma_pdf.to_str().unwrap(), "--alias", "okuma-svc"]);
    let curated = env.run_json([
        "meta",
        "okuma-svc",
        "--title",
        "Okuma OSP-P300 Maintenance Manual",
        "--notes",
        "Scanned from Machine #17 electrical cabinet binder",
        "--tag",
        "okuma,spindle",
        "--untag",
        "cnc",
        "--json",
    ]);
    assert_eq!(curated["changed"], true);
    assert_eq!(curated["title"], "Okuma OSP-P300 Maintenance Manual");
    assert_eq!(
        curated["notes"],
        "Scanned from Machine #17 electrical cabinet binder"
    );
    assert_eq!(
        curated["tags"],
        serde_json::json!(["manual", "okuma", "spindle"])
    );

    // 4. Filter `rpin list` by `--tag` and `--query`.
    let spindle_only = env.run_json(["list", "--tag", "spindle"]);
    assert_eq!(spindle_only.as_array().unwrap().len(), 1);
    assert_eq!(spindle_only[0]["canonical_reference"], "rpin:okuma-svc");

    let cabinet_query = env.run_json(["list", "--root", "manuals", "--query", "cabinet"]);
    assert_eq!(cabinet_query.as_array().unwrap().len(), 1);
    assert_eq!(cabinet_query[0]["canonical_reference"], "rpin:okuma-svc");

    // 5. `resolve` and `of` surface the curated metadata.
    let resolved = env.run_json(["resolve", "rpin:okuma-svc"]);
    assert_eq!(resolved["title"], "Okuma OSP-P300 Maintenance Manual");
    assert_eq!(
        resolved["tags"],
        serde_json::json!(["manual", "okuma", "spindle"])
    );
}

#[test]
fn frontmatter_extraction_survives_multibyte_character_split_at_read_window_edge() {
    let temp = TempDir::new().expect("create temp dir");
    let md_path = temp.path().join("boundary.md");

    // Frontmatter at the top, then padding so that the 4096-byte read window
    // cuts a multi-byte UTF-8 character ('€', 3 bytes) in half.
    let frontmatter = "---\ntitle: Boundary Doc\ntags: [edge]\n---\n";
    let mut content = String::from(frontmatter);
    while content.len() < 4095 {
        content.push('x');
    }
    content.push('€');
    assert!(content.len() > 4096);
    fs::write(&md_path, &content).expect("write markdown file");

    let (title, tags) = rpin::registry::extract_markdown_frontmatter(&md_path);
    assert_eq!(title.as_deref(), Some("Boundary Doc"));
    assert_eq!(tags, vec!["edge".to_owned()]);
}

#[test]
fn repair_dry_run_flags_size_changed_unhashed_file_matching_audit() {
    let env = TestEnv::new();
    let manuals_dir = env.root().join("manuals");
    fs::create_dir_all(&manuals_dir).unwrap();
    let pdf = manuals_dir.join("manual.pdf");
    fs::write(&pdf, b"%PDF-1.7 original").unwrap();

    env.run_text(["root", "add", "manuals", manuals_dir.to_str().unwrap()]);
    // `rpin add` records size_bytes without hashing (lazy SHA-256).
    env.run_text(["add", pdf.to_str().unwrap(), "--alias", "unhashed-manual"]);

    // Modify the file in place with a different length before any `resolve`.
    fs::write(&pdf, b"%PDF-1.7 modified with extra annotation bytes").unwrap();

    let audit = env.run_json(["audit", "--json"]);
    assert_eq!(audit["summary"]["hash_mismatch_assets"], 1);

    let repair = env.run_json(["repair", "--dry-run", "unhashed-manual"]);
    assert_eq!(
        repair["entries"][0]["outcome"],
        "hash_mismatch_needs_revalidate"
    );
}

#[test]
fn first_fingerprint_requires_revalidation_if_the_registered_size_changed() {
    let env = TestEnv::new();
    let file = env.root().join("manual.txt");
    fs::write(&file, b"initial").unwrap();
    env.run_text(["root", "add", "docs", env.root().to_str().unwrap()]);
    let reference = env.run_text(["add", file.to_str().unwrap()]);
    fs::write(&file, b"edited before first hash").unwrap();
    fs::write(&env.clipboard_file, b"previous link").unwrap();

    for args in [
        vec!["resolve", &reference],
        vec!["capture", file.to_str().unwrap(), "--copy"],
        vec!["export"],
    ] {
        let error = env.run_err(args, 22, "missing_file");
        assert!(error.contains("revalidate"), "{error}");
        let preview = env.run_json(["revalidate", "--dry-run", "--json", &reference]);
        assert!(preview["previous_sha256"].is_null());
        assert_eq!(preview["previous_size_bytes"], 7);
    }
    assert_eq!(env.run_json(["history"]), serde_json::json!([]));
    assert_eq!(fs::read(&env.clipboard_file).unwrap(), b"previous link");

    env.run_text(["revalidate", &reference]);
    assert_eq!(
        env.run_json(["resolve", &reference])["verification"]["state"],
        "verified"
    );
    assert_eq!(env.run_text(["capture", file.to_str().unwrap()]), reference);
}

#[test]
fn clipboard_retry_command_targets_the_captured_registry_not_default() {
    let env = TestEnv::new();
    let blue_db = Path::new("blue $budget's files").join("blue.sqlite3");
    let docs = env.root().join("docs");
    fs::create_dir_all(&docs).unwrap();
    let red_pdf = docs.join("red.pdf");
    let blue_pdf = docs.join("blue.pdf");
    fs::write(&red_pdf, b"%PDF-1.7 red").unwrap();
    fs::write(&blue_pdf, b"%PDF-1.7 blue").unwrap();

    // Both registries will have event 1, with different clipboard payloads.
    env.run_text(["root", "add", "docs", docs.to_str().unwrap()]);
    env.run_text([
        "capture",
        red_pdf.to_str().unwrap(),
        "--alias",
        "red",
        "--copy",
    ]);
    let run_with_default = |args: &[&str], clip: &Path| {
        Command::new(env!("CARGO_BIN_EXE_rpin"))
            .current_dir(env.root())
            .args(args)
            .env("RPIN_DB", &env.db_path)
            .env("RPIN_CLIPBOARD_FILE", clip)
            .output()
            .unwrap()
    };
    // Capture `rpin:blue` in `blue_db` via `--db`, with an unusable clipboard.
    assert!(
        run_with_default(
            &[
                "--db",
                blue_db.to_str().unwrap(),
                "root",
                "add",
                "docs",
                docs.to_str().unwrap()
            ],
            &env.clipboard_file,
        )
        .status
        .success()
    );
    let unusable_clipboard = env.root().join("clipboard-dir");
    fs::create_dir_all(&unusable_clipboard).unwrap();
    let failed = run_with_default(
        &[
            "--db",
            blue_db.to_str().unwrap(),
            "capture",
            blue_pdf.to_str().unwrap(),
            "--alias",
            "blue",
            "--copy",
        ],
        &unusable_clipboard,
    );
    assert_eq!(failed.status.code(), Some(30));
    let stderr = String::from_utf8(failed.stderr).unwrap();
    let (_, command) = stderr
        .trim_end()
        .rsplit_once("run: ")
        .expect("retry command");
    let bin_dir = Path::new(env!("CARGO_BIN_EXE_rpin")).parent().unwrap();
    let search_path = std::env::var_os("PATH").unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin_dir.to_owned()).chain(std::env::split_paths(&search_path)),
    )
    .unwrap();
    #[cfg(windows)]
    let mut shell = Command::new("powershell");
    #[cfg(windows)]
    shell.args(["-NoProfile", "-NonInteractive", "-Command"]);
    #[cfg(not(windows))]
    let mut shell = Command::new("sh");
    #[cfg(not(windows))]
    shell.arg("-c");
    let retry = shell
        .arg(command)
        .current_dir(&docs)
        .env("PATH", path)
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_CLIPBOARD_FILE", &env.clipboard_file)
        .output()
        .unwrap();
    assert!(
        retry.status.success(),
        "{}",
        String::from_utf8_lossy(&retry.stderr)
    );
    assert_eq!(
        fs::read_to_string(&env.clipboard_file).unwrap(),
        "rpin:blue"
    );
}

#[test]
fn application_rejects_conflicting_copy_requests_before_opening_registry() {
    use rpin::application::{Application, CaptureSource};
    use rpin::{CaptureOutputFlags, CopiedForm};

    let env = TestEnv::new();
    let flags = CaptureOutputFlags {
        copy: true,
        copied_form: Some(CopiedForm::Markdown),
        ..CaptureOutputFlags::default()
    };
    let err = Application::new(&env.db_path)
        .capture(
            &env.root().join("file"),
            &rpin::capture::CaptureOptions::default(),
            flags,
            CaptureSource::Cli,
        )
        .unwrap_err();
    assert!(
        err.detail
            .contains("cannot combine --copy with --copied-form"),
        "{err}"
    );
    assert!(!env.db_path.exists());
}

#[test]
fn external_adapter_copied_form_records_markdown_and_replays_from_history() {
    let env = TestEnv::new();
    let src_dir = env.root().join("src");
    fs::create_dir_all(&src_dir).unwrap();
    let code_file = src_dir.join("main.rs");
    fs::write(&code_file, b"fn main() {\n    println!(\"ok\");\n}\n").unwrap();
    env.run_text(["root", "add", "src", src_dir.to_str().unwrap()]);

    // Simulate VS Code capture with `copyAsMarkdown: true`: passes `--copied-form markdown`
    // without `--copy` so VS Code performs clipboard delivery itself.
    let md_out = Command::new(env!("CARGO_BIN_EXE_rpin"))
        .args([
            "capture",
            code_file.to_str().unwrap(),
            "--alias",
            "main-rs",
            "--lines",
            "1-2",
            "--json",
            "--copied-form",
            "markdown",
        ])
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_CLIPBOARD_FILE", &env.clipboard_file)
        .env("RPIN_CAPTURE_SOURCE", "vscode")
        .output()
        .unwrap();
    assert_eq!(
        md_out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&md_out.stderr)
    );
    assert!(
        !env.clipboard_file.exists(),
        "--copied-form must not invoke rpin clipboard delivery"
    );

    // Also simulate `copyAsMarkdown: false` (`--copied-form uri`).
    let uri_out = Command::new(env!("CARGO_BIN_EXE_rpin"))
        .args([
            "capture",
            code_file.to_str().unwrap(),
            "--lines",
            "2-3",
            "--json",
            "--copied-form",
            "uri",
        ])
        .env("RPIN_DB", &env.db_path)
        .env("RPIN_CLIPBOARD_FILE", &env.clipboard_file)
        .env("RPIN_CAPTURE_SOURCE", "vscode")
        .output()
        .unwrap();
    assert_eq!(uri_out.status.code(), Some(0));

    let history = env.run_json(["history", "--asset", "main-rs"]);
    let events = history.as_array().unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["source"], "vscode");
    assert_eq!(events[0]["copy_requested"], true);
    assert_eq!(events[0]["copied_form"], "uri");
    assert_eq!(events[1]["source"], "vscode");
    assert_eq!(events[1]["copy_requested"], true);
    assert_eq!(events[1]["copied_form"], "markdown");

    let md_event_id = events[1]["event_id"].to_string();
    let uri_event_id = events[0]["event_id"].to_string();
    env.run_text(["history", "copy", &md_event_id]);
    assert_eq!(
        fs::read_to_string(&env.clipboard_file).unwrap(),
        "[main.rs](rpin:main-rs#L1-L2)"
    );
    env.run_text(["history", "copy", &uri_event_id]);
    assert_eq!(
        fs::read_to_string(&env.clipboard_file).unwrap(),
        "rpin:main-rs#L2-L3"
    );

    // Combining `--copy` and `--copied-form` is rejected.
    env.run_err(
        [
            "capture",
            code_file.to_str().unwrap(),
            "--copy",
            "--copied-form",
            "markdown",
        ],
        10,
        "invalid_reference",
    );
}
