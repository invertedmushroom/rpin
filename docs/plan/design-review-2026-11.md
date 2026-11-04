# Kref design review: first vertical slice and unresolved contracts

- **Status:** Proposal, for review; not implemented
- **Date:** 2026-11-04
- **Target:** An end-to-end click from a note to a real file fragment, without importing or copying the file
- **Related:** [MVP](mvp.md), [ADR 0001](../adr/0001-os-level-reference-service.md)

This proposal preserves the app-independent, read-only asset registry in ADR 0001. It deliberately does not change accepted contracts or claim existing behavior.

## Review of the five MVP open questions

| Question | Proposed MVP decision | Why |
| --- | --- | --- |
| Asset IDs | Generate opaque, globally unique 128-bit random IDs; encode compactly (e.g., 26 Base32 characters). Keep human-friendly aliases separate. | Offline creation and future registry merging must not turn a path or a content hash into identity. No time ordering is needed for identity. |
| Durable code anchors | Support revision-pinned line ranges first. Capture a full Git commit ID when available. Design a later stored anchor containing quoted text plus surrounding context, but do not auto-reanchor silently. | A pinned revision is reproducible; text matching can be ambiguous after edits. |
| Registry and sync | Store the working catalog in machine-local SQLite. Keep mount/root mappings machine-local. Add a versioned logical export/import format before multi-machine sync; do **not** synchronize live SQLite files using Git or file sync. | Prevent database locking conflicts and avoid leaking machine-specific paths. |
| Hashing cost | Do not hash an entire storage root on registration. Allow a pending/unverified fingerprint, and calculate a full SHA-256 lazily or on request. Size/mtime/sample hashes may shortlist candidates, but never prove relocation. | Multi-terabyte archives make eager scans impractical; weak fingerprints cannot establish identity. |
| Text fragments | Emit human-readable 1-based inclusive `#L220-L246`. Accept RFC 5147 selectors later if a consumer needs them, through an explicit parser extension. | Avoid introducing two equivalent fragment syntaxes before a real interoperability need. |

These are recommendations, **not** finalized ADRs. Once accepted, update the corresponding contracts and invariants with tests.

## Reference syntax risks to resolve before shipping

The existing form is good:

```text
kref:<asset>[@<revision>][/<member>][#<fragment>]
```

But a parser needs a **normative** grammar. Before the first public reference is issued, specify the following:

1. **Escaping:** aliases and IDs cannot contain reserved separators `/`, `@`, or `#`. UTF-8 member names are encoded with standard percent-encoding, and decoded exactly once. Do not treat `+` as a space. Reject malformed percent sequences, decoded NUL, path separators inside an encoded segment, empty segments, `.`, and `..`.
2. **Revision:** emit a full resolved Git commit hash for reproducible links. If shorthand hashes such as the README's `@3f2a1c` are accepted on input, resolve them against the repository and reject ambiguity; never use a moving branch name as a durable revision.
3. **Fragment validation:** `page=N` means physical 1-based PDF page; `Lx-Ly` is inclusive and 1-based; `t=start,end` uses finite nonnegative seconds and a strictly later end; `xywh=x,y,w,h` uses a positive width and height. Reject unknown or malformed forms rather than silently opening an unrelated location.
4. **Folder members:** a folder/member reference must stay inside that folder after filesystem canonicalization, including when symlinks are involved. If a photo is moved independently of its folder, a path-based member can become stale. Register frequently referenced members as their own assets when independent identity matters.
5. **Protocol interoperability:** verify that actual Logseq/Obsidian Markdown links preserve the `#` fragment all the way through Windows URL protocol invocation. Do not assume a web browser, Markdown renderer, and OS shell pass an opaque custom-scheme URI identically. Test percent-encoded filenames and spaces as well.
6. **Error model:** distinguish invalid syntax, unknown asset, unmapped root, missing file, ambiguous relocated content, unsupported fragment, unavailable handler, and access/policy denial. A failed link must never quietly open a different file.

An explicit versioned JSON contract for `kref resolve` should precede external adapters. Return a canonical reference, asset ID, location status, fragment data, and verification state. Treat a path printed by the local CLI as sensitive; a future web or MCP API needs its own authorization boundary.

## Security and provenance changes worth making early

