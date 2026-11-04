# Architecture Reference

This document describes implemented behavior only. Proposals and unbuilt scope belong in [`docs/plan/`](plan/README.md).

## Current state (Milestones 1 & 2 + P1/P2 Core CLI)

`kref` implements Milestone 1 (*"a reference that survives a moved folder"*), Milestone 2 (*developer integration, Git revision pinning, VS Code line-range handler, alias retirement, and idempotent capture*), and the P0/P1/P2 core CLI capabilities (*structured `capture --json --copy`, reverse lookup `of <path>`, read-only `audit [--json]`, guided relocation `repair [--dry-run]`, explicit in-place `revalidate`, reserved `#annot=<id>` selector validation, and protocol handler ownership protection*):

- **URI parsing and canonicalization (`src/reference.rs`):** parses opaque `kref:` URIs as well as `kref://` and `kref://<asset>/` authority forms produced by Logseq and Windows `ShellExecute`, validates portable member names and typed fragments (`#page=`, `#L`, `#t=`, `#xywh=`, plus reserved `#annot=<id>`), and formats canonical opaque `kref:` URIs without filesystem access.
- **Machine-local SQLite registry and resolver (`src/registry.rs`):** manages storage root mappings (`roots`), registered file/folder assets (`assets`), and immutable human-readable aliases (`aliases`, including `retired` state) in `%LOCALAPPDATA%\kref\registry.sqlite3` (or `KREF_DB` / `--db <path>`). Stores locations strictly as `(root_name, relative_path)`. Lazily computes and verifies SHA-256 for unchanging files, expands and verifies Git commit revisions (`@<revision>`) against the enclosing Git repository and working tree, validates `#Lx-Ly` line bounds, supports idempotent `capture`, and supports explicit or SHA-256-scanned relinking (`relink --scan`).
- **Reverse lookup, read-only audit, guided repair, and explicit revalidation (`src/audit.rs`):** implements `Registry::capture_outcome()` (`kref capture --json`), `Registry::reverse_lookup()` (`kref of <path>`), `Registry::audit()` (`kref audit [--json]`, distinguishing `offline_root` from `missing_file` and `hash_mismatch`), `Registry::repair()` (`kref repair [--dry-run] [<asset>]`), and `Registry::revalidate()` (`kref revalidate <asset>` for accepting in-place edits/annotations to a tracked document).
- **Safe viewer planning and execution (`src/opener.rs`):** builds a `LaunchPlan` (`Viewer` or `RevealInFileManager`) using direct argument arrays (`std::process::Command::args`), never shell command strings. Quarantined assets are restricted to file-manager reveal (`explorer.exe /select,<path>`). Normal PDFs open in `SumatraPDF` (`-page <N> <path>` or `<path>`). Text, code, config, PLC, and CNC files open in `VS Code` (`Code.exe --reuse-window --goto <path>:<start>:1` or `--reuse-window <path>`).
- **Windows protocol registration and windowless launcher (`src/protocol.rs`, `src/bin/kref-open.rs`):** `kref install-protocol` and `kref uninstall-protocol` manage the per-user `HKCU\Software\Classes\kref` protocol entry pointing to `kref-open.exe` (`#![cfg_attr(windows, windows_subsystem = "windows")]`) after verifying that any pre-existing handler is not owned by a different application.

| Module / path | Responsibility | State authority |
| :--- | :--- | :--- |
| `src/reference.rs` | Dependency-free URI parsing, `kref://` normalization, canonical formatting, and error exit codes | None |
| `src/registry.rs` | SQLite schema, root mappings, asset registration, `capture`, alias lifecycle (`add_alias`, `retire_alias`), lazy SHA-256 verification, Git `@<revision>` verification, `resolve`, and `relink` | Machine-local SQLite (`roots`, `assets`, `aliases`) |
| `src/audit.rs` | Structured `CaptureOutcome`, `of <path>` reverse lookup, read-only `audit`, guided `repair [--dry-run]`, and explicit `revalidate` | Machine-local SQLite (`roots`, `assets`, `aliases`) |
| `src/opener.rs` | Quarantine gate, `SumatraPDF` (`KREF_SUMATRAPDF`) and `VS Code` (`KREF_VSCODE`) discovery, `LaunchPlan` construction, and process spawn | None (spawns child viewer/file manager) |
| `src/protocol.rs` | Per-user `HKCU\Software\Classes\kref` protocol installation, ownership verification, and removal | `HKCU\Software\Classes\kref` (or `KREF_PROTOCOL_REG_KEY`) |
| `src/lib.rs` | Library entry points (`open_with_db`, `open_reference`, clipboard helper `copy_to_clipboard`, CLI flag helpers) | None |
| `src/main.rs` | `kref` CLI (`parse`, `root add`, `root list`, `list`, `add`, `capture`, `of`, `audit`, `repair`, `revalidate`, `alias`, `alias retire`, `relink`, `resolve`, `open`, `install-protocol`, `uninstall-protocol`) | Delegates to `registry` / `audit` / `protocol` |
| `src/bin/kref-open.rs` | Windowless `kref:` protocol handler binary | Appends errors to `%LOCALAPPDATA%\kref\kref-open.log` |
| `tests/parse_cli.rs` | CLI `parse` output and exit code tests | None |
| `tests/milestone1_cli.rs` | Milestone 1 CLI integration tests (moved root, relink, quarantine, UTF-8 members, protocol install) | Temporary directories and isolated registry keys |
| `tests/milestone2_cli.rs` | Milestone 2 CLI integration tests (`root list`, `list`, `alias retire`, `capture`, VS Code `#L`, Git `@<revision>` pinning) | Temporary directories and Git repositories |
| `tests/p1_p2_audit_cli.rs` | P0/P1/P2 CLI integration tests (`capture --json --copy`, `of`, `audit [--json]`, `repair [--dry-run]`, `revalidate`, foreign protocol handler protection) | Temporary directories, clipboard file override, and isolated registry keys |

## Verification

```powershell
rtk cargo fmt --check
rtk cargo clippy --all-targets -- -D warnings
rtk cargo test
```
