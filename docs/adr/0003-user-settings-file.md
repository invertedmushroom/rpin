# ADR 0003 — A user settings file read by both programs

- **Status:** Accepted
- **Date:** 2026-11-27

## Context

Every setting is an environment variable: the registry path (`RPIN_DB`) and the paths of the viewers and file manager. That works in a terminal and in tests. It fails for the case the product exists for, a clicked link. The desktop starts `rpin-open`, and on Linux a variable exported in a shell startup file does not reach a program the desktop starts. A viewer chosen with `RPIN_OKULAR` in `.bashrc` would apply to `rpin open` in a terminal and be ignored on a click. This behaviour is standard for Linux sessions; it has not been reproduced on a real desktop for this record.

Scenarios the design must satisfy:

1. A user names a viewer once. A link clicked in a notes application, started with no `RPIN_*` variables, opens in that viewer.
2. A script or test sets an environment variable. It wins over the file.
3. The file has a misspelt key, or names a program that does not exist. The action fails, names the file and the key, and launches nothing.
4. No file exists. Behaviour is unchanged.
5. A quarantined asset is opened while a viewer is configured. It is still only revealed.

## Decision

1. `src/settings.rs` owns the settings file: its location, parsing, allowed keys and precedence. It exposes one lookup, by the existing variable name, that returns the configured path and where it came from. `registry::store::default_db_path` and `opener` call it where they read the environment today.
2. The file is TOML with flat keys. A key is the variable name without `RPIN_`, in lower case: `db`, `sumatrapdf`, `sumatrapdf_annotations`, `zathura`, `okular`, `evince`, `vscode`, `mpv`, `image_viewer`, `file_manager`. Each value is an absolute path.
3. Location: `RPIN_CONFIG` when set, which must then exist. Otherwise `%LOCALAPPDATA%\rpin\config.toml` on Windows, and `$XDG_CONFIG_HOME/rpin/config.toml` or `~/.config/rpin/config.toml` on Unix.
4. Precedence: `--db`, then the environment variable, then the settings file, then built-in discovery. An empty environment variable counts as unset.
5. The file fails closed. An unreadable file returns `storage_error` (40). Invalid TOML, an unknown key, a value that is not a string, or a relative path returns `invalid_reference` (10). A configured program that is missing returns `handler_unavailable` (30). Each error names the file and the key. The file is read only when the variable is unset, so a run configured entirely through the environment never touches it.
6. `rpin` never writes the file, and no reference can choose which file is read.
7. `.cargo/config.toml` points `RPIN_CONFIG` at an empty file in the repository, so `cargo test` and `cargo run` never read a developer's own settings.

## Rejected Alternatives

1. **Environment variables only, documented with `~/.config/environment.d`:** No code. It depends on the session manager, needs a new login to take effect, validates nothing, and has no Windows equivalent.
2. **Settings stored in the SQLite registry (`rpin config set`):** One store. The registry's location is itself a setting, the store is not hand-editable, and a registry can be exported or reset.
3. **JSON through the existing `serde_json`:** No new dependency. It allows no comments and needs doubled backslashes in Windows paths.
4. **A hand-written `key = value` parser:** No dependency. Its quoting rules would be ours to specify and test, and it gives no path to tables later.
5. **RON:** Typed enums and nested structures suit Rust data. A flat list of paths uses neither, and the syntax (`Some("…")`, parentheses) is unfamiliar outside Rust. The `ron` crate is at 0.12 with no specification independent of the implementation. TOML has a published 1.x specification, literal strings that hold a Windows path unescaped, and is already the format of `Cargo.toml`.
6. **A process-wide cache of the parsed file:** Fewer reads. Library behaviour would depend on the first call, and the file is a few lines read at most once per lookup.
7. **Behaviour switches in the first version:** None is needed yet. The file gives them a place when one is.

## Consequences

- **Positive:** A setting made once applies to clicked links on every platform. Callers keep asking for a setting by one name and do not know where it came from.
- **Negative / Trade-offs:**
  - *Usability against attack surface.* A persistent file now decides which programs a click starts. It carries the same trust as the user's account and the environment. `file_manager` receives the path of a quarantined file, as `RPIN_FILE_MANAGER` already does.
  - *Strictness against forward compatibility.* Unknown keys are errors, so a misspelling is caught, and an older `rpin` rejects a file written for a newer one.
  - *Dependency against maintenance.* The `toml` crate enlarges both release binaries, which the manifest asks to keep small: on Windows `rpin.exe` grew from 2,461,184 to 2,575,872 bytes (+4.7%) and `rpin-open.exe` from 2,191,360 to 2,311,168 bytes (+5.5%). A hand-written parser would add almost nothing and would have to be specified and tested here.
  - Every key is a compatibility promise. The file is read once per lookup, several times in one `open`.
- **Risks:** The Linux session behaviour in the context is not reproduced here. The macOS location is provisional.
- **Invariants Established:** The settings file entry in [`docs/invariants.md`](../invariants.md); the format is specified in [`docs/contracts/settings.md`](../contracts/settings.md).
