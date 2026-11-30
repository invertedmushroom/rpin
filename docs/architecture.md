# Architecture Reference

This document describes implemented behavior only. Proposals and unbuilt scope belong in [`docs/plan/`](plan/README.md). Keep exact identifiers verbatim; link to the owning document instead of restating guarantees — reference syntax and fragments: [`contracts/reference-syntax.md`](contracts/reference-syntax.md), resolution/verification/repair JSON: [`contracts/resolve-json.md`](contracts/resolve-json.md), hard constraints: [`invariants.md`](invariants.md). CLI flags are declared by `src/main.rs` and `rpin help`.

## Overview

`rpin` (Rootpin) is a local-first asset registry and reference resolver. Immutable 128-bit Crockford Base32 asset IDs (plus active/retired aliases) map to `(root_name, relative_path)` locations in `%LOCALAPPDATA%\rpin\registry.sqlite3` (`RPIN_DB` / `--db <path>` override), accompanied by typed descriptive metadata (`title`, `notes`, normalized `tags`, `captured_at`) and append-only capture history. Standalone capture establishes a point-in-time SHA-256 baseline before success; ordinary `add` remains lazy. Git `@<revision>` verification and fail-closed `#xywh=` dimensions guard opening. Subsystems: capture and safe opening (CLI, windowless `rpin:` protocol handler `rpin-open`, Explorer context menu, [VS Code](../editors/vscode-rpin/README.md) and [SumatraPDF](../editors/sumatrapdf/README.md) capture integrations, `mpv` `#t=` video/audio playback, and `RPIN_IMAGE_VIEWER` `#xywh=` region viewing); single and batch resolution (`resolve [--json] [--batch] <ref>...`); filtered listing and durable capture activity (`list`, `history`), inspection, audited CLI policy overrides, metadata curation, and repair (`of`, `audit`, `repair`, `relink`, `revalidate`, `policy`, `meta`); metadata-only portable manifests (`export` / `import`).

### Local registry schema

The pre-release SQLite registry contains only development and test data. Update the creation schema in [`Registry::open`](../src/registry/store.rs) directly. Resetting an existing database requires its owner's approval. Revisit upgrade compatibility before the first release that stores user data.

## Execution Flows

Causal chains (`Trigger -> Guard -> StateMutation -> SideEffect`). Operators: `->` sync step, `=>` return/emission, `::` state read/write, `|` branch/fallback, `&` parallel.

```text
@FLOW [Open]: rpin open <uri> | rpin-open <uri> -> lib::open_with_db -> reference::parse -> Registry::resolve :: roots,assets,aliases -> lazy sha256 | @<revision> check effective quarantine before Git -> verify commit -> opener::plan_launch -> quarantined? RevealInFileManager(Windows shell item selection) | Viewer(SumatraPDF -page <N> | zathura --page=<N> / okular --page <N> / evince --page-index=<N> | no PDF viewer and no fragment => reveal | Code --goto working path / --file-uri committed Git text | mpv --start=<S> [--end=<E> | --pause] | image_viewer --xywh=<x,y,w,h>) -> execute_launch | --dry-run => plan only

@FLOW [Resolve]: rpin resolve [--json] [--batch] <uri>... -> single? Registry::resolve => Resolution | batch/multi? Registry::resolve_batch => BatchResolveReport (exit 0 when ok, else first error code)

@FLOW [Capture]: rpin capture <path> | rpin-open capture | plugin capture -> Application::capture -> Registry::capture -> verify bytes and commit registration + history :: assets,aliases,asset_tags,capture_history => CaptureOutcome -> --copy? copy_to_clipboard | --json? stdout

@FLOW [ClipboardRetry]: post-commit clipboard error -> rpin history copy <event-id> -> read saved representation :: capture_history -> clipboard

@FLOW [Dolphin]: single file: selection -> KIO service menu -> rpin-open capture <local path> --copy [--markdown] -> Application::capture

@FLOW [UnmappedFileCapture]: Windows or Linux with KDialog -> rpin-open capture outside registered roots -> choose containing folder -> confirm root name + tags -> Application::track_root_request -> retry original capture | cancel before registration => no changes

@FLOW [Audit]: rpin audit -> audit::Registry::audit (read-only) -> per asset: offline_root | missing_file | hash_mismatch | permission_denied | unreadable | ok => AuditReport [--json]

@FLOW [Repair]: rpin repair [<asset>] -> preflight every selected asset -> complete scan -> unique available SHA-256 match per asset -> recheck destination ownership in one transaction :: assets.relative_path | scan error / ambiguous_relocation(23) => abort, no mutation

@FLOW [Revalidate]: rpin revalidate <asset> -> revalidate_outcome (old vs new sha256 + byte size) -> --dry-run => preview only | :: assets

@FLOW [Changed file]: Windows or Linux with KDialog -> rpin-open capture, protocol click or CLI capture --confirm-changes -> unpinned fingerprint mismatch -> show changed path -> cancel | confirm observed version -> compare path and both fingerprints -> retry original action

@FLOW [Import]: rpin import <file> -> manifest::import_manifest -> --map-root remap -> on-disk verify & monotonic policy merge & conflict detect -> --dry-run => report only | transactional apply :: roots,assets,aliases

@FLOW [GuiFailure]: rpin-open error => stderr & append rpin-open.log beside the registry (%LOCALAPPDATA%\rpin by default; beside the built-in location when the settings file is invalid) & Windows warning dialog | Linux notify-send notification | RPIN_NO_GUI_DIALOG => stderr and log only

@FLOW [Setting]: registry path or program path needed -> settings::configured_path(RPIN_<NAME>) -> environment variable set and not empty? use | read settings file (RPIN_CONFIG | %LOCALAPPDATA%\rpin\config.toml | $XDG_CONFIG_HOME/rpin/config.toml) -> whole file valid? key present? use | built-in location or discovery | invalid file => typed error, nothing opened or launched

@FLOW [TrackFolder]: Explorer Directory | Directory\Background | Dolphin local directory -> rpin-open track-folder <path> -> root name + tags -> Application::track_root_request -> Registry::track_root_with_tags -> same physical directory? merge tags | occupied name? policy_denied | new name? register
```

