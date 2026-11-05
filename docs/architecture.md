# Architecture Reference

This document describes implemented behavior only. Proposals and unbuilt scope belong in [`docs/plan/`](plan/README.md).

## Overview

`rpin` (Rootpin) is a local-first asset registry and reference resolver divided into five core subsystems:

- **Identity, storage roots, and resolution:** `rpin` crate/CLI, `rpin:` URI scheme, `%LOCALAPPDATA%\rpin\registry.sqlite3` default storage, immutable 128-bit Crockford Base32 asset IDs, active/retired aliases, lazy SHA-256 verification (distinguishing `"verified"` standalone/Git-pinned files from `"folder_member"` members), and Git `@<revision>` commit verification.
- **Capture and safe opening:** `rpin capture` (`--json`, `--copy`, `--markdown`, `--folder-member`, `--page`, `--lines`, `--pin-git`, optional aliases), `rpin open [--dry-run]`, windowless `rpin-open` protocol and context-menu handler (`HKCU\Software\Classes` with foreign-handler ownership verification), [`editors/vscode-rpin/`](../editors/vscode-rpin/README.md) VS Code selection capture, and [`editors/sumatrapdf/`](../editors/sumatrapdf/README.md) `SumatraPDF` current-page capture.
- **Inspection, audit, repair, and revalidation:** reverse lookup (`rpin of <path>`), read-only `rpin audit [--json]` (distinguishing `offline_root` from `missing_file` and `hash_mismatch`), guided relocation `rpin repair [--dry-run] [<asset>]`, explicit `rpin relink <asset> (<path> | --scan)`, and explicit in-place `rpin revalidate [--dry-run] [--json] <asset>` (with old-vs-new SHA-256 and byte-size preview).
- **Portable identities (`src/manifest.rs`):** metadata-only, versioned manifest export (`rpin export [--root <name>] [--out <file>]`) and transactional import (`rpin import [--dry-run] [--map-root <from>=<to>] <file>`) with root remapping, on-disk verification/absence reporting, monotonic policy merging, and deterministic conflict detection.

### Core Subsystems

- **URI parsing and canonicalization (`src/reference.rs`):** parses opaque `rpin:` URIs as well as `rpin://` and `rpin://<asset>/` authority forms produced by Logseq and Windows `ShellExecute`, validates portable member names and typed fragments (`#page=`, `#L`, `#t=`, `#xywh=`, plus reserved `#annot=<id>`), rejects legacy `kref:` schemes, and formats canonical opaque `rpin:` URIs without filesystem access.
- **Machine-local SQLite registry and resolver (`src/registry.rs`):** manages storage root mappings (`roots`), registered file/folder assets (`assets`), and immutable human-readable aliases (`aliases`, including `retired` state) in `%LOCALAPPDATA%\rpin\registry.sqlite3` (or `RPIN_DB` / `--db <path>`). Stores locations strictly as `(root_name, relative_path)`. Lazily computes and verifies SHA-256 for unchanging files, expands and verifies Git commit revisions (`@<revision>`) against the enclosing Git repository and working tree, validates `#Lx-Ly` line bounds, supports idempotent `capture`, and supports explicit or SHA-256-scanned relinking (`relink --scan`).
- **Reverse lookup, read-only audit, guided repair, and explicit revalidation (`src/audit.rs`):** implements `Registry::capture_outcome()` (`rpin capture --json`), `Registry::reverse_lookup()` (`rpin of <path>`), `Registry::audit()` (`rpin audit [--json]`), `Registry::repair()` (`rpin repair [--dry-run] [<asset>]`), `Registry::revalidate()` (`rpin revalidate <asset>`), and `copy_to_clipboard()` (using `CREATE_NO_WINDOW` on Windows).
- **Safe viewer planning and execution (`src/opener.rs`):** builds a `LaunchPlan` (`Viewer` or `RevealInFileManager`) using direct argument arrays (`std::process::Command::args`), never shell command strings. Quarantined assets are restricted to file-manager reveal (`explorer.exe /select,<path>`). Normal PDFs open in `SumatraPDF` (`-page <N> <path>` or `<path>`). Text, code, config, PLC, and CNC files open in `VS Code` (`Code.exe --reuse-window --goto <path>:<start>:1` or `--reuse-window <path>`).
- **Windows protocol and Explorer context-menu registration (`src/protocol.rs`, `src/bin/rpin-open.rs`):** `rpin install-protocol` and `rpin uninstall-protocol` manage the per-user `HKCU\Software\Classes\rpin` protocol entry pointing to `rpin-open.exe` (`#![cfg_attr(windows, windows_subsystem = "windows")]`) after verifying ownership. `rpin install-context-menu` and `rpin uninstall-context-menu` manage per-user Windows Explorer context-menu verbs for files and folders pointing to `rpin-open.exe`. When a GUI-triggered open or capture fails, `rpin-open` logs to `%LOCALAPPDATA%\rpin\rpin-open.log` and displays a native Windows warning dialog.

