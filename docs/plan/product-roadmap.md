# Product Roadmap — Durable Asset References

> **Status:** Active development plan  
> **Updated:** 2026-11-16  
> **Product name:** `Rootpin` (`rpin` CLI, crate, and `rpin:` URI scheme)  
> **Companion:** [`product-vision.md`](product-vision.md)  
> **Implemented architecture:** [`../architecture.md`](../architecture.md)

## 1. Goal and release boundary

Build a local-first utility that gives existing files durable identities and opens precise locations inside them. A file remains where its owner keeps it; the utility owns only the identity, reference, location mapping, verification, and opening policy.

Optimize for **capture -> paste -> reopen -> diagnose**, not for completing every planned integration at once. Windows is the primary OS workflow; the Rust core remains portable across Windows and Linux.

---

## 2. Implemented core baseline

Full technical details live in [`docs/architecture.md`](../architecture.md) and [`docs/contracts/`](../contracts/README.md):

- **Reference parser & canonicalization (`src/reference.rs`):** parses opaque `rpin:` and authority `rpin://` URIs with PDF page (`#page=N`), line range (`#Lx` / `#Lx-Ly`), W3C Media Fragments URI 1.0 video time (`#t=[npt:]s` / `#t=[npt:]s,e`, supporting seconds and `mm:ss` / `hh:mm:ss` NPT forms), W3C Media Fragments URI 1.0 image region (`#xywh=[pixel:]x,y,w,h`), and reserved `#annot=<id>` fragment syntax.
- **SQLite registry, single & batch resolver (`src/registry.rs`):** `%LOCALAPPDATA%\rpin\registry.sqlite3` storing logical storage roots, immutable 128-bit Crockford Base32 asset IDs, active and retired aliases, root-relative paths, deterministic IANA `mime` classification, lazy SHA-256 verification (distinguishing `"verified"` standalone/Git-pinned files from `"folder_member"` members), Git `@<revision>` commit verification, EXIF-aware `#xywh=` image region bounds validation, sensitivity/license/quarantine policy, and single/batch `rpin resolve [--json] [--batch] <ref>...`.
- **Capture & safe opening (`src/audit.rs`, `src/opener.rs`, `src/protocol.rs`, `src/bin/rpin-open.rs`):** `rpin capture` (standalone file identity by default, explicit `--folder-member`, `--json`, `--copy`, `--markdown`), `SumatraPDF` page opening and `ExternalViewers` current-page capture (`--page %p`), `VS Code` line opening and selection-capture extension (`editors/vscode-rpin/`, guarding against dirty buffers), `mpv` video/audio `#t=` timestamp/interval playback (`RPIN_MPV`), `RPIN_IMAGE_VIEWER` `#xywh=` image-region opening, safe Explorer reveal for quarantined/unhandled assets, and guarded per-user Windows `rpin:` protocol and Explorer context-menu installers invoking the windowless `rpin-open` binary.
- **Inspection, audit, repair, revalidation & policy tightening (`src/audit.rs`):** reverse lookup (`rpin of <path>`), read-only `rpin audit [--json]` (distinguishing `offline_root` from `missing_file` and `hash_mismatch`), guided relocation `rpin repair [--dry-run] [<asset>]`, explicit `rpin relink <asset> (<path> | --scan)`, explicit in-place `rpin revalidate [--dry-run] [--json] <asset>` with old-vs-new fingerprint comparison, and post-capture monotonic policy tightening (`rpin policy <asset> [--sensitivity <level>] [--license <kind>] [--quarantine] [--json]`).
- **Portable identities (`src/manifest.rs`):** metadata-only, versioned manifest export (`rpin export [--root <name>] [--out <file>]`, hashing pending file entries and refusing to overwrite existing files) and transactional/dry-run import (`rpin import [--dry-run] [--map-root <from>=<to>] <file>`) with root remapping, absent-file visibility, monotonic policy merging, and deterministic conflict refusal.

---

## 3. Upcoming roadmap stages

Order is driven by validated daily engineering workflows rather than fixed numbering.

