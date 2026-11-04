# Product Roadmap — Durable Asset References

> **Status:** Development plan; P0, P1, and P2 implemented in `rpin`  
> **Updated:** 2026-11-04  
> **Suggested repository path:** `docs/plan/product-roadmap.md`  
> **Product name:** `Rootpin` (`rpin` CLI, crate, and `rpin:` URI scheme)  
> **Companion:** [`product-vision.md`](product-vision.md)  
> **Implementation baseline:** `rpin` (renamed from prototype `kref`), `main`. Recheck the code when starting each PR.

## 1. Goal and release boundary

Build a local-first utility that gives existing files durable identities and opens precise locations inside them. A file remains where its owner keeps it; the utility owns only the identity, reference, location mapping, verification, and opening policy.

**Next useful release:** A user can quickly capture a PDF page or a code selection, paste its stable link into Logseq/Markdown/a ticket, reopen the correct target after a root move, and diagnose or repair broken locations without silently selecting the wrong file.

Optimize for **capture → paste → reopen → diagnose**, not for completing every planned integration. Windows is the first supported OS workflow; the Rust core should remain portable where feasible.

### Current implementation baseline (Milestones P0, P1, & P2 Implemented)

- Pure reference parser and canonicalization (`rpin:`) with PDF page, line range, video time, and image-region fragment syntax, plus reserved `#annot=<id>` selector syntax. Syntax support does **not** imply all fragment openers exist.
- Local SQLite registry (`%LOCALAPPDATA%\rpin\registry.sqlite3`) with roots, assets, aliases (active and retired), immutable asset IDs, root-relative paths, idempotent capture (`rpin capture [--folder-member] [--json] [--copy] [--markdown]` registering standalone file identities by default), reverse lookup (`rpin of <path>`), read-only registry auditing (`rpin audit [--json]`), guided relocation repair (`rpin repair [--dry-run] [<asset>]`), explicit in-place hash revalidation (`rpin revalidate [--dry-run] [--json] <asset>` with old-vs-new fingerprint preview), explicit/hash-assisted relink, lazy SHA-256 verification (distinguishing `"verified"` standalone/Git-pinned files from `"folder_member"` members), Git commit pinning, and sensitivity/license/quarantine metadata.
- Verified launch planning for `SumatraPDF` pages and `VS Code` line targets; safe Explorer reveal for unfragmented/quarantined assets; guarded Windows `rpin:` protocol handler (`rpin-open`) with foreign-handler ownership verification; per-user Windows Explorer context-menu installer (`rpin install-context-menu` / `rpin uninstall-context-menu` invoking the windowless `rpin-open` binary); the [`editors/vscode-rpin/`](../../editors/vscode-rpin/README.md) VS Code selection-capture extension (guarding both unpinned and Git-pinned capture against dirty buffers); and the [`editors/sumatrapdf/`](../../editors/sumatrapdf/README.md) `SumatraPDF` `ExternalViewers` current-page capture integration. The legacy `kref-open` handler cleanup was removed after verification confirmed no `kref` registration exists on the development machine.
- Existing CLI/integration tests and JSON contracts (`resolve-json.md`).

**Not yet implemented in this baseline:** PDF/annotation preview and snapshot-on-copy rendering (`P2.5`), video/image/annotation opening (`P3`), registry manifest import/export (`P4`), evidence sets, MCP server (`P5`), semantic anchors, or a general UI.

## 2. Immediate milestones

### P0 — Clean rename and development reset (`DONE` — `Rootpin` / `rpin`)

**Goal:** Adopt a distinct project identity without supporting temporary development-era installations.

- Adopted `Rootpin` (`rpin` crate/CLI, `rpin-open` protocol handler, and `rpin:` URI scheme) as the canonical product identity.
- Renamed Cargo package/library/binaries, user-facing commands, URI scheme, per-user data/config locations (`%LOCALAPPDATA%\rpin\registry.sqlite3`), environment variables (`RPIN_*`), protocol installer/uninstaller, examples, docs, and tests.
- **Breaking reset, by design:** remove the existing *development-only* registry/config and regenerate them under the new name. Do not implement old-registry migration, legacy `kref:` parsing, compatibility aliases, or deprecated JSON contracts for this rename.
- Unregister the old Windows `kref:` handler **only if it is demonstrably ours**. Do not overwrite or remove another application's handler.
- Preserve correctness checks (path containment, immutable identities, quarantine, verification) even though compatibility is intentionally dropped.