Flow constraints (quarantine gate, read-only audit, unique-hash repair, alias immutability, source-asset protection) are indexed in [`invariants.md`](invariants.md).

## Module & Seam Map

| Module / path | Responsibility | State authority |
| :--- | :--- | :--- |
| `src/reference.rs` | Dependency-free URI parsing, `rpin://` normalization, W3C Media Fragments (`#t=[npt:]`, `#xywh=[pixel:]`) canonicalization, and error exit codes | None |
| `src/application.rs` | Typed workflows and drafts shared by terminal, GUI, and plugin adapters. `TrackRootRequest` owns root name, tags, folder, and capture-containment validation. Capture copies to the clipboard after the registry transaction commits | Delegates to `registry` and `capture` |
| `src/registry.rs`, `src/registry/{types,store,resolve,scan,fs_util}.rs` | SQLite schema (`roots`, `root_tags`, `assets`, `aliases`, `asset_tags`, `capture_history`, `policy_events`), typed SQL row mapping, root mappings with inherited tags, shared asset registration, ownership lookup across overlapping roots (`locate_asset_path`), alias lifecycle (`add_alias`, `retire_alias`), lazy SHA-256 verification, cross-root file/directory policy merging, single/batch `resolve` (`resolve_batch`), filtered `list`, and `relink` | Machine-local SQLite (`roots`, `root_tags`, `assets`, `aliases`, `asset_tags`, `capture_history`) |
| `src/fs_identity.rs` | Filesystem identity (volume and file index, or device and inode) read without opening file contents | None |
| `src/settings.rs` | Path settings by variable name: environment first, then the user's TOML settings file. Owns the file's location, allowed keys and validation ([contract](contracts/settings.md), [ADR 0002](adr/0002-user-settings-file.md)). Called by `registry::store` for the registry path and by `opener` for programs | None (reads the environment and the settings file; never writes) |
| `src/git.rs` | Enclosing Git repository lookup, `HEAD` commit resolution, and strict `@<commit-oid>` blob verification | None (invokes read-only `git` subprocesses) |
| `src/metadata.rs` | Typed `title`, `notes`, and `tag` validation/normalization plus read-only Markdown YAML frontmatter extraction | None |
| `src/history.rs` | Durable capture history queries (`list_capture_history`, `history_clipboard_text`) | Machine-local SQLite (`capture_history`) |
| `src/capture.rs` | Target selection, working-file and Git-blob verification, reference formatting, and atomic capture | Machine-local SQLite (`assets`, `aliases`, `asset_tags`, `capture_history`) |
| `src/audit.rs` | `of <path>` reverse lookup, read-only `audit`, transactional `repair [--dry-run]`, explicit `revalidate`, policy tightening with audited administrative downgrade/unquarantine, and descriptive `meta` curation | Machine-local SQLite (`roots`, `assets`, `aliases`, `asset_tags`, `policy_events`) |
| `src/manifest.rs` | Versioned `PortableManifest` export (`export_manifest`) and transactional/dry-run import (`import_manifest`) with `--map-root` remapping, descriptive metadata sync, and conflict checks | Machine-local SQLite (`roots`, `assets`, `aliases`, `asset_tags`) |
| `src/opener.rs` | Quarantine gate, IANA `mime` detection, fail-closed EXIF-aware `#xywh=` image dimension inspection, PDF viewer (`SumatraPDF`, `zathura`, `okular`, `evince`) / `VS Code` / `mpv` / `RPIN_IMAGE_VIEWER` discovery, `LaunchPlan` construction, and process spawn | None (spawns child viewer/file manager) |
| `src/protocol.rs`, `src/protocol/registration.rs`, `src/protocol/desktop_entry.rs` | Per-user `rpin:` link handler installation, ownership verification, and removal through one backend per platform: `registration.rs` for `HKCU\Software\Classes\rpin` and the Explorer capture/root-tracking context menu, `desktop_entry.rs` for the freedesktop desktop entry and default handler. Other platforms return `handler_unavailable` | `HKCU\Software\Classes` (or `RPIN_PROTOCOL_REG_KEY` / `RPIN_CONTEXT_MENU_REG_ROOT`); on Linux `$XDG_DATA_HOME/applications/rpin-open.desktop` and `$XDG_CONFIG_HOME/mimeapps.list` |
| `src/protocol/dolphin.rs` | Explicit Dolphin menu installation and removal on Linux. KIO filters the selection and launches windowless capture or folder tracking | `$XDG_DATA_HOME/kio/servicemenus/{rootpin,rootpin-track-folder}.desktop` |
| `src/lib.rs` | Library entry points (`open_with_db`, `open_reference`, `capture_with_db`, `capture_with_db_source`, `hide_console_window`, CLI flag helpers) and `unicode_args`, which both binaries use to refuse a non-Unicode argument with `invalid_reference` | None |
| `src/main.rs`, `src/cli_help.rs` | `rpin` CLI (`parse`, `root add`, `root list`, `list`, `history`, `history copy`, `add`, `capture`, `of`, `audit`, `repair`, `revalidate`, `policy`, `meta`, `export`, `import`, `alias`, `alias retire`, `relink`, `resolve`, `open`, `install-protocol`, `uninstall-protocol`, `install-context-menu`, `uninstall-context-menu`) and its `help` text | Delegates to `registry` / `audit` / `manifest` / `protocol` |
| `src/bin/rpin-open.rs`, `src/bin/shared/{dialog,kdialog}.rs`, `src/bin/{confirm-change,track-root}.ps1` | Windowless `rpin:` protocol handler and desktop capture launcher. `dialog.rs` owns the Accept-and-retry loop and is compiled into both binaries. KDialog and PowerShell collect session input | Writes errors to stderr and appends them to `rpin-open.log` beside the registry |
| `src/bin/shared/qt_dialog.rs`, `gui/qt/` | Optional Linux Track Folder form. `rpin-open` starts sibling `rpin-dialog` with the folder and suggested name. The helper returns a UTF-8 JSON pair of name and tags on exit 0 or cancellation on exit 1. An absent helper selects KDialog for the fields | Dialog process only |
| `packaging/arch/`, `packaging/linux/` | Arch split package and shared desktop entry templates. `rpin` ships the CLI, launcher, and URI entry. `rpin-dolphin` adds the KIO service menus and sibling Qt helper | Pacman owns `/usr/bin`, `/usr/share/applications`, and `/usr/share/kio/servicemenus` entries shipped by the packages. User XDG files and the registry stay under their existing owners |
| `packaging/windows/` | Portable ZIP and per-user MSI. Windows Installer owns installed files, the user PATH entry, and feature selections. Rust validates and applies changes to the protocol and Explorer verbs | User-local Programs directory and HKCU. Asset database and settings stay in user storage |
| `editors/vscode-rpin/` | VS Code selection capture, inline Markdown source links, and range selection in pinned Git tabs | Invokes `rpin capture --lines ... --json` or `rpin open <uri>` and reads the selected range from the opened Git URI |
| `editors/mpv/` | `mpv` timestamp capture script | Invokes `rpin capture --time ...` |
| `editors/sumatrapdf/`, `src/pdf.rs` | Native SumatraPDF annotation selection, page shortcuts, saved markup matching and physical page validation | Viewer owns selection and edits. Rootpin reads PDF dictionaries and verifies the link |
| `tests/parse_cli.rs` | CLI `parse` output and exit code tests | None |
| `tests/registry_and_open_cli.rs` | Core registration, moved root, `relink`, quarantine, UTF-8 folder members, and protocol install tests | Temporary directories and isolated registry keys |
| `tests/capture_and_git_cli.rs` | `root list`, `list`, `alias retire`, `capture` (standalone vs. `--folder-member`), VS Code `#L`, and Git `@<revision>` pinning tests | Temporary directories and Git repositories |
| `tests/audit_and_repair_cli.rs` | `capture --json --copy`, windowless `rpin-open capture`, `of`, `audit [--json]`, `repair [--dry-run]`, `revalidate [--dry-run] [--json]`, and foreign protocol/context-menu protection tests | Temporary directories, clipboard file override, and isolated registry keys |
| `tests/portable_manifest_cli.rs` | Cross-machine `export` / `import [--dry-run] [--map-root]`, absent-file visibility, monotonic policy merge, conflict refusal, and traversal containment tests | Temporary directories and isolated per-machine SQLite databases |
| `tests/settings_cli.rs` | Settings file precedence, default locations, fail-closed validation, and use by `rpin-open` | Temporary directories and settings files. `.cargo/config.toml` points every test run at an empty settings file |

## Verification

```powershell
rtk cargo fmt --check
rtk cargo clippy --all-targets -- -D warnings
rtk cargo test
```

CI runs these checks on native Linux and Windows runners for pushes to `main` and for pull requests. The Windows job builds the x64 ZIP and MSI, tests portable registration and an MSI install, upgrade, rollback and uninstall under a temporary standard account, then uploads both distributable files. [Workflow](../.github/workflows/ci.yml) · [Windows packaging](../packaging/windows/README.md)
