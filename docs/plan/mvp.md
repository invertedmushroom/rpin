# MVP: a reference that survives a moved folder

- **Status:** Milestone 1 implemented (Milestones 2–4 proposed)
- **Goal:** A `kref:` link clicked in a Logseq or Obsidian note opens the referenced file fragment. The link still works after the file's storage root moves to another drive.
- **History:** Incorporates the design review from PR #1 (closed, 2026-11-04). This document is the single plan. Accepted decisions move into contracts as code implements them.

## Milestones

1. **Working reference (Implemented):** parse a reference, resolve a registered PDF, and open the PDF at the referenced page. Verified with a moved storage root.
2. **Developer integration:** VS Code handler, Git revision pinning, line ranges, alias management.
3. **Engineering media:** photos, video time ranges, image regions, selection sets, and later map features.
4. **AI and collaboration:** scoped retrieval through an MCP server, AI access rules, shared registries, collaboration tools.

Milestone 1 must be usable on its own before any server, web UI, or MCP interface exists.

## Milestone 1 steps

1. **Protocol spike (Done):** verified how Windows `ShellExecute` and Logseq (`mldoc` + Electron `shell.openExternal`) pass `kref:` links to a per-user `HKCU\Software\Classes\kref` handler, documented the `kref://` and empty-path `/` canonicalization in [`docs/contracts/reference-syntax.md`](../contracts/reference-syntax.md), and removed the spike handler.
2. **Reference parser (Done):** normative grammar in [`docs/contracts/reference-syntax.md`](../contracts/reference-syntax.md), table-driven tests in `src/reference.rs`, and `kref parse`.
3. **Manual registry (Done):** `kref root add`, `kref add`, `kref alias`, and `kref resolve` over machine-local SQLite (`src/registry.rs`), returning the versioned JSON result (`schema_version: 1`) documented in [`docs/contracts/resolve-json.md`](../contracts/resolve-json.md).
4. **PDF opening (Done):** `kref open kref:okuma-svc#page=142` launches `SumatraPDF` with `-page 142 <path>` (`src/opener.rs`), verified across a moved storage root in `tests/milestone1_cli.rs`.
5. **Protocol installation (Done):** `kref install-protocol` and `kref uninstall-protocol` (`src/protocol.rs`) register the windowless `kref-open` binary (`src/bin/kref-open.rs`).
6. **Explicit relink (Done):** `kref relink <asset> (<path> | --scan)` (`src/registry.rs`), supporting both explicit path relinking and SHA-256 root scanning with `ambiguous_relocation` detection.

## Identity model

An asset has a registry-assigned **asset ID** that never changes. Paths and content hashes are observations about the asset, not the asset's identity.

- **Asset ID:** 128 random bits, encoded as 26 Crockford Base32 characters. The encoding has 130 bits of capacity, so two unused high bits leave three usable bits in the first character (`0` to `7`). The ID carries no time ordering.
- **Alias:** a human-readable name such as `okuma-svc`. An alias always starts with a lowercase letter, so the parser distinguishes an alias from an ID by the first character. An asset can have several aliases. Once issued, an alias always points to the same asset. A retired alias resolves with a warning and is never reassigned.
- **Storage root:** a named prefix such as `siemens = F:\Siemens`. A location is stored as a root name plus a relative path. Root mappings are machine-local, so Windows and Arch can map the same root name to different paths.

| Asset kind | Examples | Location record | Content check |
|---|---|---|---|
| Unchanging | manuals, photos, videos, backups | root + relative path | SHA-256 |
| Changing | code, PLC exports, configs | Git repository + repo-relative path | Git revision |

### Hashing

Registration records size and modification time immediately and marks the SHA-256 as pending. `kref` computes the full SHA-256 lazily (on first resolve or on request), because a 3.44 TB archive cannot be hashed eagerly. Size, modification time, and sampled hashes can shortlist relocation candidates. Only a full SHA-256 match confirms a candidate.

### Relocation