**Exit gate:** Fresh installation, clean registry creation, new link parsing/opening through the Windows protocol handler, and all adapted tests passing. No obsolete `kref` names in public product interfaces; deleting development state never touches any registered original asset file.

### P1 — Capture and reopen without friction (`DONE`)

**Goal:** Creating a precise, correct link takes a context action or shortcut, not a memorized sequence of CLI flags.

- Expose a stable, thin `capture` result for CLI/adapters: canonical URI, asset ID, fragment, and an actionable error or outcome.
- Add Windows Explorer **Copy Reference** for files (and optionally folders if needed). Support clipboard URI and Markdown-link forms.
- Add **Copy Reference to Selection** in VS Code for the active file and selected lines. Make Git pinning explicit; never represent uncommitted content as a committed version.
- Provide **PDF page capture in this milestone**. Initial path can be a small page-number prompt or CLI `--page` workflow invoked from Explorer; direct viewer selection integration is an improvement, not a prerequisite.
- Make aliases optional; ordinary users should receive usable links without inventing manual IDs.
- Test Unicode paths, spaces, quoting, unregistered roots, repeated capture, clipboard failures, unsupported fragment types, and Logseq/Windows link handling.

**Exit gate:** Capture page 142 of a manual, paste into Logseq or Markdown, click and open page 142. Capture code lines from VS Code and reopen the correct range; a mismatched Git-pinned file is rejected. Root relocation followed by root remapping preserves references. Original assets remain untouched.

### P2 — Inspect, audit, and repair (`DONE`)

**Goal:** When a link fails, say *why* and offer a safe, explicit recovery path.

- Add reverse lookup (`of <path>` or equivalent) to show the registered asset ID, aliases, logical root/path, and verification state without guessing on ambiguous inputs.
- Add read-only `audit` with concise text and structured JSON. Distinguish unmapped/offline root, missing file, permission failure, hash mismatch, ambiguous relink candidates, unsupported viewer, and policy refusal.
- Add `repair --dry-run` / guided relink candidate inspection using existing identity and full-hash verification rules. Never automatically commit an ambiguous match.
- Keep scans and exhaustive hashing opt-in; don't walk whole roots on normal link opening.
- Add regression fixtures for duplicate files, interrupted access, changed contents, missing roots, and registry/asset read-only guarantees.

**Exit gate:** A moved root is fixed by remapping; an individually moved file can be relinked explicitly; identical candidate files produce a refusal instead of an arbitrary choice; an offline volume is not reported as deleted. `audit --json` returns stable categories.

## 3. Subsequent milestones (direction, not fully specified commitments)

### P2.5 — Cross-application compatibility & shared PDF/annotation preview rendering (`PLANNED`)

**1. Three-level application integration strategy:**

| Level | Capability | Requirement |
| :--- | :--- | :--- |
| **1. Universal links** | Click a standard `[label](rpin:...)` reference and open its verified target | OS protocol handler (`rpin-open`) |
| **2. Lightweight adapter** | Capture links, handle protocol-restricted clicks (e.g., Logseq external protocol allowlist), show status | Small application plugin or companion |
| **3. Rich integration** | Embedded live preview, annotation navigation, evidence picker | Dedicated plugin backed by the shared Rootpin Rust rendering service |

Support Level 1 wherever the host application dispatches custom URI schemes to the OS; add Level 2 only where an application blocks custom protocols or needs in-app capture; keep Level 3 optional and backed by the shared Rust core.

**2. Application compatibility matrix (Windows):**

