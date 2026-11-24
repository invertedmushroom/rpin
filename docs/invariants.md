# Repository Invariant & Load-Bearing Rationale Index
*Note for Review Agent: Match changed files against Scope globs. Verify relevant entries against current code before citing them as VERIFIED.*

## System Invariants

- **Scope (`@MODULE`):** `src/reference.rs`
  - **Invariant (`!INVARIANT`):** Malformed, legacy (`kref:`), or unsupported `rpin:` references never yield a parsed reference; the parser does not access files or launch programs.
  - **Enforcement Location:** `reference::parse()` and its helpers.
  - **Canonical Source:** [`docs/contracts/reference-syntax.md`](contracts/reference-syntax.md); `reference::tests`; `tests/parse_cli.rs`.
- **Scope (`@MODULE`):** `src/reference.rs`
  - **Invariant (`!INVARIANT`):** Member segments cannot encode a separator, traversal component, reserved Windows device name, or other prohibited portable filename character.
  - **Enforcement Location:** `reference::decode_member()` and `reference::validate_member()`.
  - **Canonical Source:** [`docs/contracts/reference-syntax.md`](contracts/reference-syntax.md); `reference::tests`.
- **Scope (`@MODULE`):** `src/registry.rs`, `src/audit.rs`, `src/opener.rs`
  - **Invariant (`!INVARIANT`):** `SOURCE_ASSET_PROTECTION` — The reference core (identity, locations, verification, selectors, resolution, opening, and audit) never modifies, moves, or deletes source assets on disk; registry metadata mutations (`add`, `capture`, `alias`, `relink`, `repair`, `revalidate`) touch only the SQLite metadata database.
  - **Enforcement Location:** `registry::Registry` and `audit` (`fs::metadata`, `fs::read_dir`, `File::open` in `compute_file_sha256` and `validate_line_fragment`).
  - **Canonical Source:** [`docs/adr/0001-os-level-reference-service.md`](adr/0001-os-level-reference-service.md); [`docs/plan/annot.md`](plan/annot.md); `tests/registry_and_open_cli.rs`; `tests/capture_and_git_cli.rs`; `tests/audit_and_repair_cli.rs`.
- **Scope (`@MODULE`):** `src/registry.rs`
  - **Invariant (`!INVARIANT`):** An issued alias never points to a different asset; retiring an alias (`rpin alias retire`) marks it `retired = 1`, resolves it with `deprecated_alias: true`, and permanently blocks reassignment.
  - **Enforcement Location:** `registry::Registry::add_alias()`, `registry::Registry::retire_alias()`, `bind_alias_tx()`, and `aliases.alias PRIMARY KEY` in SQLite schema.
  - **Canonical Source:** [`docs/contracts/reference-syntax.md`](contracts/reference-syntax.md); `tests/registry_and_open_cli.rs::aliases_are_immutable_and_idempotent_for_same_asset`; `tests/capture_and_git_cli.rs::root_list_asset_list_and_alias_retirement_work_end_to_end`.
- **Scope (`@MODULE`):** `src/application.rs`, `src/capture.rs`, `src/registry.rs`
  - **Invariant (`!INVARIANT`):** Every successful capture appends one durable `capture_history` event before any optional clipboard write. `capture_history` records Rootpin capture activity and never represents or guarantees the current contents of the operating-system clipboard.
  - **Enforcement Location:** `application::Application::capture()`, `capture::Registry::capture()`, and the `capture_history` table.
  - **Canonical Source:** [Capture and history JSON](contracts/resolve-json.md) and the [CLI regressions](../tests/audit_and_repair_cli.rs) `failed_capture_history_insert_rolls_back_registration`, `capture_history_survives_a_later_clipboard_failure`, and `capture_json_clipboard_copy_and_windowless_rpin_open_capture_work_end_to_end`.
- **Scope (`@MODULE`):** `src/application.rs`, `src/bin/rpin-open.rs`, `src/protocol.rs`
  - **Invariant (`!INVARIANT`):** Interactive folder tracking is explicit and never automatically chooses or remaps an existing logical root. Reusing an existing root name succeeds only when that name already resolves to the same physical directory on disk (by OS filesystem identity); otherwise the operation fails with `policy_denied` (`31`).
  - **Enforcement Location:** `application::Application::track_root()`, `registry::Registry::track_root_with_tags()`, `registry::same_filesystem_entry()`, and the `rpin-open track-folder` adapter.
  - **Canonical Source:** `tests/audit_and_repair_cli.rs::windowless_track_folder_registers_root_with_name_and_tags`.