Hash equality proves equal content, not equal identity: two folders can hold byte-identical manuals. When exactly one confirmed candidate exists in the asset's root, `kref` can repair the location. When several candidates exist, `kref` reports `ambiguous_relocation` and changes nothing.

### Registry storage

Each machine keeps its registry in machine-local SQLite. Live SQLite files are never synchronized through Git or file sync. Multi-machine use (milestone 4) needs a versioned logical export and import format that excludes machine-local root mappings.

## Reference syntax

```text
kref:<asset>[@<revision>][/<member>...][#<fragment>]
```

See the normative contract [`docs/contracts/reference-syntax.md`](../contracts/reference-syntax.md).

## Policy attributes

Policy concerns are independent attributes, not one label. A Siemens executable can be licensed, confidential, and quarantined at once.

| Attribute | Values | Milestone 1 enforcement |
|---|---|---|
| `sensitivity` | `public`, `internal`, `confidential` | Recorded only |
| `license` | `unrestricted`, `restricted` | Recorded only |
| `quarantine` | `true`, `false` | Enforced: reveal in file manager only |

A future AI interface denies access unless an explicit rule grants that operation. The ability to resolve a location locally never implies AI access.

## Launch safety

- `kref` launches allowlisted viewers with validated argument arrays. `kref` never builds a shell command string from a reference or a path.
- `kref` validates both the incoming reference and the stored handler configuration before launch.
- When a file type has no approved handler, `kref open` reveals the file in the file manager instead of using the OS default handler. The OS default handler could run an executable or open an archive.
- The protocol entry points to `kref-open`, a binary built with `#![windows_subsystem = "windows"]`, so a click does not flash a console window.

## Acceptance scenarios

All Milestone 1 acceptance scenarios are verified in `tests/milestone1_cli.rs` and `src/reference.rs`:

| Scenario | Expected behavior |
|---|---|
| Storage root moves from `E:\manuals` to `F:\manuals` | The reference opens after only the root mapping changes. |
| One registered PDF is renamed within its root | `missing_file` until explicit relink. |
| A scan finds two identical copies | `ambiguous_relocation`. The asset location is unchanged. |
| `[Manual](kref:okuma-svc#page=142)` is clicked in a note | The handler receives the intact reference, and the viewer opens physical page 142. |
| A member name contains spaces or UTF-8 characters | The percent-encoded member resolves to the intended file. |
| Input contains `..`, an encoded `/`, or a malformed fragment | Parsing fails, and no viewer launches. |
| A quarantined program is opened | No program launches. Only reveal in file manager. |

## Enforced invariants

Milestone 1 invariants are promoted to and tracked in [`docs/invariants.md`](../invariants.md).

## Deferred

- **Selection sets:** a named, captioned list of references (photos from several jobs, a manual page, a video span). A selection set is the building block for training reports, customer reports, and AI context packages. Milestone 3.
- **Durable code anchors:** a stored W3C `TextQuoteSelector` (quoted text, context, revision). Re-anchoring is never silent. Milestone 2 starts with revision-pinned line ranges.
- Capture integrations, HTTP previews, full-text search and OCR, the MCP server, the Arch `xdg-mime` handler, and collaboration.

## Resolved spike questions & remaining open questions

1. **Authority form (Resolved in Step 1):** Logseq's `mldoc` link formatter rewrites `[Manual](kref:okuma-svc#page=142)` to `kref://okuma-svc#page=142`, and Windows `ShellExecute` (`UrlCanonicalizeW`) turns an empty-path authority URI into `kref://okuma-svc/#page=142`. `reference::parse` accepts `kref://` (and strips a single empty root slash before `#` or end-of-string), while always emitting canonical opaque `kref:` URIs.
2. **Raw characters (Resolved in Step 1):** Percent-encoded UTF-8 (`%C5%BEica%20A.jpg`) and `#` fragments survive Logseq and Windows `ShellExecute` intact without double-encoding.
3. **Printed page labels (Open for Milestone 3+):** which PDF viewers can open a page by its label? This decides when `page=label:` is worth implementing.
