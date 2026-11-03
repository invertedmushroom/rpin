# MVP: registry, resolver, and opening handlers

- **Status:** Proposed
- **Goal:** A reference pasted into a Logseq note opens the right program at the right fragment after the referenced file has moved.

## Scope

In scope:
1. A SQLite registry of storage roots, assets, aliases, locations, and policy labels.
2. A parser for `kref:` references.
3. `kref resolve`, which prints the current location and fragment as JSON.
4. `kref open`, which dispatches a reference to an opening handler.
5. Opening handlers for VS Code, SumatraPDF, mpv, and the OS default.
6. Registration of the `kref:` protocol for the current Windows user.

Out of scope for the MVP (later stages): capture integrations ("copy reference to selection"), local HTTP previews, the MCP server for agents, import of the `yandex` maintenance catalogue, the Arch Linux `xdg-mime` handler, full-text search, and collaboration.

## Identity model

An asset has a registry-assigned ID that never changes. Paths and content hashes are observations about the asset, not the asset's identity.

| Asset kind | Examples | Location record | Content check | Repair after a move |
|---|---|---|---|---|
| Unchanging | manuals, photos, videos, backups | storage root + relative path | SHA-256 | A root scan finds the same hash at a new path. |
| Changing | code, PLC exports, configs | Git repository + repo-relative path | Git revision | Git history (`git log --follow`) or a manual re-link. |

**Storage roots** are named prefixes such as `siemens = F:\Siemens` or `cnc-pdf = E:\dev\projects\yandex\downloads_cnc`. A location is stored as a root name plus a relative path. When a drive letter or mount point changes, the user edits one root, and every reference resolves again. Each machine (Windows, Arch) can map the same root name to a different path.

**Aliases** are human-readable names such as `okuma-svc`. An asset can have several aliases. Once issued, an alias always points to the same asset. A retired alias resolves with a warning and is never reassigned.

## Reference syntax

```text
kref:<asset>[@<revision>][/<member>][#<fragment>]
```

- `<asset>`: an alias or an asset ID.
- `@<revision>`: a Git revision for a changing asset.
- `/<member>`: a path inside a folder asset, for example one photo in a job folder.
- `#<fragment>`: a part of the file. Existing standards are reused where the syntax is readable:

| Media | Fragment | Origin |
|---|---|---|
| PDF | `page=142` | RFC 8118 |
| Text and code | `L220-L246` | GitHub convention, 1-based and inclusive |
| Video and audio | `t=125,175` | W3C Media Fragments (seconds) |
| Image region | `xywh=10,20,300,200` | W3C Media Fragments (pixels) |

## Policy labels

Every asset has exactly one policy label from its registration: `open`, `internal`, `customer`, `licensed`, or `quarantine`. The MVP enforces `quarantine` only: `kref open` reveals a quarantined file in the file manager and never passes the file to an opening handler. The other labels exist so that later consumers (HTTP previews, the MCP server) can filter without a data migration.

## Windows protocol handler

`kref install-protocol` writes `HKCU\Software\Classes\kref` so that a click on `kref:...` runs `kref open "%1"`. A console-subsystem binary flashes a console window on every click, so the protocol entry points to a second binary target (`kref-open`) built with `#![windows_subsystem = "windows"]`. Both targets share the same library code.

## Steps

1. Reference parser with unit tests for every fragment form and malformed input. Done when `kref parse <ref>` round-trips each example in this document.
2. Registry schema and `kref root add`, `kref add <path> [--alias]`, `kref alias`. Done when an added PDF resolves to its absolute path.
3. `kref scan <root>`: hash files and repair moved locations. Done when a test moves a file within a root and the reference resolves to the new path.
4. `kref open` with handlers and the quarantine rule. Done when manual checks open a real Okuma PDF at page 142 in SumatraPDF, a source file at a line in VS Code, and a video at a timestamp in mpv.
5. `kref install-protocol` and `kref-open`. Done when a `kref:` link clicked in Logseq and in Obsidian opens the fragment without a console flash.

## Candidate invariants

These invariants move into [`docs/invariants.md`](../invariants.md) when code enforces them:

- `kref` never moves, renames, or writes asset files.
- An issued alias never points to a different asset.
- A location is stored as a root name plus a relative path, never as an absolute path.
- A quarantined asset never reaches an opening handler.
- `size` or `mtime` equality never counts as content verification. Only a hash match repairs a location.

## Open questions

1. **Asset ID format:** ULID (sortable, 26 characters) or a shorter random ID? IDs appear in pasted references only when an asset has no alias.
2. **Durable anchors for code:** A line range breaks when lines are inserted. Should capture tools register an anchor record (W3C `TextQuoteSelector`: quoted text plus context, and the revision) and emit a short `kref:a/<anchor-id>` reference? An alternative is an inline line range plus `@<revision>`.
3. **Registry location and sync:** Should each machine keep one registry in its user data directory, or should the registry live in a Git repository so that Windows and Arch share it? A shared registry needs root mappings for each machine.
4. **Hashing cost:** The Siemens archive is 3.44 TB. A full SHA-256 pass is slow. Options: hash lazily on first reference, or use a cheap pre-check (size plus the hash of the first and last MiB) before a full hash.
5. **Line fragment standard:** RFC 5147 `line=a,b` counts zero-based line boundaries, so `line=219,246` selects lines 220 to 246. The GitHub form is easier to read. Should the parser also accept RFC 5147?
