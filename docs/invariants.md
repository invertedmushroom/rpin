# Repository Invariant & Load-Bearing Rationale Index
*Note for Review Agent: Match changed files against Scope globs. Verify relevant entries against current code before citing them as VERIFIED.*

## System Invariants

- **Scope (`@MODULE`):** `src/reference.rs`
  - **Invariant (`!INVARIANT`):** Malformed or unsupported `kref:` references never yield a parsed reference; the parser does not access files or launch programs.
  - **Enforcement Location:** `reference::parse()` and its helpers.
  - **Canonical Source:** [`docs/contracts/reference-syntax.md`](contracts/reference-syntax.md); `reference::tests`; `tests/parse_cli.rs`.
- **Scope (`@MODULE`):** `src/reference.rs`
  - **Invariant (`!INVARIANT`):** Member segments cannot encode a separator, traversal component, reserved Windows device name, or other prohibited portable filename character.
  - **Enforcement Location:** `reference::decode_member()` and `reference::validate_member()`.
  - **Canonical Source:** [`docs/contracts/reference-syntax.md`](contracts/reference-syntax.md); `reference::tests`.
- **Scope (`@MODULE`):** `src/registry.rs`
  - **Invariant (`!INVARIANT`):** `kref` never moves, renames, or writes asset files; asset files are accessed strictly read-only.
  - **Enforcement Location:** `registry::Registry` (`fs::metadata`, `fs::read_dir`, `File::open` in `compute_file_sha256`).
  - **Canonical Source:** [`docs/adr/0001-os-level-reference-service.md`](adr/0001-os-level-reference-service.md); `tests/milestone1_cli.rs`.
- **Scope (`@MODULE`):** `src/registry.rs`
  - **Invariant (`!INVARIANT`):** An issued alias never points to a different asset.
  - **Enforcement Location:** `registry::Registry::add_alias()` and `aliases.alias PRIMARY KEY` in SQLite schema.
  - **Canonical Source:** [`docs/contracts/reference-syntax.md`](contracts/reference-syntax.md); `tests/milestone1_cli.rs::aliases_are_immutable_and_idempotent_for_same_asset`.
- **Scope (`@MODULE`):** `src/registry.rs`
  - **Invariant (`!INVARIANT`):** An asset location in `assets` is stored only as a logical root name plus a root-relative path (`relative_path`), never as an absolute path or parent traversal.
  - **Enforcement Location:** `registry::Registry::locate_within_root()`, `relative_components_within()`, and SQLite `CHECK` constraints on `assets.relative_path`.
  - **Canonical Source:** [`docs/contracts/resolve-json.md`](contracts/resolve-json.md); `tests/milestone1_cli.rs::reference_survives_moved_storage_root_and_plans_sumatrapdf_page_open`.
- **Scope (`@MODULE`):** `src/registry.rs`
  - **Invariant (`!INVARIANT`):** Only a unique full SHA-256 match repairs a missing file location during `relink --scan`; size equality only shortlists candidates, and multiple SHA-256 matches abort with `ambiguous_relocation` without modifying stored state.
  - **Enforcement Location:** `registry::Registry::relink_scan()`.
  - **Canonical Source:** [`docs/plan/mvp.md`](plan/mvp.md#relocation); `tests/milestone1_cli.rs::renamed_file_fails_loudly_until_explicit_relink_or_scan_and_detects_ambiguity`.
- **Scope (`@MODULE`):** `src/opener.rs`, `src/lib.rs`
  - **Invariant (`!INVARIANT`):** A quarantined asset never reaches an opening handler; it is only revealed in the file manager.
  - **Enforcement Location:** `opener::plan_launch()` quarantine guard before any handler branch.
  - **Canonical Source:** [`docs/contracts/resolve-json.md`](contracts/resolve-json.md); `tests/milestone1_cli.rs::quarantined_pdf_only_reveals_in_file_manager_and_never_launches_viewer`.
- **Scope (`@MODULE`):** `src/opener.rs`, `src/lib.rs`
  - **Invariant (`!INVARIANT`):** A reference that fails to parse or resolve, or carries an unsupported fragment for its handler, never launches a viewer or falls back to opening the whole file.
  - **Enforcement Location:** `kref::open_with_db()` (`reference::parse` -> `Registry::resolve` -> `opener::plan_launch` -> `opener::execute_launch`).
  - **Canonical Source:** [`docs/contracts/reference-syntax.md`](contracts/reference-syntax.md); `tests/milestone1_cli.rs::error_exit_codes_cover_unknown_asset_missing_handler_and_invalid_fragments`.

## Load-Bearing Rationale (Rejected Simplifications)

- **Accepting `kref://` and `kref://<asset>/` on input while emitting opaque `kref:` on output (`src/reference.rs`):**
  - *Why not accept only opaque `kref:`?* Logseq's `mldoc` parser (`string_of_url`) unconditionally formats complex protocol links with `://`, turning `[Manual](kref:okuma-svc#page=142)` into `kref://okuma-svc#page=142`. When Windows `ShellExecute` (`UrlCanonicalizeW`) dispatches an authority URI with an empty path, it inserts a trailing root slash (`kref://okuma-svc/#page=142`). Rejecting `kref://` or the empty root slash would break every clicked link from Logseq on Windows.
- **Lazy SHA-256 computation on first resolve (`src/registry.rs`):**
  - *Why not hash every file eagerly during `kref add`?* Engineering archives and machine backups can be multi-gigabyte or terabyte datasets; eager hashing during registration would block `kref add`. Recording size and modification time at registration and computing/persisting the full SHA-256 lazily on first resolve or `relink --scan` keeps registration instantaneous while still enforcing full cryptographic verification on resolution and relocation.