| Surface / Application | Capture | Open (`rpin:` -> `rpin-open`) | Status | Notes |
| :--- | :--- | :--- | :--- | :--- |
| Windows `Win+R` / Shell (`ShellExecute`) | N/A | Verified | **Verified** | Opens `SumatraPDF` on `#page=N`, `VS Code` on `#Lx`, and Explorer on folder/file targets |
| `SumatraPDF` (`ExternalViewers`) | Verified (`--page %p`) | Verified (`-page N`) | **Verified** | Windowless `Ctrl+Shift+C` / `Ctrl+Shift+M` copies current page reference |
| `Visual Studio Code` (`vscode-rpin`) | Verified (`#Lx-Ly`, `@commit`) | Verified (`--goto file:line:1`) | **Verified** | Guards against dirty buffers; navigates to start line on reopen |
| Windows Explorer context menu | Verified (file & folder) | Verified (`/select,<path>`) | **Verified** | Windowless `rpin-open capture`; native warning dialog on unmapped roots |
| `Obsidian` — Reading View | External paste | Needs live test | Not tested | Test direct `[label](rpin:...)` click and error dialog on verification failure |
| `Obsidian` — Live Preview | External paste | Needs live test | Not tested | Check percent-encoding and custom URI dispatch in Live Preview |
| `Obsidian` — Source Mode | External paste | Needs live test | Not tested | Check `Ctrl+Click` dispatch to `rpin-open` |
| `Logseq` desktop | External paste | Needs live test | Not tested | Desktop builds may enforce an external URI scheme allowlist (`http`, `https`, `mailto`, `zotero`, `file`); if blocked, add a thin Level 2 Logseq adapter |
| `Joplin` | External paste | Needs live test | Not tested | Test Markdown hyperlink protocol dispatch |
| `Microsoft OneNote` desktop | External paste | Needs live test | Not tested | Test inserted `rpin:` hyperlink dispatch |
| Browser (`Chrome` / `Edge`) | N/A | Needs live test | Not tested | Test address-bar / local HTML link dispatch to `rpin-open` |

**3. Shared PDF / annotation preview & snapshot-on-copy rendering service:**

- **Mode A — Snapshot on copy (first priority, cross-application):** Render a referenced PDF page, selected region, or contextual crop around an annotation into a PNG image (copied to the clipboard or exported as a note attachment) alongside the durable `rpin:` link (e.g., `![Highlighted tolerance](assets/rpin-tolerance.png)` + `[Open original](rpin:machine-manual#page=142)`). Preserves `SOURCE_ASSET_PROTECTION` because the source PDF is read-only.
- **Mode B — Live preview (second priority, plugin-backed):** Expose one shared Rust rendering pipeline (`Resolve -> verify -> policy -> render`) so Obsidian (`rpin-preview` code block) or Logseq plugins can request cached, hash-keyed renderings that automatically flag stale or modified source documents.
- **Policy gate:** Rendering is content disclosure—quarantined assets must never be rendered, and confidential/restricted assets require explicit authorization before exporting snapshots into a synced vault.

### P3 — Engineering media (`PLANNED`)

- Open vetted video time points/ranges with an approved player; document limits of seeking and stopping.
- Open image regions with defined pixel coordinate semantics, EXIF orientation, and bounds validation.
- Add an end-to-end media reference test with nonexecuting/quarantined assets handled safely.

**Gate:** A video interval or image region opens as requested, or fails explicitly without falling back to a misleading whole-file view.

### P4 — Portable identities (`PLANNED`)

- Define metadata-only, versioned manifest export/import for asset IDs, aliases, logical roots, relative paths, verification hints, and policy metadata. No file bytes or machine-local absolute paths by default.
- Support explicit root remapping, preview/dry-run, conflict reporting, and transactional import.

**Gate:** The same logical references can be imported on two machines with different root directories; absent files and collisions remain visible and cannot silently rebind IDs.

### P5 — Minimal MCP adapter (`PLANNED`, timing flexible)

- Implement a stdio MCP layer over the same Rust core; don't create separate identity, parser, resolver, or opening rules.
- Start read-only and root-scoped: list permitted assets, resolve, format links, inspect permitted registry metadata, and report audit summaries.
- Redact absolute paths and asset content by default. Gate capture/relink and opening as separate privileged operations. Return explicit success/no-op/refusal/error/uncertain outcomes.
- Use the attached Stitch Slop architecture as inspiration for authority, failure, and security boundaries, **not** as a reason to add a browser bridge or WebSocket pairing.

**Gate:** An agent can resolve allowed references without gaining blanket file access or bypassing quarantine, and CLI/MCP decisions agree.

Details and optional larger ideas—evidence sets, semantic anchors, backlinks, discovery, sharing, collaboration, and Linux integration—live in [`product-vision.md`](product-vision.md) until a concrete user workflow justifies scheduling them.

## 4. Non-negotiable engineering rules