### Stage A — Cross-application compatibility & shared PDF/annotation preview rendering (`PLANNED`)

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

### Stage B — Verified PDF annotation openers (`PLANNED`)

- Video time intervals (`#t=`) via `mpv` (`RPIN_MPV`) and EXIF-aware image regions (`#xywh=`) via `RPIN_IMAGE_VIEWER` are now implemented in `src/opener.rs` and `src/registry.rs`.
- Next in Stage B: implement verified PDF annotation discovery and resolution (`#annot=<id>`, see [`annot.md`](annot.md)) when the target annotation's identity, page, and geometry fingerprint can be validated against the document revision.

**Exit gate:** A verified PDF annotation opens as requested, or fails explicitly without falling back to a misleading whole-file view.

### Stage C — Typed descriptive metadata (`PLANNED`)

Keep `asset_id` and `aliases` strictly as resolution keys while adding optional typed descriptive columns in SQLite (`title`, `notes`, normalized `tags` + `asset_tags`, and `captured_at`) and `PortableManifest`:

- **Population sources (zero friction during capture):**
  1. **Automatic capture defaults:** Record `captured_at` automatically at registration; derive initial `title` from embedded document metadata (such as PDF `/Title`) or normalized filename stem so `capture --markdown` produces `[Okuma OSP-P300 Service Manual (p. 142)](rpin:...)` without prompting.
  2. **Root/directory conventions:** Optional root-level default tags or path-segment tag inference when registering under structured engineering roots.
  3. **Inline CLI flags on `add` / `capture`:** Optional `--title "..."`, `--tag <name>`, and `--notes "..."` flags for scripts and CLI power users.
  4. **Post-capture curation (`rpin meta <asset>`):** Dedicated CLI command to set/update `title`, `notes`, or `--tag` / `--untag` after capture (and in portable manifests with union merge for tags).

### Stage D — Scoped MCP adapter (`PLANNED`)

- Implement a stdio MCP layer over the same Rust core; never create separate identity, parser, resolver, or opening rules.
- Start read-only and root-scoped: list permitted assets, resolve (including batch resolution), format links, inspect permitted registry metadata, and report audit summaries.
- Redact absolute paths and asset content by default. Gate capture/relink and opening as separate privileged operations. Return explicit success/no-op/refusal/error outcomes.

**Exit gate:** An agent can resolve allowed references without gaining blanket file access or bypassing quarantine, and CLI/MCP decisions agree.

---

## 4. Standards profile & external domain boundary

`rpin` follows a **"standards-aligned baseline, not a monolithic repository"** model:

| Concern | Standard / Pattern | How `rpin` applies it |
| :--- | :--- | :--- |
| **Documented information integrity** | **ISO 55001:2024 Clause 7.5** (*Documented Information*) | Physical equipment (`Asset` in ISO 55001 / ForgeOps CMMS) is owned by the operational domain model; `rpin` governs the immutable identity, SHA-256/Git verification, and fragment resolution of the associated *documented information* (manuals, schematics, PLC backups, truth-table matrices, troubleshooting media) |
| **Engineering traceability & configuration applicability** | **ECSS-E-TM-10-25A (ESA COMET)** `ElementDefinition` / `ElementUsage` & `EvidenceLink` | An external engineering or CMMS model (such as ForgeOps CMMS or an Okuma state-table diagnostic model) stores `EvidenceLink` / `Checkpoint Reference` records pointing to canonical `rpin:` URIs conditioned on machine/ROM configuration (`MX-45VA` vs. `MB-46VA`, `MVAC105D` vs. `MVAC102`) |
| **URI & fragment addressing** | **RFC 3986**, **W3C Media Fragments URI 1.0** (`#t=`, `#xywh=`), **RFC 8118** (`#page=`), **RFC 5147** (`#L`), **W3C Web Annotation** (`FragmentSelector`) | Canonical opaque `rpin:` URIs with standard fragment selectors, 128-bit Crockford Base32 ULIDs, and human-readable aliases |
| **Intra-repo vs. external linking** | **CommonMark / GitHub relative link conventions** | Use relative Markdown paths (`./src/registry.rs`) inside the same Git repository; reserve `rpin:` URIs for the repository boundary (external/binary manuals and media fragments) paired with descriptive link text |

