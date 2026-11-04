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

Milestone 1 is implemented:

- `kref parse <ref>` — validate and canonicalize a `kref:` (or `kref://`) reference.
- `kref root add <name> <path>` — map a logical storage root to a local directory.
- `kref add <path> [--alias <alias>] [--sensitivity <level>] [--license <kind>] [--quarantine]` — register a file or folder asset under a configured storage root.
- `kref alias <asset> <alias>` — assign an immutable alias to an existing asset.
- `kref resolve <ref>` — resolve a reference to its local path, fragment, policy, and lazy SHA-256 verification status (`schema_version: 1` JSON).
- `kref open [--dry-run] <ref>` — open a resolved PDF at `#page=N` in SumatraPDF, or reveal quarantined/unhandled files in the file manager.
- `kref relink <asset> (<path> | --scan)` — relink a moved or renamed file within its storage root explicitly or by unique SHA-256 scan.
- `kref install-protocol` / `kref uninstall-protocol` — register or remove the windowless `kref-open` per-user `kref:` protocol handler on Windows.

## Documentation

- [`docs/architecture.md`](docs/architecture.md): implemented architecture.
- [`docs/invariants.md`](docs/invariants.md): system invariants and load-bearing rationale.
- [`docs/contracts/`](docs/contracts/README.md): behavioral contracts across seams (`reference-syntax.md`, `resolve-json.md`).
- [`docs/adr/`](docs/adr/README.md): architectural decision records.
- [`docs/plan/`](docs/plan/README.md): roadmap and future milestones (`mvp.md`).
