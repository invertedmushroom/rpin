use std::process::Command;

#[test]
fn parse_prints_only_the_canonical_reference() {
    let output = Command::new(env!("CARGO_BIN_EXE_kref"))
        .args(["parse", "kref:okuma-svc#page=0142"])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"kref:okuma-svc#page=142\n");
    assert_eq!(output.stderr, b"");
}

#[test]
fn parse_failures_use_the_contracted_exit_codes() {
    for (input, code, kind) in [
        ("kref:x#page=0", 10, "invalid_reference"),
        ("kref:x#unknown=1", 11, "unsupported_fragment"),
        ("kref:x#page=label:5-12", 11, "unsupported_fragment"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_kref"))
            .args(["parse", input])
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(code), "{input}");
        assert_eq!(output.stdout, b"", "{input}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.starts_with(&format!("{kind}: ")), "{stderr}");
    }
}
