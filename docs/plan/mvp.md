# MVP: a reference that survives a moved folder

- **Status:** Milestones 1 & 2 implemented (Milestones 3 & 4 proposed)
- **Goal:** A `kref:` link clicked in a Logseq or Obsidian note opens the referenced file fragment. The link still works after the file's storage root moves to another drive.
- **History:** Incorporates the design review from PR #1 (closed, 2026-11-04). This document is the single plan. Accepted decisions move into contracts as code implements them.

## Milestones

1. **Working reference (Implemented):** parse a reference, resolve a registered PDF, and open the PDF at the referenced page. Verified with a moved storage root.
2. **Developer integration (Implemented):** VS Code handler (`#Lx` / `#Lx-Ly`), Git revision pinning (`@<revision>`), alias management (`kref alias`, `kref alias retire`), registry listing (`kref root list`, `kref list`), and idempotent capture (`kref capture`).
3. **Engineering media:** photos, video time ranges, image regions, selection sets, and later map features.
4. **AI and collaboration:** scoped retrieval through an MCP server, AI access rules, shared registries, collaboration tools.

Milestone 1 must be usable on its own before any server, web UI, or MCP interface exists.

## Milestone 1 steps (Implemented)

1. **Protocol spike (Done):** verified how Windows `ShellExecute` and Logseq (`mldoc` + Electron `shell.openExternal`) pass `kref:` links to a per-user `HKCU\Software\Classes\kref` handler, documented the `kref://` and empty-path `/` canonicalization in [`docs/contracts/reference-syntax.md`](../contracts/reference-syntax.md), and removed the spike handler.
2. **Reference parser (Done):** normative grammar in [`docs/contracts/reference-syntax.md`](../contracts/reference-syntax.md), table-driven tests in `src/reference.rs`, and `kref parse`.
3. **Manual registry (Done):** `kref root add`, `kref add`, `kref alias`, and `kref resolve` over machine-local SQLite (`src/registry.rs`), returning the versioned JSON result (`schema_version: 1`) documented in [`docs/contracts/resolve-json.md`](../contracts/resolve-json.md).
4. **PDF opening (Done):** `kref open kref:okuma-svc#page=142` launches `SumatraPDF` with `-page 142 <path>` (`src/opener.rs`), verified across a moved storage root in `tests/milestone1_cli.rs`.
5. **Protocol installation (Done):** `kref install-protocol` and `kref uninstall-protocol` (`src/protocol.rs`) register the windowless `kref-open` binary (`src/bin/kref-open.rs`).
6. **Explicit relink (Done):** `kref relink <asset> (<path> | --scan)` (`src/registry.rs`), supporting both explicit path relinking and SHA-256 root scanning with `ambiguous_relocation` detection.

## Milestone 2 steps (Implemented)

1. **Registry inspection & idempotent capture (Done):** `kref root list`, `kref list`, and `kref capture <path> [--alias <alias>] [--page <N> | --lines <L> | --time <T> | --xywh <R>] [--pin-git | --rev <sha>] [--markdown]`, reusing existing file or enclosing folder assets without overwriting existing policy attributes.
2. **Alias retirement (Done):** `kref alias retire <alias>` permanently marks an alias as retired (`retired = 1`), resolving it with `deprecated_alias: true` and preventing reassignment.
3. **VS Code handler & line-range validation (Done):** `src/opener.rs` opens text/code/PLC/CNC files in VS Code (`Code.exe --reuse-window --goto <path>:<start>:1`) and `src/registry.rs` verifies `#Lx-Ly` bounds against the file's line count.
4. **Git revision pinning (Done):** `@<revision>` expands abbreviated commit prefixes (`7..64` hex chars) strictly against commit objects in the enclosing Git repository, emits the full commit hash in `canonical_reference`, and verifies the working-tree file matches the committed blob.

## Identity model

An asset has a registry-assigned **asset ID** that never changes. Paths and content hashes are observations about the asset, not the asset's identity.

- **Asset ID:** 128 random bits, encoded as 26 Crockford Base32 characters. The encoding has 130 bits of capacity, so two unused high bits leave three usable bits in the first character (`0` to `7`). The ID carries no time ordering.
- **Alias:** a human-readable name such as `okuma-svc`. An alias always starts with a lowercase letter, so the parser distinguishes an alias from an ID by the first character. An asset can have several aliases. Once issued, an alias always points to the same asset. A retired alias resolves with `deprecated_alias: true` and is never reassigned.
- **Storage root:** a named prefix such as `siemens = F:\Siemens`. A location is stored as a root name plus a relative path. Root mappings are machine-local, so Windows and Arch can map the same root name to different paths.

| Asset kind | Examples | Location record | Content check |
|---|---|---|---|
| Unchanging | manuals, photos, videos, backups | root + relative path | SHA-256 |
| Changing | code, PLC exports, configs | Git repository + repo-relative path | Git revision |

## Enforced invariants

System invariants and load-bearing rationale are tracked in [`docs/invariants.md`](../invariants.md).

## Deferred (Milestones 3 & 4)

- **Selection sets:** a named, captioned list of references (photos from several jobs, a manual page, a video span). A selection set is the building block for training reports, customer reports, and AI context packages. Milestone 3.
- **Engineering media handlers:** video time-range playback (`#t=start,end` via `mpv` / `vlc`) and image-region viewer (`#xywh=x,y,w,h`). Milestone 3.
- **Durable code anchors:** a stored W3C `TextQuoteSelector` (quoted text, context, revision). Re-anchoring is never silent.
- Capture integrations (Explorer context menu, VS Code command), HTTP previews, full-text search and OCR, the MCP server, the Arch `xdg-mime` handler, and collaboration.