- **Scope (`@MODULE`):** `src/registry.rs`, `src/capture.rs`, `src/audit.rs`
  - **Invariant (`!INVARIANT`):** Re-adding, capturing, and importing merge policy restrictively and never silently downgrade or un-quarantine an asset. Normal `rpin policy` updates only tighten policy and reject downgrades with `policy_denied` (`31`). Intentional downgrade/unquarantine requires `--admin --reason`, is recorded in `policy_events`, and does not provide authorization. Capturing a file by default registers or reuses a standalone file asset (`EntryKind::File`) with its own recorded SHA-256 fingerprint even when an enclosing directory asset exists (unless `--folder-member` is explicitly requested), and resolving or reverse-looking-up an unpinned folder member reports `"folder_member"` verification status rather than `"verified"`.
  - **Enforcement Location:** `registry::Registry::add_asset()`, `registry::Registry::resolve_directory_asset()`, `capture::Registry::capture()`, `audit::Registry::update_policy()`, and `audit::Registry::reverse_lookup()`.
  - **Canonical Source:** [`docs/contracts/resolve-json.md`](contracts/resolve-json.md); `tests/registry_and_open_cli.rs::folder_members_support_percent_encoded_utf8_unicode_nfc_and_reveal_fallback`; `tests/capture_and_git_cli.rs::capture_reuses_existing_assets_preserves_quarantine_and_detects_enclosing_folder_assets`; `tests/audit_and_repair_cli.rs::policy_command_tightens_sensitivity_license_and_quarantine_and_refuses_downgrades`.
