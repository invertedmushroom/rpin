# Rootpin (`rpin`)

A file exists in one authoritative location. Its contents, metadata, and relationships are reusable from anywhere.

`rpin` (Rootpin) is a small OS-level registry and resolver for durable references to files and fragments of files. It is not tied to any note application:

```text
rpin:okuma-svc#page=142                  a page of a PDF manual
rpin:machine-17-ladder@3f2a1c7#L220-L246 lines of a program at a Git revision
rpin:repair-2026-10-photos/038.jpg       one photo in a job folder
rpin:training-video#t=125,175            a time range in a video
```

A reference can be pasted into Logseq, Obsidian, a README, an issue, or a report. When a user clicks the reference, `rpin` resolves the reference to the file's current location and opens the appropriate program (`SumatraPDF`, `VS Code`, a media player, or the file manager) at the referenced fragment.

## Capabilities

### Identity, Roots & Resolution
- `rpin parse <ref>` — validate and canonicalize an `rpin:` (or `rpin://`) reference.
- `rpin root add <name> <path>` / `rpin root list` — map or inspect local storage roots.
- `rpin add <path> [--alias <alias>] [--sensitivity <level>] [--license <kind>] [--quarantine]` — register a file or folder asset under a configured storage root.
- `rpin alias <asset> <alias>` / `rpin alias retire <alias>` — assign or retire an immutable alias.
- `rpin list` — list registered assets, aliases, verification hashes, and policies as JSON.
- `rpin resolve <ref>` — resolve a reference to its local path, fragment, policy, and verification status (`verified`, `folder_member`, or `directory`, `schema_version: 1` JSON).

### Capture & Opening
- `rpin capture <path> [--alias <alias>] [--folder-member] [--page <N> | --lines <L> | --time <T> | --xywh <R>] [--pin-git | --rev <sha>] [--markdown] [--json] [--copy]` — idempotently register or reuse a standalone file asset (or address an enclosing folder asset with `--folder-member`), emit a canonical reference, Markdown link, or structured JSON, and optionally copy to the clipboard.
- `rpin history [--limit <1..=500>] [--asset <asset>]` — inspect recent durable capture events without monitoring the operating-system clipboard.
- `rpin history copy <event-id>` — copy a saved capture again. A clipboard failure prints the event’s retry command. It works even after the source file moves.
- `rpin open [--dry-run] <ref>` — open a resolved PDF at `#page=N` in `SumatraPDF`, open code/text/PLC files at `#Lx-Ly` in `VS Code`, or reveal quarantined/unhandled files in the file manager.
- `rpin install-protocol` / `rpin uninstall-protocol` — register or remove the windowless `rpin-open` per-user `rpin:` protocol handler on Windows (with foreign-handler ownership protection).
- `rpin install-context-menu` / `rpin uninstall-context-menu` — register or remove per-user Windows Explorer actions for copying references and tracking folders. When copying a file outside registered roots, choose its containing storage folder in the native picker, then confirm a logical name and optional tags. **Track Folder** uses the folder already selected in Explorer.
- [`editors/vscode-rpin/`](editors/vscode-rpin/README.md) — VS Code extension providing `Rootpin: Copy Reference to Selection` and `Rootpin: Copy Git-Pinned Reference to Selection`.
- [`editors/sumatrapdf/`](editors/sumatrapdf/README.md) — `SumatraPDF` `ExternalViewers` integration for capturing the currently viewed PDF page (`--page %p`) with a single shortcut inside the PDF viewer.

### Inspection, Audit & Recovery
- `rpin of <path>` — reverse-lookup an on-disk file or folder to inspect its registered asset ID, aliases, policy, and live verification state (`verified`, `folder_member`, `unhashed`, `hash_mismatch`, or `directory`).
- `rpin audit [--json]` — read-only health check across all roots and assets, distinguishing offline storage roots from missing files and in-place hash mismatches.
- `rpin repair [--dry-run] [--text] [<asset>]` — scan for a moved file by size and SHA-256. Use `rpin repair --dry-run --text` to see what matched and what to do next. The default output is JSON.
- `rpin revalidate [--dry-run] [--json] <asset>` — preview or explicitly accept an updated SHA-256, size, and modification time after an authorized in-place edit (such as saving embedded PDF annotations) while preserving asset ID and aliases.
- `rpin policy <asset> [--admin --reason <text>] ...` — tighten sensitivity, license, or quarantine. Administrative downgrade or unquarantine requires an explicit reason and creates a local audit event.
- `rpin relink <asset> (<path> | --scan)` — relink a moved or renamed file within its storage root explicitly or by unique SHA-256 scan.

### Portable Identities (Cross-Machine Manifests)
- `rpin export [--root <name>] [--out <file>]` — export a metadata-only, versioned `PortableManifest` (`schema_version: 1`) containing logical roots, asset IDs, active and retired aliases, relative paths, SHA-256 hashes, and policies (never local paths or file bytes).
- `rpin import [--dry-run] [--map-root <from>=<to>] <file>` — preview (`--dry-run`) or transactionally import a portable manifest with logical root remapping, on-disk verification and absent-file reporting, monotonic policy merging, and deterministic conflict refusal.

## Development Installation

Build both binaries from the repository:

```powershell
rtk cargo build
```

Register the debug `rpin-open.exe` as the per-user protocol handler and Explorer integration:

```powershell
.\target\debug\rpin.exe install-protocol
.\target\debug\rpin.exe install-context-menu
```

Rebuilds at the same paths need no reinstall. The registry continues to point to:

```text
target\debug\rpin-open.exe
```

When moving development binaries to another directory, unregister with the old binary first:

```powershell
& "E:\packages\cargo\bin\rpin.exe" uninstall-protocol
& "E:\packages\cargo\bin\rpin.exe" uninstall-context-menu
```

Then register with the new binary. Exact executable ownership is intentional: `install-*` and `uninstall-*` refuse to replace a handler that does not point to the current `rpin-open.exe`.

Run the VS Code extension in development mode with:

```powershell
code --extensionDevelopmentPath="$PWD\editors\vscode-rpin"
```

The extension's `rpin.executablePath` setting can point to the absolute development `rpin.exe` path when `rpin` is not on `PATH`.

## Documentation

- [`docs/architecture.md`](docs/architecture.md): implemented architecture.
- [`docs/invariants.md`](docs/invariants.md): system invariants and load-bearing rationale.
- [`docs/contracts/`](docs/contracts/README.md): behavioral contracts across seams (`reference-syntax.md`, `resolve-json.md`).
- [`docs/adr/`](docs/adr/README.md): architectural decision records.
- [`docs/plan/`](docs/plan/README.md): product vision, roadmap, and PDF annotation design note (`product-vision.md`, `product-roadmap.md`, `annot.md`).