- **Separate policy dimensions:** `customer`, `licensed`, and `quarantine` are not mutually exclusive. Replace the single-enum proposal with orthogonal classification/tags (for example sensitivity, license restrictions, quarantine). Quarantine is a hard prohibition on launching a handler. Future AI access must be explicitly allowed, not inferred from the ability to resolve a location locally.
- **No command strings:** pass validated argument arrays to allowlisted viewers; never interpolate a URI or path into a shell command. Validate both an untrusted incoming `kref:` URI and a stored handler configuration before launching.
- **No accidental execution:** opening binary backups, executable archives, and unknown file types through the OS default handler can be dangerous. Default to revealing unknown types in the file manager until a handler is explicitly approved; keep quarantined types reveal-only.
- **No silent hash reassignment:** two locations can contain byte-identical manuals. Hash equality can identify the same *content* without proving the same asset identity. Mark multiple relocation candidates as ambiguous.
- **Preserve provenance:** fragment references should optionally record source revision/hash and capture timestamp. Reports can embed selected material when exported, but their source links must continue to identify the original asset.

## Proposed first end-to-end slice

Prioritize the highest-risk integration **before** building scanners, previews, full-text search, or an MCP server.

1. **Protocol spike:** create a tiny Windows current-user `kref:` handler that logs the exact argument received. Click two Markdown links in Logseq and Obsidian: a PDF page fragment and a UTF-8 filename. Determine whether `#`, percent encoding, and quoting survive. Uninstall cleanly after the test.
2. **Parse contract and tests:** document the accepted grammar; add a dependency-free `kref parse` or minimal parser library with tests for all valid/invalid cases. Fuzz the parser when convenient; the OS protocol receives untrusted strings.
3. **Manual catalog:** `root add`, `add`, `alias`, and `resolve` with local SQLite. Use an explicitly registered storage root and do not import any bulk archive.
4. **PDF opening:** `kref open kref:okuma-svc#page=142` invokes SumatraPDF with separate arguments, including `-page 142`. Reconfigure the root path and verify that the same link opens the same PDF without a copied file.
5. **Code/video opening:** add VS Code line and mpv timestamp handlers; enforce policy gates and provide clear fallbacks for missing tools.
6. **Move recovery:** implement explicit `relink` first. Add lazy-hash scanning later, with ambiguous matches never auto-selected.

### Acceptance scenarios

| Scenario | Expected behavior |
| --- | --- |
| Move a storage root from `E:\\manuals` to `F:\\manuals` | Existing reference still opens after changing only the root mapping. |
| Rename one registered PDF within a root | Link reports missing until explicit relink or verified unique relocation. |
| Two identical PDF copies found in a scan | Resolver reports ambiguity; does not silently change asset identity. |
| Paste `[Manual](kref:okuma-svc#page=142)` in a note | The OS receives an intact reference and the viewer opens physical page 142. |
| Use a Windows filename with spaces or UTF-8 characters | Encoded member resolves to the intended file, not another path. |
| Input contains `../`, encoded path separator, or malformed fragment | Parsing or resolution fails safely without launching a viewer. |
| Reference a quarantined program | No program is launched; only approved reveal-in-file-manager action is allowed. |
| Access a customer asset through a future AI interface | Denied by default unless an explicit permission policy grants that operation. |

## Separate workstream: agent skills

The repository includes a substantial `.agents/skills/` tree while the Rust implementation is a stub. This is useful during development, but if the same generic skills are copied into multiple repositories, it reproduces the duplication problem kref aims to solve.

Keep **project-specific instructions** in this repository. For **shared generic skills**, consider a separately versioned skills catalog plus a small manifest declaring skill name, source, and pinned revision. A local installation/synchronization command can expose the relevant skills to each harness using copies, symlinks, or junctions as appropriate for that platform. Do not require all harnesses to adopt one directory layout.

This workstream is independent of the file reference MVP and should not block the first clickable PDF reference.

## Features intentionally deferred

- Real-time co-editing and customer permissions are a separate collaboration service.
- Search indexing, OCR, PDF excerpt previews, map previews, and AI retrieval consume references after identity and resolution are dependable.
- A **selection set** (a curated list of source fragments, photos, map features, and video spans) could later be a first-class kref object. It would directly support generating a training report from selected material across multiple jobs, without duplicating originals in the working catalog.
