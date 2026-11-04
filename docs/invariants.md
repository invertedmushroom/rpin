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
  - **Enforcement Location:** `registry::Registry` (`fs::metadata`, `fs::read_dir`, `File::open` in `compute_file_sha256` and `validate_line_fragment`).
  - **Canonical Source:** [`docs/adr/0001-os-level-reference-service.md`](adr/0001-os-level-reference-service.md); `tests/milestone1_cli.rs`; `tests/milestone2_cli.rs`.
- **Scope (`@MODULE`):** `src/registry.rs`
  - **Invariant (`!INVARIANT`):** An issued alias never points to a different asset; retiring an alias (`kref alias retire`) marks it `retired = 1`, resolves it with `deprecated_alias: true`, and permanently blocks reassignment.
  - **Enforcement Location:** `registry::Registry::add_alias()`, `registry::Registry::retire_alias()`, `bind_alias_tx()`, and `aliases.alias PRIMARY KEY` in SQLite schema.
  - **Canonical Source:** [`docs/contracts/reference-syntax.md`](contracts/reference-syntax.md); `tests/milestone1_cli.rs::aliases_are_immutable_and_idempotent_for_same_asset`; `tests/milestone2_cli.rs::root_list_asset_list_and_alias_retirement_work_end_to_end`.
- **Scope (`@MODULE`):** `src/registry.rs`
  - **Invariant (`!INVARIANT`):** Re-adding or capturing an already-registered asset without explicit policy flags preserves its existing `quarantine`, `sensitivity`, and `license` attributes and never silently un-quarantines an asset.
  - **Enforcement Location:** `registry::Registry::add_asset()` (`options.has_explicit_policy()`).
  - **Canonical Source:** `tests/milestone2_cli.rs::capture_reuses_existing_assets_preserves_quarantine_and_detects_enclosing_folder_assets`.
- **Scope (`@MODULE`):** `src/registry.rs`
  - **Invariant (`!INVARIANT`):** An asset location in `assets` is stored only as a logical root name plus a root-relative path (`relative_path`), never as an absolute path or parent traversal.
  - **Enforcement Location:** `registry::Registry::map_path_to_root()`, `relative_components_within()`, and SQLite `CHECK` constraints on `assets.relative_path`.
  - **Canonical Source:** [`docs/contracts/resolve-json.md`](contracts/resolve-json.md); `tests/milestone1_cli.rs::reference_survives_moved_storage_root_and_plans_sumatrapdf_page_open`.
- **Scope (`@MODULE`):** `src/registry.rs`
  - **Invariant (`!INVARIANT`):** Only a unique full SHA-256 match repairs a missing file location during `relink --scan`; size equality only shortlists candidates, and multiple SHA-256 matches abort with `ambiguous_relocation` without modifying stored state.
  - **Enforcement Location:** `registry::Registry::relink_scan()`.
  - **Canonical Source:** [`docs/plan/mvp.md`](plan/mvp.md#relocation); `tests/milestone1_cli.rs::renamed_file_fails_loudly_until_explicit_relink_or_scan_and_detects_ambiguity`.
- **Scope (`@MODULE`):** `src/registry.rs`
  - **Invariant (`!INVARIANT`):** A `@<revision>` prefix resolves strictly against Git commit object IDs inside the asset's storage root (never branch or tag names), rejects ambiguous commit prefixes with `invalid_reference` (10), and fails with `missing_file` (22) when the working-tree file does not match the committed blob.
  - **Enforcement Location:** `registry::verify_git_revision()` and `registry::locate_enclosing_git_repo()`.
  - **Canonical Source:** [`docs/plan/mvp.md`](plan/mvp.md#reference-syntax); `tests/milestone2_cli.rs::vscode_handler_and_git_revision_pinning_enforce_commit_integrity_and_line_bounds`.
- **Scope (`@MODULE`):** `src/opener.rs`, `src/lib.rs`
  - **Invariant (`!INVARIANT`):** A quarantined asset never reaches an opening handler (`SumatraPDF` or `VS Code`); it is only revealed in the file manager.
  - **Enforcement Location:** `opener::plan_launch()` quarantine guard before any handler branch.
  - **Canonical Source:** [`docs/contracts/resolve-json.md`](contracts/resolve-json.md); `tests/milestone1_cli.rs::quarantined_pdf_only_reveals_in_file_manager_and_never_launches_viewer`.
- **Scope (`@MODULE`):** `src/opener.rs`, `src/registry.rs`, `src/lib.rs`
  - **Invariant (`!INVARIANT`):** A reference that fails to parse or resolve, has an out-of-bounds `#L` line range, or carries an unsupported fragment for its handler never launches a viewer or falls back to opening the whole file.
  - **Enforcement Location:** `kref::open_with_db()` (`reference::parse` -> `Registry::resolve` -> `opener::plan_launch` -> `opener::execute_launch`).
  - **Canonical Source:** [`docs/contracts/reference-syntax.md`](contracts/reference-syntax.md); `tests/milestone1_cli.rs`; `tests/milestone2_cli.rs`.

## Load-Bearing Rationale (Rejected Simplifications)

- **Accepting `kref://` and `kref://<asset>/` on input while emitting opaque `kref:` on output (`src/reference.rs`):**
  - *Why not accept only opaque `kref:`?* Logseq's `mldoc` parser (`string_of_url`) unconditionally formats complex protocol links with `://`, turning `[Manual](kref:okuma-svc#page=142)` into `kref://okuma-svc#page=142`. When Windows `ShellExecute` (`UrlCanonicalizeW`) dispatches an authority URI with an empty path, it inserts a trailing root slash (`kref://okuma-svc/#page=142`). Rejecting `kref://` or the empty root slash would break every clicked link from Logseq on Windows.
- **Lazy SHA-256 computation on first resolve (`src/registry.rs`):**
  - *Why not hash every file eagerly during `kref add`?* Engineering archives and machine backups can be multi-gigabyte or terabyte datasets; eager hashing during registration would block `kref add`. Recording size and modification time at registration and computing/persisting the full SHA-256 lazily on first resolve or `relink --scan` keeps registration instantaneous while still enforcing full cryptographic verification on resolution and relocation.
- **Disambiguating Git revisions via `--disambiguate=<prefix>` + `cat-file -t` (`src/registry.rs`):**
  - *Why not `git rev-parse --verify <rev>^{commit}`?* A branch or tag named with 7+ hex characters (e.g. `deadbeef`) would be accepted by `rev-parse --verify` and would silently turn a mutable ref name into a revision. Querying `--disambiguate=<prefix>` and filtering for `commit` objects guarantees that only true commit OID prefixes are accepted and reports exact ambiguity counts.
