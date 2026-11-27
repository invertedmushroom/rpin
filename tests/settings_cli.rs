#[path = "support/pdf.rs"]
mod pdf;
use pdf::blank_pdf;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::TempDir;

const SETTING_VARIABLES: [&str; 10] = [
    "RPIN_DB",
    "RPIN_SUMATRAPDF",
    "RPIN_SUMATRAPDF_ANNOTATIONS",
    "RPIN_ZATHURA",
    "RPIN_OKULAR",
    "RPIN_EVINCE",
    "RPIN_VSCODE",
    "RPIN_MPV",
    "RPIN_IMAGE_VIEWER",
    "RPIN_FILE_MANAGER",
];

/// A machine with no settings in the environment and no viewers installed.
struct Machine {
    temp: TempDir,
    settings: PathBuf,
    db: PathBuf,
    empty: PathBuf,
}

impl Machine {
    fn new() -> Self {
        let temp = TempDir::new().unwrap();
        let empty = temp.path().join("empty");
        fs::create_dir(&empty).unwrap();
        Self {
            settings: temp.path().join("config.toml"),
            db: temp.path().join("registry.sqlite3"),
            empty,
            temp,
        }
    }

    fn root(&self) -> &Path {
        self.temp.path()
    }

    fn program(&self, name: &str) -> PathBuf {
        let path = self.root().join(name);
        fs::write(&path, b"stub program").unwrap();
        rpin::registry::canonicalize_clean(&path).unwrap()
    }

    fn command(&self, exe: &str) -> Command {
        let mut command = Command::new(exe);
        command
            .env("RPIN_CONFIG", &self.settings)
            .env("PATH", &self.empty);
        for variable in SETTING_VARIABLES {
            command.env_remove(variable);
        }
        // Hide programs installed on the machine running the test.
        for install_root in ["LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)"] {
            command.env(install_root, &self.empty);
        }
        command
    }

    fn rpin(&self) -> Command {
        self.command(env!("CARGO_BIN_EXE_rpin"))
    }

    /// Register a three-page PDF as `rpin:manual` in `self.db`.
    fn register_manual(&self) -> String {
        let pdf = self.root().join("manual.pdf");
        fs::write(&pdf, blank_pdf(3)).unwrap();
        let db = self.db.to_str().unwrap();
        for args in [
            vec![
                "--db",
                db,
                "root",
                "add",
                "docs",
                self.root().to_str().unwrap(),
            ],
            vec![
                "--db",
                db,
                "add",
                pdf.to_str().unwrap(),
                "--alias",
                "manual",
            ],
        ] {
            ok(&self.rpin().args(args).output().unwrap());
        }
        rpin::registry::canonicalize_clean(&pdf)
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned()
    }
}

