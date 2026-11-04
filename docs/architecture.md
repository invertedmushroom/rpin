# Architecture Reference

This document describes implemented behavior only. Proposals and unbuilt scope belong in [`docs/plan/`](plan/README.md).

## Current state (Milestone 1)

`kref` implements Milestone 1 ("a reference that survives a moved folder"):

- **URI parsing and canonicalization (`src/reference.rs`):** parses opaque `kref:` URIs as well as `kref://` and `kref://<asset>/` authority forms produced by Logseq and Windows `ShellExecute`, validates portable member names and typed fragments (`#page=`, `#L`, `#t=`, `#xywh=`), and formats canonical opaque `kref:` URIs without filesystem access.
- **Machine-local SQLite registry and resolver (`src/registry.rs`):** manages storage root mappings (`roots`), registered file/folder assets (`assets`), and immutable human-readable aliases (`aliases`) in `%LOCALAPPDATA%\kref\kref.sqlite3` (or `KREF_DB` / `--db <path>`). Stores locations strictly as `(root_name, relative_path)`. Lazily computes and verifies SHA-256 on `resolve`, supports explicit path relinking and SHA-256 root scanning (`relink --scan`), and resolves folder members with Unicode NFC + Windows case-insensitive matching while preserving on-disk spelling and root containment.
- **Safe viewer planning and execution (`src/opener.rs`):** builds a `LaunchPlan` (`Viewer` or `RevealInFileManager`) using direct argument arrays (`std::process::Command::args`), never shell command strings. Quarantined assets are restricted to file-manager reveal (`explorer.exe /select,<path>`). Normal PDFs open in `SumatraPDF` (`-page <N> <path>` or `<path>`).
- **Windows protocol registration and windowless launcher (`src/protocol.rs`, `src/bin/kref-open.rs`):** `kref install-protocol` and `kref uninstall-protocol` manage the per-user `HKCU\Software\Classes\kref` protocol entry pointing to `kref-open.exe` (`#![cfg_attr(windows, windows_subsystem = "windows")]`).

| Module / path | Responsibility | State authority |
| :--- | :--- | :--- |
| `src/reference.rs` | Dependency-free URI parsing, `kref://` normalization, canonical formatting, and error exit codes | None |
| `src/registry.rs` | SQLite schema, root mappings, asset registration, immutable aliases, lazy SHA-256 verification, `resolve`, and `relink` | Machine-local SQLite (`roots`, `assets`, `aliases`) |
| `src/opener.rs` | Quarantine gate, `SumatraPDF` discovery (`KREF_SUMATRAPDF`), `LaunchPlan` construction, and process spawn | None (spawns child viewer/file manager) |
| `src/protocol.rs` | Per-user `HKCU\Software\Classes\kref` protocol installation and removal | `HKCU\Software\Classes\kref` (or `KREF_PROTOCOL_REG_KEY`) |
| `src/lib.rs` | Library entry points (`open_with_db`, `open_reference`, CLI flag helpers) | None |
| `src/main.rs` | `kref` CLI (`parse`, `root add`, `add`, `alias`, `relink`, `resolve`, `open`, `install-protocol`, `uninstall-protocol`) | Delegates to `registry` / `protocol` |
| `src/bin/kref-open.rs` | Windowless `kref:` protocol handler binary | Appends errors to `%LOCALAPPDATA%\kref\kref-open.log` |
| `tests/parse_cli.rs` | CLI `parse` output and exit code tests | None |
| `tests/milestone1_cli.rs` | End-to-end Milestone 1 CLI integration tests (moved root, relink, quarantine, UTF-8 members, protocol install) | Temporary directories and isolated registry keys |

## Verification

```powershell
rtk cargo fmt --check
rtk cargo clippy --all-targets -- -D warnings
rtk cargo test
```