---

## 5. Non-negotiable engineering rules

1. **`SOURCE_ASSET_PROTECTION` (Assets are read-only to the reference core).** The reference core never modifies, moves, or deletes source assets. Registry-owned metadata may be modified through explicit operations. Future source-editing capabilities, if introduced, must be separate, explicitly authorized adapters and must not be invoked implicitly by capture, resolution, opening, or MCP read operations.
2. **Identity is not location or hash.** Moving a file changes its known location, not its identity. Retired aliases never bind to a different asset.
3. **Verify before opening.** Parse -> resolve -> verify -> policy -> launch plan -> spawn. No unsafe fallback to arbitrary OS handlers or unverified targets.
4. **Quarantine is enforced everywhere.** Never route a quarantined asset into a viewer, previewer, script, or agent content extractor.
5. **Containment is enforced.** No root escape via traversal, encoding, symlinks, normalization, or imported manifest data.
6. **Ambiguity fails closed.** Candidate search may suggest relinks but must not silently choose among multiple full matches. Offline root != deleted file.
7. **One domain core.** CLI, protocol handler, OS/editor integrations, rendering service, and future MCP invoke the same Rust logic.
8. **Observable outcomes and scoped disclosure.** Explicit success, no-op, refusal, failure; do not leak private paths/content or automatically replay uncertain mutations.

---

## 6. Definition of done for each roadmap stage

- The primary user flow works end to end on the target platform, including realistic failure cases.
- Negative tests prove no source-file writes, wrong-file launches, identity reassignment, root escape, or quarantine/privacy bypass.
- User-facing commands, emitted URIs, JSON shapes, and error cases are reflected in [`docs/contracts/`](../contracts/README.md) in the same change.
- [`docs/architecture.md`](../architecture.md) describes implemented behavior only; [`docs/invariants.md`](../invariants.md) stays current; [`docs/adr/`](../adr/README.md) captures accepted hard-to-reverse choices.
- Formatting, lints, and tests pass cleanly (`rtk cargo fmt --check`, `rtk cargo clippy --all-targets -- -D warnings`, `rtk cargo test`).

---

## 7. Open decisions

- **Application protocol compatibility (`Obsidian` & `Logseq`):** Run the Application Compatibility Matrix tests in Obsidian (Reading View, Live Preview, Source Mode) and Logseq desktop to determine whether Level 1 `rpin:` links work directly or whether Logseq requires a thin Level 2 plugin adapter due to its protocol allowlist.
- **Revalidation & tracked-document revisions:** `rpin revalidate [--dry-run] [--json] <asset>` exposes old-vs-new SHA-256 and byte-size previews before accepting in-place edits; future work can add fragment-specific checks (such as page-count/anchor drift warnings and annotation validation) when a document is revised.
- **Shared PDF rendering engine:** Select the Rust-callable PDF rendering backend for Stage A snapshot-on-copy and contextual annotation crops while preserving zero source-file writes (`SOURCE_ASSET_PROTECTION`) and quarantine/confidentiality gates.

---

## 8. Documentation ownership

- [`docs/plan/product-roadmap.md`](product-roadmap.md) — actionable roadmap stages, compatibility matrix, and exit gates (**this document**).
- [`docs/plan/product-vision.md`](product-vision.md) — audiences, principles, differentiation, optional future capabilities.
- [`docs/plan/annot.md`](annot.md) — PDF annotation reference design note and three-layer `SOURCE_ASSET_PROTECTION` boundary.
- [`docs/architecture.md`](../architecture.md) — what current code does, not what it may do.
- [`docs/invariants.md`](../invariants.md), [`docs/contracts/`](../contracts/README.md), [`docs/adr/`](../adr/README.md) — enforced rules, shipped interfaces, accepted decisions.
