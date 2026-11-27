use std::ffi::OsString;
use std::process::Command;

fn non_unicode_file_name() -> OsString {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        OsString::from_vec(b"bad\xFF.txt".to_vec())
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        // An unpaired surrogate is a legal NTFS name unit with no Unicode scalar value.
        OsString::from_wide(&[0x62, 0x61, 0x64, 0xD800, 0x2E, 0x74, 0x78, 0x74])
    }
}

#[test]
fn a_file_name_that_is_not_unicode_is_refused_with_a_typed_error() {
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("unused.sqlite3");
    let name = non_unicode_file_name();
    for (exe, command) in [
        (env!("CARGO_BIN_EXE_rpin"), "add"),
        (env!("CARGO_BIN_EXE_rpin-open"), "capture"),
    ] {
        let output = Command::new(exe)
            .arg(command)
            .arg(&name)
            .env("RPIN_DB", &db)
            .env("RPIN_NO_GUI_DIALOG", "1")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(10), "{exe}");
        assert_eq!(output.stdout, b"", "{exe}");
    }
    let output = Command::new(env!("CARGO_BIN_EXE_rpin"))
        .arg("add")
        .arg(&name)
        .env("RPIN_DB", &db)
        .output()
        .unwrap();
    let message = String::from_utf8(output.stderr).unwrap();
    assert!(
        message.starts_with("invalid_reference: ") && message.contains("not valid Unicode"),
        "{message}"
    );
    assert!(!db.exists());
}

#[test]
fn parse_prints_only_the_canonical_reference() {
    let output = Command::new(env!("CARGO_BIN_EXE_rpin"))
        .args(["parse", "rpin:okuma-svc#page=0142"])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"rpin:okuma-svc#page=142\n");
    assert_eq!(output.stderr, b"");
}

#[test]
fn parse_failures_use_the_contracted_exit_codes() {
    for (input, code, kind) in [
        ("rpin:x#page=0", 10, "invalid_reference"),
        ("kref:x#page=1", 10, "invalid_reference"),
        ("rpin:x#unknown=1", 11, "unsupported_fragment"),
        ("rpin:x#page=label:5-12", 11, "unsupported_fragment"),
        ("rpin:x#annot=abc123", 11, "unsupported_fragment"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_rpin"))
            .args(["parse", input])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(code), "{input}");
        assert_eq!(output.stdout, b"", "{input}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.starts_with(&format!("{kind}: ")), "{stderr}");
    }
}

#[test]
fn unknown_options_and_missing_values_identify_the_argument_and_exit_two() {
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("unused.sqlite3");
    for args in [
        &["list", "--bogus"][..],
        &["add", ".", "--bogus"],
        &["capture", ".", "--bogus"],
        &["root", "add", "docs", ".", "--bogus"],
        &["open", "rpin:x", "--bogus"],
        &["resolve", "--bogus"],
        &["audit", "--bogus"],
        &["--db"],
        &["history", "--limit"],
        &["list", "--query"],
        &["add", ".", "--alias"],
        &["capture", ".", "--page"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_rpin"))
            .args(args)
            .env("RPIN_DB", &db)
            .output()
            .unwrap();
        let message = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}: {message}");
        assert!(
            message.contains(*args.last().unwrap()),
            "{args:?}: {message}"
        );
        assert_eq!(output.stdout, b"", "{args:?}");
    }
    assert!(!db.exists());
}

#[test]
fn help_flags_and_subcommand_help_exit_zero_on_stdout() {
    for args in [
        vec!["--help"],
        vec!["-h"],
        vec!["help"],
        vec!["--db", "unused.sqlite3", "--help"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_rpin"))
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{args:?}");
        assert_eq!(output.stderr, b"", "{args:?}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(stdout.contains("Rootpin (rpin)"), "{stdout}");
        assert!(stdout.contains("Exit Codes:"), "{stdout}");
    }

    for (args, needle) in [
        (vec!["capture", "--help"], "--folder-member"),
        (vec!["capture", "-h"], "--pin-git"),
        (
            vec!["--db", "unused.sqlite3", "capture", "--help"],
            "--copy",
        ),
        (vec!["help", "capture"], "--markdown"),
        (vec!["root", "--help"], "rpin root add"),
        (vec!["root", "add", "--help"], "--tag"),
        (vec!["help", "root", "add"], "rpin root list"),
        (vec!["open", "--help"], "--dry-run"),
        (vec!["policy", "--help"], "--unquarantine"),
        (vec!["export", "--help"], "--out"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_rpin"))
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{args:?}");
        assert_eq!(output.stderr, b"", "{args:?}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(
            stdout.contains(needle),
            "expected '{needle}' in help for {args:?}, got:\n{stdout}"
        );
    }

    let unknown = Command::new(env!("CARGO_BIN_EXE_rpin"))
        .args(["help", "nonexistent-command"])
        .output()
        .unwrap();
    assert_eq!(unknown.status.code(), Some(2));
    assert_eq!(unknown.stdout, b"");
    let stderr = String::from_utf8(unknown.stderr).unwrap();
    assert!(stderr.contains("rpin --help"), "{stderr}");
}
#[test]
fn saved_annotation_selector_round_trips() {
    let reference = format!("rpin:manual#annot=v1.2.{}", "ab".repeat(32));
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_rpin"))
        .args(["parse", &reference])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), reference);
}