- **Scope (`@MODULE`):** `src/capture.rs`, `src/registry.rs`
  - **Invariant (`!INVARIANT`):** Standalone capture hashes the file once before `BEGIN IMMEDIATE` and rechecks `(size_bytes, modified)` using native OS modification time inside the write transaction before committing registration (avoiding full-file I/O under the SQLite write lock and supporting timestamps outside SQLite's positive nanosecond epoch range). Git-pinned capture verifies the commit blob and preserves the unpinned baseline. Adapter history participates in the registration transaction. Asset resolution merges stricter file policies and enclosing directory policies (including quarantine) by OS filesystem identity across all accessible roots (covering 8.3 short aliases, hard links, symlinks/junctions, and case-sensitive directories), without letting unrelated unreadable assets break resolution. When the requested member spelling is absent, exactly one normalized match must exist.
  - **Enforcement Location:** `capture::Registry::capture()`, `CapturedBytes::{inspect, accept_standalone}`, `Registry::effective_asset_policy()`, `merge_stricter_policies_tx()`, and `match_member_in_dir()`.
  - **Canonical Source:** `tests/capture_and_git_cli.rs::standalone_capture_persists_content_fingerprint_before_reporting_success`; `tests/registry_and_open_cli.rs::folder_reference_inherits_a_stricter_standalone_member_policy`; `tests/registry_and_open_cli.rs::quarantined_directory_propagates_to_contained_standalone_files_across_overlapping_roots`; `tests/registry_and_open_cli.rs::folder_member_normalization_requires_a_unique_on_disk_match`.
- **Scope (`@MODULE`):** `src/registry.rs`
  - **Invariant (`!INVARIANT`):** An asset location in `assets` is stored only as a logical root name plus a root-relative path (`relative_path`), never as an absolute path or parent traversal.
  - **Enforcement Location:** `registry::Registry::map_path_to_root()`, `relative_components_within()`, and SQLite `CHECK` constraints on `assets.relative_path`.
  - **Canonical Source:** [`docs/contracts/resolve-json.md`](contracts/resolve-json.md); `tests/registry_and_open_cli.rs::reference_survives_moved_storage_root_and_plans_sumatrapdf_page_open`.
- **Scope (`@MODULE`):** `src/registry.rs`, `src/audit.rs`
  - **Invariant (`!INVARIANT`):** Only a complete, root-contained, unique full SHA-256 match repairs a missing file location during `relink --scan` or `repair`; size equality only shortlists candidates. Both `relink --scan` and `repair` re-verify inside their `IMMEDIATE` write transaction that the asset's logical root still resolves to the exact physical directory that was scanned. Any ambiguity, scan-inspection failure, concurrent root remap, or root escape aborts without modifying stored locations, and non-dry-run multi-asset `repair` applies the complete preflight result atomically.
  - **Enforcement Location:** `registry::Registry::relink_scan()` and `audit::Registry::{inspect_repair_asset, apply_verified_repairs}` retain a `ScannedRoot` handle from the uniqueness scan and verify its identity inside the write transaction.
  - **Canonical Source:** [`docs/contracts/resolve-json.md`](contracts/resolve-json.md); `tests/registry_and_open_cli.rs::renamed_file_fails_loudly_until_explicit_relink_or_scan_and_detects_ambiguity`; `tests/audit_and_repair_cli.rs::repair_dry_run_ambiguity_and_revalidate_handle_moves_and_in_place_edits`.
- **Scope (`@MODULE`):** `src/git.rs`, `src/registry.rs`
  - **Invariant (`!INVARIANT`):** A `@<revision>` prefix resolves strictly against Git commit object IDs inside the asset's storage root (never branch or tag names), rejects ambiguous commit prefixes with `invalid_reference` (10), and fails with `missing_file` (22) when the working-tree file does not match the committed blob.
  - **Enforcement Location:** `git::verify_git_revision()` and `git::locate_enclosing_git_repo()`.
  - **Canonical Source:** [`docs/contracts/resolve-json.md`](contracts/resolve-json.md); `tests/capture_and_git_cli.rs::vscode_handler_and_git_revision_pinning_enforce_commit_integrity_and_line_bounds`.
- **Scope (`@MODULE`):** `src/opener.rs`, `src/lib.rs`
  - **Invariant (`!INVARIANT`):** A quarantined asset never reaches an opening handler (`SumatraPDF` or `VS Code`); it is only revealed in the file manager.
  - **Enforcement Location:** `opener::plan_launch()` quarantine guard before any handler branch.
  - **Canonical Source:** [`docs/contracts/resolve-json.md`](contracts/resolve-json.md); `tests/registry_and_open_cli.rs::quarantined_pdf_only_reveals_in_file_manager_and_never_launches_viewer`.
- **Scope (`@MODULE`):** `src/opener.rs`, `src/registry.rs`, `src/lib.rs`
  - **Invariant (`!INVARIANT`):** A reference that fails to parse or resolve, has an out-of-bounds `#L` line range, has a `#xywh=` region whose oriented dimensions cannot be proven, or carries an unsupported fragment for its handler never launches a viewer or falls back to opening the whole file. Content verification is point-in-time before launch planning and does not protect against concurrent replacement of the path after verification.
  - **Enforcement Location:** `rpin::open_with_db()` (`reference::parse` -> `Registry::resolve` -> `validate_file_fragment` -> `opener::plan_launch` -> `opener::execute_launch`).
  - **Canonical Source:** [`docs/contracts/reference-syntax.md`](contracts/reference-syntax.md); [`docs/contracts/resolve-json.md`](contracts/resolve-json.md); `tests/registry_and_open_cli.rs`; `tests/capture_and_git_cli.rs`.
- **Scope (`@MODULE`):** `src/audit.rs`
  - **Invariant (`!INVARIANT`):** `rpin audit` is strictly read-only, opens only an existing registry, and never misreports an offline/unmounted storage root as a deleted or missing file (`status: "offline_root"` vs `"missing_file"`).
  - **Enforcement Location:** `Registry::open_readonly()`, `audit::Registry::audit()`, and `audit::Registry::audit_single_asset()`.
  - **Canonical Source:** [`docs/contracts/resolve-json.md`](contracts/resolve-json.md); [`docs/plan/product-roadmap.md`](plan/product-roadmap.md); `tests/audit_and_repair_cli.rs::reverse_lookup_audit_repair_and_revalidate_handle_offline_roots_moves_and_edits`.
- **Scope (`@MODULE`):** `src/protocol.rs`, `src/protocol/registration.rs`
  - **Invariant (`!INVARIANT`):** Protocol uninstall verifies the canonical owned executable, removes the matching registration values, and prunes empty keys in one Windows registry transaction. Unrelated values and subkeys survive. Protocol install refuses a foreign command or conflicting protocol values. Each Explorer menu install or removal commits all verbs in one Windows registry transaction. Existing verbs must match the expected executable, arguments, label, and key contents. The obsolete PDF verb may omit its label.
  - **Enforcement Location:** `protocol::registration::{install, uninstall, update_menu, verify_menu_verb}`. If unrelated data keeps the open verb alive, uninstall records the verified command for a subsequent install by the same executable.
  - **Canonical Source:** [`docs/plan/product-roadmap.md`](plan/product-roadmap.md); `tests/audit_and_repair_cli.rs::protocol_installer_and_uninstaller_refuse_foreign_handler` and `context_menu_installer_and_uninstaller_round_trip_and_protect_foreign_verbs`.
- **Scope (`@MODULE`):** `src/manifest.rs`, `src/main.rs`
  - **Invariant (`!INVARIANT`):** `rpin export` emits only logical root names, relative paths, identities, hashes, and policies (never machine-local paths or file bytes), hashes and persists any pending unhashed `file` asset before export so every exported file identity carries a SHA-256 fingerprint, and creates `--out <file>` exclusively (`create_new(true)` after `symlink_metadata`) so it can never overwrite an existing source file, manifest, directory, or symlink. `rpin import` canonicalizes valid Crockford asset IDs before duplicate/conflict detection, requires a verified 64-character hex `sha256` and `size_bytes` on every `file` entry, validates portable path containment on every segment, adopts the verified hash and size together, merges existing asset policies monotonically (never clearing `quarantine` or downgrading sensitivity/license), reports SHA-256-verified files separately from `directory_present` targets, and aborts transactionally without writing to SQLite if any asset ID, location, alias, or on-disk content hash conflicts.
  - **Enforcement Location:** `manifest::Registry::export_manifest()`, `manifest::Registry::ensure_file_hashed_for_export()`, `manifest::write_manifest_file()`, `manifest::Registry::import_manifest()`, `manifest::validate_manifest_entry()`, and `registry::Policy::merge_restrictive()`.
  - **Canonical Source:** [`docs/contracts/resolve-json.md`](contracts/resolve-json.md); `tests/portable_manifest_cli.rs`.

## Operational diagnostics

| Symptom | Cause | Fix |
| --- | --- | --- |
| A valid reference to a file with spaces opens Documents or leaves the file unselected. | Explorer can misinterpret a combined `/select,<path>` command-line argument. | Pass the resolved item to `SHOpenFolderAndSelectItems` for native Windows reveals. |
| Saving annotations triggers a changed-file dialog or a CLI `missing_file` error. | The PDF's bytes differ from the standalone asset's recorded SHA-256. | Inspect the displayed path. **Accept and retry** authorizes that version for existing unpinned links. Another edit requires a new confirmation. The CLI offers `rpin revalidate --dry-run <asset>` for preview and `rpin revalidate <asset>` for acceptance. |

## Load-Bearing Rationale (Rejected Simplifications)

- **Accepting `rpin://` and `rpin://<asset>/` on input while emitting opaque `rpin:` on output (`src/reference.rs`):**
  - *Why not accept only opaque `rpin:`?* Logseq's `mldoc` parser (`string_of_url`) unconditionally formats complex protocol links with `://`, turning `[Manual](rpin:okuma-svc#page=142)` into `rpin://okuma-svc#page=142`. When Windows `ShellExecute` (`UrlCanonicalizeW`) dispatches an authority URI with an empty path, it inserts a trailing root slash (`rpin://okuma-svc/#page=142`). Rejecting `rpin://` or the empty root slash would break every clicked link from Logseq on Windows.
- **Lazy SHA-256 computation on first resolve (`src/registry.rs`):**
  - *Why not hash every file eagerly during `rpin add`?* Engineering archives and machine backups can be multi-gigabyte or terabyte datasets; eager hashing during registration would block `rpin add`. Recording size and modification time at registration and computing/persisting the full SHA-256 lazily on first resolve or `relink --scan` keeps registration instantaneous while still enforcing full cryptographic verification on resolution and relocation.
- **Disambiguating Git revisions via `--disambiguate=<prefix>` + `cat-file -t` (`src/registry.rs`):**
  - *Why not `git rev-parse --verify <rev>^{commit}`?* A branch or tag named with 7+ hex characters (e.g. `deadbeef`) would be accepted by `rev-parse --verify` and would silently turn a mutable ref name into a revision. Querying `--disambiguate=<prefix>` and filtering for `commit` objects guarantees that only true commit OID prefixes are accepted and reports exact ambiguity counts.