| Module / path | Responsibility | State authority |
| :--- | :--- | :--- |
| `src/reference.rs` | Dependency-free URI parsing, `rpin://` normalization, canonical formatting, and error exit codes | None |
| `src/registry.rs` | SQLite schema, root mappings, asset registration, `capture`, alias lifecycle (`add_alias`, `retire_alias`), lazy SHA-256 verification, Git `@<revision>` verification, `resolve`, and `relink` | Machine-local SQLite (`roots`, `assets`, `aliases`) |
| `src/audit.rs` | Structured `CaptureOutcome`, `of <path>` reverse lookup, read-only `audit`, guided `repair [--dry-run]`, explicit `revalidate`, and clipboard copy | Machine-local SQLite (`roots`, `assets`, `aliases`) |
| `src/manifest.rs` | Versioned `PortableManifest` export (`export_manifest`) and transactional/dry-run import (`import_manifest`) with `--map-root` remapping and conflict checks | Machine-local SQLite (`roots`, `assets`, `aliases`) |
| `src/opener.rs` | Quarantine gate, `SumatraPDF` (`RPIN_SUMATRAPDF`) and `VS Code` (`RPIN_VSCODE`) discovery, `LaunchPlan` construction, and process spawn | None (spawns child viewer/file manager) |
| `src/protocol.rs` | Per-user `HKCU\Software\Classes\rpin` protocol and Explorer context-menu installation, ownership verification, and removal | `HKCU\Software\Classes` (or `RPIN_PROTOCOL_REG_KEY` / `RPIN_CONTEXT_MENU_REG_ROOT`) |
| `src/lib.rs` | Library entry points (`open_with_db`, `open_reference`, `capture_with_db`, `hide_console_window`, CLI flag helpers) | None |
| `src/main.rs` | `rpin` CLI (`parse`, `root add`, `root list`, `list`, `add`, `capture`, `of`, `audit`, `repair`, `revalidate`, `alias`, `alias retire`, `relink`, `resolve`, `open`, `install-protocol`, `uninstall-protocol`, `install-context-menu`, `uninstall-context-menu`) | Delegates to `registry` / `audit` / `protocol` |
| `src/bin/rpin-open.rs` | Windowless `rpin:` protocol handler and Explorer/SumatraPDF `capture` launcher | Appends GUI errors to `%LOCALAPPDATA%\rpin\rpin-open.log` |
| `editors/vscode-rpin/` | VS Code extension for `Copy Reference to Selection` and `Copy Git-Pinned Reference to Selection` | Invokes `rpin capture --lines ... --json` |
| `editors/sumatrapdf/` | `SumatraPDF` `ExternalViewers` integration for capturing the currently viewed PDF page (`--page %p`) | Invokes `rpin-open capture "%1" --page %p [--markdown] --copy` |
| `tests/parse_cli.rs` | CLI `parse` output and exit code tests | None |
| `tests/registry_and_open_cli.rs` | Core registration, moved root, `relink`, quarantine, UTF-8 folder members, and protocol install tests | Temporary directories and isolated registry keys |
| `tests/capture_and_git_cli.rs` | `root list`, `list`, `alias retire`, `capture` (standalone vs. `--folder-member`), VS Code `#L`, and Git `@<revision>` pinning tests | Temporary directories and Git repositories |
| `tests/audit_and_repair_cli.rs` | `capture --json --copy`, windowless `rpin-open capture`, `of`, `audit [--json]`, `repair [--dry-run]`, `revalidate [--dry-run] [--json]`, and foreign protocol/context-menu protection tests | Temporary directories, clipboard file override, and isolated registry keys |
| `tests/portable_manifest_cli.rs` | Cross-machine `export` / `import [--dry-run] [--map-root]`, absent-file visibility, monotonic policy merge, conflict refusal, and traversal containment tests | Temporary directories and isolated per-machine SQLite databases |

## Verification

```powershell
rtk cargo fmt --check
rtk cargo clippy --all-targets -- -D warnings
rtk cargo test
```