fn ok(output: &Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn literal(path: &Path) -> String {
    format!("'{}'", path.display())
}

#[test]
fn a_viewer_named_in_the_settings_file_opens_links_without_any_environment() {
    let machine = Machine::new();
    machine.register_manual();
    let viewer = machine.program("zathura");
    fs::write(
        &machine.settings,
        format!("# my viewers\nzathura = {}\n", literal(&viewer)),
    )
    .unwrap();

    let output = machine
        .rpin()
        .args(["--db", machine.db.to_str().unwrap()])
        .args(["open", "--dry-run", "rpin:manual#page=2"])
        .output()
        .unwrap();
    let plan: Value = serde_json::from_str(&ok(&output)).unwrap();
    assert_eq!(plan["handler"], "zathura");
    assert_eq!(plan["program"], viewer.to_str().unwrap());
}

fn plan(machine: &Machine, reference: &str, configure: &dyn Fn(&mut Command)) -> Value {
    let mut command = machine.rpin();
    command
        .args(["--db", machine.db.to_str().unwrap()])
        .args(["open", "--dry-run", reference]);
    configure(&mut command);
    serde_json::from_str(&ok(&command.output().unwrap())).unwrap()
}

#[test]
fn the_environment_wins_over_the_settings_file_and_quarantine_over_both() {
    let machine = Machine::new();
    machine.register_manual();
    let from_file = machine.program("zathura-from-file");
    let from_environment = machine.program("zathura-from-environment");
    let file_manager = machine.program("file-manager");
    fs::write(
        &machine.settings,
        format!(
            "zathura = {}\nfile_manager = {}\n",
            literal(&from_file),
            literal(&file_manager)
        ),
    )
    .unwrap();
    let program = |configure: &dyn Fn(&mut Command)| {
        plan(&machine, "rpin:manual#page=2", configure)["program"].clone()
    };

    assert_eq!(program(&|_| {}), from_file.to_str().unwrap());
    assert_eq!(
        program(&|command| {
            command.env("RPIN_ZATHURA", &from_environment);
        }),
        from_environment.to_str().unwrap()
    );
    assert_eq!(
        program(&|command| {
            command.env("RPIN_ZATHURA", "");
        }),
        from_file.to_str().unwrap(),
        "an empty variable counts as unset"
    );

    let db = machine.db.to_str().unwrap();
    ok(&machine
        .rpin()
        .args(["--db", db, "policy", "manual", "--quarantine"])
        .output()
        .unwrap());
    let quarantined = plan(&machine, "rpin:manual#page=2", &|_| {});
    assert_eq!(quarantined["action"], "reveal_in_file_manager");
    assert_eq!(quarantined["program"], file_manager.to_str().unwrap());
}

fn open_error(machine: &Machine, configure: &dyn Fn(&mut Command)) -> (Option<i32>, String) {
    let mut command = machine.rpin();
    command.args(["--db", machine.db.to_str().unwrap()]).args([
        "open",
        "--dry-run",
        "rpin:manual#page=2",
    ]);
    configure(&mut command);
    let output = command.output().unwrap();
    assert!(output.stdout.is_empty(), "a plan was printed");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn a_broken_settings_file_stops_the_action_and_names_the_problem() {
    let machine = Machine::new();
    machine.register_manual();
    let missing_program = format!("zathura = {}\n", literal(&machine.root().join("gone")));
    for (settings, code, kind, named) in [
        (
            "zathrua = '/usr/bin/zathura'\n",
            10,
            "invalid_reference: ",
            "zathrua",
        ),
        ("zathura = \n", 10, "invalid_reference: ", "line 1"),
        ("zathura = 5\n", 10, "invalid_reference: ", "string"),
        (
            "zathura = 'bin/zathura'\n",
            10,
            "invalid_reference: ",
            "absolute",
        ),
        (
            missing_program.as_str(),
            30,
            "handler_unavailable: ",
            "`zathura`",
        ),
    ] {
        fs::write(&machine.settings, settings).unwrap();
        let (status, message) = open_error(&machine, &|_| {});
        assert_eq!(status, Some(code), "{settings}: {message}");
        assert!(message.starts_with(kind), "{settings}: {message}");
        assert!(message.contains(named), "{settings}: {message}");
        assert!(
            message.contains(machine.settings.to_str().unwrap()),
            "{settings}: {message}"
        );
    }

    // The file is read only for a setting the environment does not supply.
    let viewer = machine.program("zathura");
    let configured = plan(&machine, "rpin:manual#page=2", &|command| {
        command.env("RPIN_ZATHURA", &viewer);
    });
    assert_eq!(configured["program"], viewer.to_str().unwrap());
}

#[test]
fn a_settings_file_that_is_missing_or_unreadable_is_reported() {
    let machine = Machine::new();
    machine.register_manual();
    let (status, message) = open_error(&machine, &|_| {});
    assert_eq!(status, Some(22), "{message}");
    assert!(
        message.starts_with("missing_file: ")
            && message.contains(machine.settings.to_str().unwrap()),
        "{message}"
    );

    fs::create_dir(&machine.settings).unwrap();
    let (status, message) = open_error(&machine, &|_| {});
    assert_eq!(status, Some(40), "{message}");
    assert!(message.starts_with("storage_error: "), "{message}");
}

#[test]
fn the_registry_path_can_come_from_the_settings_file() {
    let machine = Machine::new();
    machine.register_manual();
    fs::write(
        &machine.settings,
        format!("db = {}\n", literal(&machine.db)),
    )
    .unwrap();
    let assets = || -> usize {
        let listed: Value =
            serde_json::from_str(&ok(&machine.rpin().arg("list").output().unwrap())).unwrap();
        listed.as_array().unwrap().len()
    };
    assert_eq!(assets(), 1);

    // A clicked link or Explorer action starts the handler with no variables set.
    let note = machine.root().join("note.txt");
    fs::write(&note, b"note").unwrap();
    let captured = machine
        .command(env!("CARGO_BIN_EXE_rpin-open"))
        .args(["capture", note.to_str().unwrap(), "--copy"])
        .env("RPIN_NO_GUI_DIALOG", "1")
        .env("RPIN_CLIPBOARD_FILE", machine.root().join("clipboard.txt"))
        .output()
        .unwrap();
    ok(&captured);
    assert_eq!(assets(), 2);

    // The command line and the environment still choose another registry.
    let other = machine.root().join("other.sqlite3");
    let elsewhere = [
        machine
            .rpin()
            .args(["--db", other.to_str().unwrap(), "list"])
            .output()
            .unwrap(),
        machine
            .rpin()
            .arg("list")
            .env("RPIN_DB", &other)
            .output()
            .unwrap(),
    ];
    for output in elsewhere {
        let message = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(22), "{message}");
        assert!(message.contains("other.sqlite3"), "{message}");
    }
}

#[test]
fn the_settings_file_is_found_in_the_user_configuration_directory() {
    let machine = Machine::new();
    machine.register_manual();
    let viewer = machine.program("zathura");
    let directory = machine.root().join("user-config");
    fs::create_dir_all(directory.join("rpin")).unwrap();
    fs::write(
        directory.join("rpin").join("config.toml"),
        format!("zathura = {}\n", literal(&viewer)),
    )
    .unwrap();
    #[cfg(windows)]
    let variable = "LOCALAPPDATA";
    #[cfg(unix)]
    let variable = "XDG_CONFIG_HOME";

    let found = plan(&machine, "rpin:manual#page=2", &|command| {
        command.env_remove("RPIN_CONFIG").env(variable, &directory);
    });
    assert_eq!(found["program"], viewer.to_str().unwrap());

    // A user without a settings file is not an error.
    let (status, message) = open_error(&machine, &|command| {
        command
            .env_remove("RPIN_CONFIG")
            .env(variable, &machine.empty)
            .env("HOME", &machine.empty);
    });
    assert_eq!(status, Some(30), "{message}");

    #[cfg(unix)]
    {
        let home = machine.root().join("home");
        fs::create_dir_all(home.join(".config")).unwrap();
        fs::rename(directory.join("rpin"), home.join(".config").join("rpin")).unwrap();
        let found = plan(&machine, "rpin:manual#page=2", &|command| {
            command
                .env_remove("RPIN_CONFIG")
                .env_remove("XDG_CONFIG_HOME")
                .env("HOME", &home);
        });
        assert_eq!(found["program"], viewer.to_str().unwrap());
    }
}

#[test]
fn a_clicked_link_with_a_broken_settings_file_still_leaves_a_log_entry() {
    let machine = Machine::new();
    fs::write(&machine.settings, "zathrua = '/usr/bin/zathura'\n").unwrap();
    let data = machine.root().join("data");
    let output = machine
        .command(env!("CARGO_BIN_EXE_rpin-open"))
        .arg("rpin:manual")
        .env("LOCALAPPDATA", &data)
        .env("RPIN_NO_GUI_DIALOG", "1")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(10));
    assert!(String::from_utf8_lossy(&output.stderr).contains("zathrua"));
    let log = fs::read_to_string(data.join("rpin").join("rpin-open.log")).unwrap();
    assert!(log.contains("unknown setting 'zathrua'"), "{log}");
}