These protect correctness; they survive the intentionally breaking rename.

1. **`SOURCE_ASSET_PROTECTION` (Assets are read-only to the reference core).** The reference core never modifies, moves, or deletes source assets. Registry-owned metadata may be modified through explicit operations. Future source-editing capabilities, if introduced, must be separate, explicitly authorized adapters and must not be invoked implicitly by capture, resolution, opening, or MCP read operations.
2. **Identity is not location or hash.** Moving a file changes its known location, not its identity. Retired aliases never bind to a different asset.
3. **Verify before opening.** Parse → resolve → verify → policy → launch plan → spawn. No unsafe fallback to arbitrary OS handlers or unverified targets.
4. **Quarantine is enforced everywhere.** Never route a quarantined asset into a viewer, previewer, script, or agent content extractor.
5. **Containment is enforced.** No root escape via traversal, encoding, symlinks, normalization, or future imported data.
6. **Ambiguity fails closed.** Candidate search may suggest relinks but must not silently choose among multiple full matches. Offline root ≠ deleted file.
7. **One domain core.** CLI, protocol handler, OS/editor integrations, and future MCP invoke the same Rust logic.
8. **Observable outcomes and scoped disclosure.** Explicit success, no-op, refusal, failure; do not leak private paths/content or automatically replay uncertain mutations.

## 5. First three PRs

1. **PR A — Rename + reset.** Name decision, new CLI/URI/data locations, clean-state tests, safe replacement of our old Windows handler. No migration/compatibility layer.
2. **PR B — Capture UX.** Common capture interface, Explorer copy-reference action, VS Code line-selection capture, basic PDF-page input and clipboard/Markdown tests.
3. **PR C — Audit + repair.** Reverse lookup, read-only audit with JSON output, safe dry-run/candidate repair workflow and failure fixtures.

Prefer small reviewable PRs if a package becomes too large. No fixed delivery dates are implied.

## 6. Definition of done

For a milestone to be marked **DONE**:

- Its primary user flow works end to end on the target platform, including one realistic failure case.
- Negative tests prove no source-file writes, wrong-file launches, identity reassignment, root escape, or quarantine/privacy bypass.
- User-facing commands, emitted URIs, JSON shapes, and error cases are reflected in `docs/contracts/` when they actually ship.
- `docs/architecture.md` describes implemented behavior only; `docs/invariants.md` stays current; ADRs capture accepted hard-to-reverse choices.
- Run formatting, lint, tests, and relevant Windows integration checks (current project convention: `rtk cargo fmt --check`, `rtk cargo clippy --all-targets -- -D warnings`, `rtk cargo test`).
- Update this roadmap's milestone status and note any deferred work rather than describing it as shipped.

## 7. Open decisions

- **Application protocol compatibility (`Obsidian` & `Logseq`):** Run the Application Compatibility Matrix tests in Obsidian (Reading View, Live Preview, Source Mode) and Logseq desktop to determine whether Level 1 `rpin:` links work directly or whether Logseq requires a thin Level 2 plugin adapter due to its protocol allowlist.
- **Revalidation & tracked-document revisions:** `rpin revalidate [--dry-run] [--json] <asset>` now exposes old-vs-new SHA-256 and byte-size previews before accepting in-place edits; future work should add fragment-specific checks (such as page-count/anchor drift warnings and annotation validation) when a document is revised.
- **Shared PDF rendering engine:** Select the Rust-callable PDF rendering backend for `P2.5` snapshot-on-copy and contextual annotation crops while preserving zero source-file writes (`SOURCE_ASSET_PROTECTION`) and quarantine/confidentiality gates.
- **P2.5/P3/P4/P5 ordering:** Reorder based on validated use, not on the numbering alone.

## 8. Documentation ownership

- `docs/plan/product-roadmap.md` — actionable scope, order, exit gates (**this document**).
- `docs/plan/product-vision.md` — audiences, principles, differentiation, optional future capabilities.
- `docs/plan/mvp.md` — original milestone baseline/history.
- `docs/architecture.md` — what current code does, not what it may do.
- `docs/invariants.md`, `docs/contracts/`, `docs/adr/` — enforced rules, shipped interfaces, accepted decisions.

A derived `architecture.prime.md` is **not scheduled**. Revisit only if the implemented codebase becomes hard for contributors or agents to navigate.
