# kref

A file exists in one authoritative location. Its contents, metadata, and relationships are reusable from anywhere.

`kref` is a small OS-level registry and resolver for references to files and fragments of files. It is not tied to any note application:

```text
kref:okuma-svc#page=142                  a page of a PDF manual
kref:machine-17-ladder@3f2a1c7#L220-L246 lines of a program at a Git revision
kref:repair-2026-10-photos/038.jpg       one photo in a job folder
kref:training-video#t=125,175            a time range in a video
```

A reference can be pasted into Logseq, Obsidian, a README, an issue, or a report. When a user clicks the reference, `kref` resolves the reference to the file's current location and opens the appropriate program (SumatraPDF, VS Code, a media player, or the file manager) at the referenced fragment.

## Status

Milestones 1 & 2 and the P1/P2 inspection, audit, repair, and revalidation commands are implemented:

- `kref parse <ref>` — validate and canonicalize a `kref:` (or `kref://`) reference.
- `kref root add <name> <path>` / `kref root list` — map or inspect local storage roots.
- `kref add <path> [--alias <alias>] [--sensitivity <level>] [--license <kind>] [--quarantine]` — register a file or folder asset under a configured storage root.
- `kref capture <path> [--alias <alias>] [--page <N> | --lines <L> | --time <T> | --xywh <R>] [--pin-git | --rev <sha>] [--markdown] [--json] [--copy]` — idempotently register or reuse a file or enclosing folder asset, emit a canonical reference, Markdown link, or structured JSON, and optionally copy to the clipboard.
- `kref of <path>` — reverse-lookup an on-disk file or folder to inspect its registered asset ID, aliases, policy, and verification state (`verified`, `unhashed`, `hash_mismatch`, or `directory`).
- `kref list` — list registered assets, aliases, verification hashes, and policies as JSON.
- `kref alias <asset> <alias>` / `kref alias retire <alias>` — assign or retire an immutable alias.
- `kref resolve <ref>` — resolve a reference to its local path, fragment, policy, and SHA-256 or Git commit verification status (`schema_version: 1` JSON).
- `kref open [--dry-run] <ref>` — open a resolved PDF at `#page=N` in SumatraPDF, open code/text/PLC files at `#Lx-Ly` in VS Code, or reveal quarantined/unhandled files in the file manager.
- `kref audit [--json]` — read-only health check across all roots and assets, distinguishing offline storage roots from missing files and in-place hash mismatches.
- `kref repair [--dry-run] [<asset>]` — scan online roots for SHA-256 relocation candidates, listing ambiguous candidates or applying unique relocations.
- `kref revalidate <asset>` — explicitly accept a new SHA-256, size, and modification time after an authorized in-place edit (such as saving embedded PDF annotations) while preserving asset ID and aliases.
- `kref relink <asset> (<path> | --scan)` — relink a moved or renamed file within its storage root explicitly or by unique SHA-256 scan.
- `kref install-protocol` / `kref uninstall-protocol` — register or remove the windowless `kref-open` per-user `kref:` protocol handler on Windows (with foreign-handler ownership protection).

## Documentation

- [`docs/architecture.md`](docs/architecture.md): implemented architecture.
- [`docs/invariants.md`](docs/invariants.md): system invariants and load-bearing rationale.
- [`docs/contracts/`](docs/contracts/README.md): behavioral contracts across seams (`reference-syntax.md`, `resolve-json.md`).
- [`docs/adr/`](docs/adr/README.md): architectural decision records.
- [`docs/plan/`](docs/plan/README.md): product vision, roadmap, PDF annotation design note, and MVP plan (`product-vision.md`, `product-roadmap.md`, `annot.md`, `mvp.md`).
