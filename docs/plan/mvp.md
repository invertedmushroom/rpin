# MVP: a reference that survives a moved folder

- **Status:** Proposed
- **Goal:** A `kref:` link clicked in a Logseq or Obsidian note opens the referenced file fragment. The link still works after the file's storage root moves to another drive.
- **History:** Incorporates the design review from PR #1 (closed, 2026-11-04). This document is the single plan. Accepted decisions move into contracts as code implements them.

## Milestones

1. **Working reference:** parse a reference, resolve a registered PDF, and open the PDF at the referenced page. Verified with a moved storage root.
2. **Developer integration:** VS Code handler, Git revision pinning, line ranges, alias management.
3. **Engineering media:** photos, video time ranges, image regions, selection sets, and later map features.
4. **AI and collaboration:** scoped retrieval through an MCP server, AI access rules, shared registries, collaboration tools.

Milestone 1 must be usable on its own before any server, web UI, or MCP interface exists.

## Milestone 1 steps

1. **Protocol spike:** a throwaway, windowless, per-user `kref:` handler that logs the exact argument that Windows passes to the handler. Click test links in Logseq and Obsidian. Done when the log shows whether `#`, percent-encoding, UTF-8, and quoting survive each path, and the handler is uninstalled.
2. **Reference parser:** the normative grammar in `docs/contracts/reference-syntax.md`, a parser with table-driven tests, and `kref parse`. Done when every valid and invalid example in the contract has a passing test.
3. **Manual registry:** `kref root add`, `kref add`, `kref alias`, and `kref resolve` over machine-local SQLite. Only explicitly registered files enter the registry. Done when `kref resolve` returns the versioned JSON result for a registered PDF.
4. **PDF opening:** `kref open kref:okuma-svc#page=142` launches SumatraPDF with the argument list `-page 142 <path>`. Done when the same link opens the same page after only the root mapping changes.
5. **Protocol installation:** `kref install-protocol` and `kref uninstall-protocol` register the windowless `kref-open` binary. Done when a click in Logseq and in Obsidian opens the fragment without a console window.
6. **Explicit relink:** `kref relink <asset> <path>`. Hash-based relocation comes later.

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

Hash equality proves equal content, not equal identity: two folders can hold byte-identical manuals. When exactly one confirmed candidate exists in the asset's root, `kref` can repair the location. When several candidates exist, `kref` reports `ambiguous_relocation` and changes nothing. Milestone 1 implements explicit `relink` only.

### Registry storage

Each machine keeps its registry in machine-local SQLite. Live SQLite files are never synchronized through Git or file sync. Multi-machine use (milestone 4) needs a versioned logical export and import format that excludes machine-local root mappings.

## Reference syntax

```text
kref:<asset>[@<revision>][/<member>...][#<fragment>]
```

Step 2 turns this summary into the normative contract `docs/contracts/reference-syntax.md`.

- **Asset:** an alias or an asset ID. Aliases and IDs never contain `/`, `@`, or `#`.
- **Revision:** a Git commit hash. `kref` emits the full hash. Input may use an abbreviation of at least 7 hex characters, which resolution expands and rejects when ambiguous. Branch and tag names are not revisions.
- **Member:** one or more percent-encoded UTF-8 path segments inside a folder asset. Decoding happens exactly once, and `+` is not a space. Each decoded segment must be a portable filename (see [Member names](#member-names)).
- **Fragment:** exactly one selector:

| Media | Fragment | Meaning |
|---|---|---|
| PDF | `page=142` | Physical page, 1-based. The `page=label:` prefix is reserved for printed page labels such as `5-12`. |
| Text and code | `L220` or `L220-L246` | 1-based, inclusive. RFC 5147 `line=` is not accepted until a consumer needs it. |
| Video and audio | `t=125` or `t=125,175` | Seconds, non-negative, at most 3 decimals. The end is strictly after the start. |
| Image region | `xywh=10,20,300,200` | Pixels. Width and height are positive. |

The parser rejects unknown, malformed, and combined selectors. A failed reference never opens a different location.

### Member names

Roots map across Windows and Linux, so a decoded member segment must be a valid filename on both. The parser rejects a segment that:
- is empty, `.`, or `..`
- contains a control character, `/`, `\`, `:`, `*`, `?`, `"`, `<`, `>`, or `|`. A `:` would also address an NTFS alternate data stream.
- ends with a dot or a space. Windows silently strips these, so `a.pdf.` would open `a.pdf`.
- is a reserved Windows device name (`CON`, `PRN`, `AUX`, `NUL`, `COM0`–`COM9`, `LPT0`–`LPT9`, `COM¹`–`COM³`, `LPT¹`–`LPT³`), case-insensitively, with or without an extension.

The resolver compares member names case-insensitively on Windows and after Unicode NFC normalization on all platforms. The resolver keeps the on-disk spelling. A file whose name fails these rules can still be registered as its own asset.

### Errors

Each error class has a stable kind and exit code, so adapters can branch without parsing messages:

| Kind | Exit code | Stage |
|---|---|---|
| `invalid_reference` | 10 | parse |
| `unsupported_fragment` | 11 | parse |
| `unknown_asset` | 20 | resolve |
| `unmapped_root` | 21 | resolve |
| `missing_file` | 22 | resolve |
| `ambiguous_relocation` | 23 | resolve |
| `handler_unavailable` | 30 | open |
| `policy_denied` | 31 | open |

`kref resolve` returns versioned JSON containing the canonical reference, asset ID, location status, fragment, and verification state. The local CLI may print paths. A future HTTP or MCP interface treats paths as sensitive and has its own authorization boundary.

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

| Scenario | Expected behavior |
|---|---|
| Storage root moves from `E:\manuals` to `F:\manuals` | The reference opens after only the root mapping changes. |
| One registered PDF is renamed within its root | `missing_file` until explicit relink. |
| A scan finds two identical copies | `ambiguous_relocation`. The asset location is unchanged. |
| `[Manual](kref:okuma-svc#page=142)` is clicked in a note | The handler receives the intact reference, and the viewer opens physical page 142. |
| A member name contains spaces or UTF-8 characters | The percent-encoded member resolves to the intended file. |
| Input contains `..`, an encoded `/`, or a malformed fragment | Parsing fails, and no viewer launches. |
| A quarantined program is opened | No program launches. Only reveal in file manager. |

## Candidate invariants

These invariants move into [`docs/invariants.md`](../invariants.md) when code enforces them:

- `kref` never moves, renames, or writes asset files.
- An issued alias never points to a different asset.
- A location is stored as a root name plus a relative path, never as an absolute path.
- A quarantined asset never reaches an opening handler.
- Only a unique full SHA-256 match repairs a location. Size or modification-time equality never counts as verification.
- A reference that fails to parse or resolve never launches a viewer.

## Deferred

- **Selection sets:** a named, captioned list of references (photos from several jobs, a manual page, a video span). A selection set is the building block for training reports, customer reports, and AI context packages. Milestone 3.
- **Durable code anchors:** a stored W3C `TextQuoteSelector` (quoted text, context, revision). Re-anchoring is never silent. Milestone 2 starts with revision-pinned line ranges.
- Capture integrations, HTTP previews, full-text search and OCR, the MCP server, the Arch `xdg-mime` handler, and collaboration.

## Open questions

1. **Authority form:** do note applications rewrite `kref:x` to `kref://x`? The protocol spike decides whether the parser accepts `kref://`.
2. **Raw characters:** do note applications percent-encode spaces and UTF-8 before invoking the handler, or pass them raw? The protocol spike decides which raw characters the parser accepts.
3. **Printed page labels:** which PDF viewers can open a page by its label? This decides when `page=label:` is worth implementing.
