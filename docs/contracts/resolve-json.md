# Local CLI JSON contracts v1 (`resolve`, `open --dry-run`, `capture --json`, `history`, `of`, `audit --json`, `repair`, `revalidate`, `export`, `import`, `root list`, `list`)

- **Status:** Implemented in `src/registry.rs`, `src/audit.rs`, `src/manifest.rs`, and `src/opener.rs`.
- **Scope:** Local CLI output for `rpin resolve <ref>`, `rpin open --dry-run <ref>`, `rpin capture --json ...`, `rpin history [--limit <n>] [--asset <asset>]`, `rpin of <path>`, `rpin audit --json`, `rpin repair [--dry-run] [--text] [<asset>]`, `rpin revalidate [--dry-run] [--json] <asset>`, `rpin export [--root <name>] [--out <file>]`, `rpin import [--dry-run] [--map-root <from>=<to>] <file>`, `rpin root list`, and `rpin list`.
- **Security boundary:** `location.resolved_path`, `local_path`, `resolved_path`, and `location.root` are machine-local filesystem details permitted on the local CLI only. A future HTTP or MCP interface must not expose raw filesystem paths without an explicit authorization boundary.

Registry inspection commands (`list`, `root list`, `history`, `history copy`, `of`, and `audit`) open an existing database read-only. `repair --dry-run` and `revalidate --dry-run` do the same. `resolve`, `open` (including `--dry-run`), and `export` may save the first SHA-256 in an existing database. Commands that edit a registered asset (`alias`, `relink`, `meta`, `policy`, `repair`, and `revalidate`) also require an existing database. A missing database returns `missing_file` (22) with the requested path. A first-time `import --dry-run` previews against an empty in-memory registry and reports any unmapped roots.

A failed SQLite operation or unreadable stored record returns `storage_error` (40). Batch resolution includes the kind, code, and detail for the affected reference. Import stops on an unreadable existing asset during both preview and apply.

## `rpin resolve [--json] <ref>` response (`schema_version: 1`)

When a single reference is resolved (without `--batch`), `rpin resolve <ref>` exits with code `0` and writes a JSON object with `schema_version: 1` to stdout:

```json
{
  "schema_version": 1,
  "canonical_reference": "rpin:machine-17-ladder@3f2a1c70123456789abcdef0123456789abcdef0#L2-L5",
  "asset_id": "0123456789ABCDEFGHJKMNPQRS",
  "aliases": ["machine-17-ladder"],
  "retired_aliases": ["old-ladder"],
  "deprecated_alias": true,
  "entry_kind": "file",
  "mime": "text/plain",
  "location": {
    "status": "resolved",
    "root": "plc",
    "relative_path": "machine-17/ladder/main.st",
    "resolved_path": "F:\\plc\\machine-17\\ladder\\main.st"
  },
  "verification": {
    "state": "git_blob",
    "repository_path": "F:\\plc\\machine-17",
    "sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    "size_bytes": 1048,
    "revision": "3f2a1c70123456789abcdef0123456789abcdef0"
  },
  "policy": {
    "sensitivity": "internal",
    "license": "unrestricted",
    "quarantine": false
  },
  "fragment": {
    "type": "lines",
    "start": 2,
    "end": 5
  }
}
```

### Field semantics

- `schema_version`: integer `1`.
- `canonical_reference`: canonical opaque `rpin:` reference. When resolving a folder member on Windows or across Unicode normalization forms, member segments reflect the on-disk filename spelling. When `@<revision>` is present, `canonical_reference` emits the expanded full commit hash.
- `asset_id`: 26-character uppercase Crockford Base32 identifier.
- `aliases`: sorted list of active (`retired = 0`) aliases assigned to this asset.
- `retired_aliases` *(omitted when empty)*: sorted list of retired (`retired = 1`) aliases permanently bound to this asset.
- `deprecated_alias` *(omitted when `false`)*: `true` when the input reference addressed the asset via a retired alias.
- `entry_kind`: `"file"` or `"directory"` for the resolved target (a file member inside a directory asset resolves with `entry_kind: "file"`).
- `mime`: deterministic IANA media type for the resolved target (`"application/pdf"`, `"image/png"`, `"image/jpeg"`, `"video/mp4"`, `"text/markdown"`, `"text/plain"`, `"application/json"`, `"inode/directory"`, etc.).
- `location`:
  - `status`: `"resolved"`.
  - `root`: logical storage root name.
  - `relative_path`: slash-separated path relative to `root` (including any resolved member segments).
  - `resolved_path`: canonical machine-local path. On Windows, ordinary network shares use `\\server\share\folder\file` in `resolve`, `of`, and launch plans. UNC paths keep their verbatim spelling when the ordinary path reaches 260 UTF-16 code units, contains a component ending in a dot or space, or Windows normalizes it differently. File and policy checks use the canonical filesystem path.
- `verification`:
  - `state`:
    - `"verified"` when the working file matches the recorded fingerprint or the pinned bytes required by a disk-based viewer.
      For a standalone file registered by `add`, the first unpinned resolve records a digest only if the number of bytes hashed matches the registered size, when available. A size change returns `missing_file` (22) and preserves the pending baseline. Use `rpin revalidate <asset>` to accept an intentional edit. Before the first digest, the size check cannot detect same-length edits.
    - `"git_blob"` for pinned text. SHA-256, size, and line bounds describe the committed blob. `repository_path` identifies the local Git repository and `location.resolved_path` identifies the registered working path used for policy.
    - `"folder_member"` when an unpinned folder reference addresses a file. Its digest and size describe the current bytes. A separate registration for the file contributes policy to this reference.
    - `"directory"` when the resolved target is a directory.
  - `sha256`: 64-character lowercase hex SHA-256 digest (`null` when `entry_kind` is `"directory"`).
  - `size_bytes`: file size in bytes (`null` when `entry_kind` is `"directory"`).
  - `revision` *(omitted when `null`)*: expanded commit object ID verified against the enclosing Git repository.
- `policy`:
  - `sensitivity`: `"public"`, `"internal"`, or `"confidential"`.
  - `license`: `"unrestricted"` or `"restricted"`.
  - `quarantine`: boolean. An unpinned link to a quarantined file reveals it in the file manager. A Git-pinned link to that file returns `policy_denied` (31) before Rootpin invokes Git. The same check applies to `capture --pin-git` and `capture --rev`, including capture that requests quarantine.
  - The resolver merges the strictest policies from registrations for the same physical file and its enclosing directories across accessible roots. Identity checks use filesystem metadata. A searchable Unix directory contributes its policy even when directory listing is restricted. If the resolver cannot identify an ancestor of the target, it returns `policy_denied` (31).
- `fragment`: `null` when no fragment is present, or a tagged object:
  - `{"type": "pdf_page", "page": 142}`
  - `{"type": "pdf_annotation", "page": 2, "fingerprint": "<64 lowercase hex characters>"}`
  - `{"type": "lines", "start": 220, "end": 246}`
  - `{"type": "time", "start_ms": 125000, "end_ms": 175000}`
  - `{"type": "image_region", "x": 10, "y": 20, "width": 300, "height": 200}` (accepted only when `rpin` can prove oriented pixel dimensions; malformed, unreadable, WebP, TIFF, and other unprobed formats are rejected)

Disk verification is point-in-time. Another process can replace a working file between planning and the viewer reading it. For pinned text, VS Code reads the specified commit through its read-only Git filesystem.

## `rpin resolve [--json] [--batch] <ref1> <ref2> [...]` batch response (`schema_version: 1`)

When two or more references are passed to `rpin resolve` (or when `--batch` is explicitly passed), `rpin resolve` evaluates every reference in order and emits a `BatchResolveReport` JSON object:

```json
{
  "schema_version": 1,
  "ok": false,
  "summary": {
    "total": 2,
    "resolved": 1,
    "failed": 1
  },
  "results": [
    {
      "status": "ok",
      "input": "rpin:okuma-plc#page=18",
      "schema_version": 1,
      "canonical_reference": "rpin:okuma-plc#page=18",
      "asset_id": "0123456789ABCDEFGHJKMNPQRS",
      "aliases": ["okuma-plc"],
      "entry_kind": "file",
      "mime": "application/pdf",
      "location": {
        "status": "resolved",
        "root": "manuals",
        "relative_path": "okuma/PLC.pdf",
        "resolved_path": "F:\\manuals\\okuma\\PLC.pdf"
      },
      "verification": {
        "state": "verified",
        "sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        "size_bytes": 590099
      },
      "policy": {
        "sensitivity": "internal",
        "license": "unrestricted",
        "quarantine": false
      },
      "fragment": {
        "type": "pdf_page",
        "page": 18
      }
    },
    {
      "status": "error",
      "input": "rpin:unknown-manual",
      "error": {
        "kind": "unknown_asset",
        "code": 20,
        "detail": "unknown asset alias 'unknown-manual'"
      }
    }
  ]
}
```

- When all entries succeed (`ok: true`), `rpin resolve` exits with `0`.
- When any entry fails (`ok: false`), `rpin resolve` still writes the full `BatchResolveReport` JSON to stdout and exits with the first failed entry's error code.

## `rpin open --dry-run <ref>` response

Prints the validated `LaunchPlan` JSON without spawning a process:

- **PDF viewer launch (`action: "viewer"`, `handler: "sumatrapdf"`, `"zathura"`, `"okular"` or `"evince"`):**
  ```json
  {
    "action": "viewer",
    "handler": "sumatrapdf",
    "program": "C:\\Users\\user\\AppData\\Local\\SumatraPDF\\SumatraPDF.exe",
    "args": ["-page", "142", "F:\\manuals\\okuma\\osp-p300.pdf"]
  }
  ```
  A PDF opens in the first viewer found, in this order: a viewer configured through `RPIN_SUMATRAPDF`, `RPIN_ZATHURA`, `RPIN_OKULAR` or `RPIN_EVINCE`, an installed SumatraPDF, and on Linux `zathura`, `okular` or `evince` from `PATH`. A configured path that does not exist returns `handler_unavailable` (30). The `handler` and the page argument follow the viewer:

  | `handler` | `args` for `#page=142` |
  | --- | --- |
  | `sumatrapdf` | `["-page", "142", "<path>"]` |
  | `zathura` | `["--page=142", "<path>"]` |
  | `okular` | `["--page", "142", "<path>"]` |
  | `evince` | `["--page-index=142", "<path>"]` |

  Each viewer receives the 1-based physical page that resolution validated. Without a fragment, `args` is the path alone. When no viewer is found, a PDF link without a fragment reveals the file in the file manager, and a `#page=` link returns `handler_unavailable` (30) naming the viewers for the platform. An `#annot=` link selects its mark in the Rootpin-enabled SumatraPDF build (`-rpin-annotation`). When that build is absent, the link opens the page that holds the mark in the PDF viewer chosen above, with the same `args` as a `#page=` link. Resolution has already matched exactly one mark on that page, so the page shown is the verified one. A configured `RPIN_SUMATRAPDF_ANNOTATIONS` path that does not exist returns `handler_unavailable` (30).
- **VS Code viewer launch (`action: "viewer"`, `handler: "vscode"`):**
  ```json
  {
    "action": "viewer",
    "handler": "vscode",
    "program": "C:\\Users\\user\\AppData\\Local\\Programs\\Microsoft VS Code\\Code.exe",
    "args": ["--reuse-window", "--goto", "F:\\plc\\machine-17\\ladder\\main.st:220:1"]
  }
  ```
- **mpv video/audio viewer launch (`action: "viewer"`, `handler: "mpv"`):**
  - Bounded interval (`#t=02:14,02:28` -> `["--start=134", "--end=148", "<path>"]`), or single timestamp (`#t=134.5` -> `["--start=134.5", "--pause", "<path>"]`):
  ```json
  {
    "action": "viewer",
    "handler": "mpv",
    "program": "C:\\Program Files\\mpv\\mpv.exe",
    "args": ["--start=134", "--end=148", "F:\\media\\atc-troubleshoot.mp4"]
  }
  ```
- **Configured image-region viewer launch (`action: "viewer"`, `handler: "image_viewer"`, via `RPIN_IMAGE_VIEWER`):**
  ```json
  {
    "action": "viewer",
    "handler": "image_viewer",
    "program": "C:\\Tools\\image-viewer.exe",
    "args": ["--xywh=100,100,300,200", "F:\\media\\schematic.png"]
  }
  ```
- **File-manager reveal (`action: "reveal_in_file_manager"`):** emitted when `policy.quarantine` is `true` or when the file type has no dedicated viewer handler and no fragment selector is present:
  ```json
  {
    "action": "reveal_in_file_manager",
    "target_path": "F:\\incoming\\vendor-drop.pdf"
  }
  ```
  The default Windows plan passes `target_path` to the shell's item-selection API. Process-based plans also include `program` and `args`. A configured `RPIN_FILE_MANAGER` receives `--reveal` and the full path as separate arguments.

## `rpin root list` and `rpin list` responses

- `rpin root list` outputs a JSON array of `RootSummary` objects (`root`, `local_path`, `exists`).
- `rpin list` outputs a JSON array of `AssetSummary` objects (`asset_id`, `canonical_reference`, `aliases`, optional `retired_aliases`, `entry_kind`, `root`, `relative_path`, `sha256`, `size_bytes`, `policy`).

## `rpin capture --json` response (`schema_version: 1`)

When `--json` is passed to `rpin capture`, stdout receives a `CaptureOutcome` object (`schema_version: 1`). If `--copy` is also passed, the requested text (`canonical_reference` or `markdown_link` when `--markdown` is set) is copied to the system clipboard before printing the JSON:

```json
{
  "schema_version": 1,
  "canonical_reference": "rpin:okuma-svc#page=142",
  "markdown_link": "[osp-p300.pdf](rpin:okuma-svc#page=142)",
  "asset_id": "0123456789ABCDEFGHJKMNPQRS",
  "entry_kind": "file",
  "root": "manuals",
  "relative_path": "okuma/osp-p300.pdf",
  "fragment": {
    "type": "pdf_page",
    "page": 142
  },
  "created": true
}
```

- `revision` *(omitted when absent)*: full commit ID of a Git-pinned capture.
- `created`: `true` when `capture` registered a new asset entry, `false` when it reused an existing file or enclosing directory asset.
- Across overlapping roots, standalone capture and `add` reuse the exact registration under its original root. New assets use the deepest containing root, with ties settled by root name in alphabetical order. Capture reports the owning root and the target path relative to it, including for Git pins and folder members.
- `members` *(omitted when empty)*: relative member segments when `--folder-member` is explicitly passed to `rpin capture` to address the target path inside an enclosing registered directory asset. By default (without `--folder-member`), capturing an individual file always registers or reuses a standalone file asset (`entry_kind: "file"`, `members: []`) with its own durable asset ID and recorded SHA-256 fingerprint, even when an enclosing folder asset exists.
- Standalone file capture hashes the file once before `BEGIN IMMEDIATE`, then rechecks `(size_bytes, modified)` inside the write transaction. An unpinned capture must match the recorded baseline. Both ordinary and Git-pinned captures establish a missing baseline from the exact working-file bytes and preserve an existing one. Ordinary `add` hashes lazily.
- For Git-pinned capture of a supported text or code file, LF and CRLF match at the same line boundary. All other bytes and the presence of a final newline must agree with the requested commit. This applies to NUL-free UTF-8 and to NUL-free legacy encodings when the checkout explicitly sets Git's `text` attribute. Files marked `-text` and files opened by disk-based handlers require an exact byte match. Pinned text resolution reports the committed SHA-256, size and line bounds.
- When establishing the first digest, capture and export apply the same registered-size check as resolve. A rejected capture leaves the registration, history, and clipboard intact.
- Every capture through `Application::capture` commits registration, aliases, metadata, fingerprint acceptance, and one `capture_history` event in a single transaction. A failed validation or history insert rolls back those writes. The optional clipboard write follows the commit.
- A clipboard failure after commit leaves stdout empty and exits with `handler_unavailable` (30). The error identifies the saved reference and prints a history-copy command with the absolute registry path, quoted for PowerShell on Windows or a POSIX shell on Unix. The command can be run from another directory.
- External adapters that perform clipboard delivery themselves (such as the VS Code extension) pass `--copied-form uri|markdown` without `--copy` so `capture_history` records `copy_requested: true` and the intended `copied_form` for `rpin history copy <event-id>` replay.
- With `--confirm-changes`, capture offers the windowless handler's confirmation for an unpinned fingerprint mismatch on Windows or in a Linux graphical session with KDialog. An accepted retry returns the usual capture result. Cancel exits successfully, writes JSON `null` with `--json`, and leaves history and clipboard untouched. A mismatch returns its usual typed error when dialogs are disabled. A failed Linux prompt reports `handler_unavailable` (30).
- For a saved annotation, `markdown_link` includes the document label, physical page, and verified markup type, for example `[lm317.pdf · p. 2 · Square](rpin:…#annot=…)`. Clipboard copy and history use that same string. Existing history entries keep the label captured at the time.
- The CLI and `Application::capture` reject simultaneous local and adapter clipboard requests before registration or history changes.
- Windows capture matches the path used to reach the file. If both a drive path and a UNC path to the same file are tracked under different logical roots, captures through those paths can produce separate references.
- On Windows and in a Linux graphical session with KDialog, interactive `rpin-open capture` offers a folder picker for an existing file outside all registered roots. It starts in the file’s parent. Windows accepts UNC paths such as `\\server\share` and Linux accepts local filesystem paths. The chosen directory must contain the file after canonicalization. Windows and the optional Linux Qt helper collect the logical root name and optional tags in one form. Linux uses two KDialog prompts when the helper is absent. Canceling any prompt leaves roots, assets, history, and clipboard untouched. Confirming registers the root before retrying the original capture once. The confirmed root remains registered if that capture later fails. Terminal capture reports the unmapped root for explicit registration. The adapters share `TrackRootRequest` validation.

## `rpin history [--limit <1..=500>] [--asset <asset>] [--json]` response (`schema_version: 1` entries)

Returns an array ordered newest first:

```json
[
  {
    "schema_version": 1,
    "event_id": 3,
    "created_at": 1795110000,
    "asset_id": "0123456789ABCDEFGHJKMNPQRS",
    "canonical_reference": "rpin:okuma-svc#page=142",
    "markdown_link": "[osp-p300.pdf](rpin:okuma-svc#page=142)",
    "root": "manuals",
    "relative_path": "okuma/osp-p300.pdf",
    "fragment": {
      "type": "pdf_page",
      "page": 142
    },
    "source": "vscode",
    "copy_requested": true,
    "copied_form": "markdown",
    "asset_created": false
  }
]
```

- `--limit` defaults to `50`.
- `--asset` accepts an asset alias or immutable asset ID.
- `copied_form` is `"uri"` or `"markdown"` only when copying was requested. It records intent, not proof that the operating-system clipboard still contains the value.
- `rpin history copy <event-id>` reads the specified event from the same registry and copies its stored Markdown if the original copy requested Markdown, otherwise its stored URI. It exits silently on success. It neither resolves the file nor appends a history event.
- `source` identifies the adapter (`cli`, `windowless`, `vscode`, `sumatrapdf`, `explorer`, `tui`, or `desktop`).

## `rpin of <path>` reverse-lookup response (`schema_version: 1`)

`of` searches every containing root. An exact registration takes priority. Otherwise it uses the closest enclosing registered directory, measured by the number of path segments from that directory to the target. Explicit `capture --folder-member` uses the same directory rule. Competing exact IDs, or equally close directory IDs when choosing a folder, produce `ambiguous_asset` (24) with the conflicting IDs and the target path under each root. Explicit links to those IDs or their aliases continue to resolve individually.

The `policy` field uses the same effective sensitivity, license, and quarantine as `resolve` for the path, including restrictions inherited from enclosing folders and other registrations of the same physical file. `list` and `audit` report the policy stored on each registration.

Inspects an existing on-disk path and returns its registered asset identity, aliases, policy, and non-mutating verification status (`verified`, `folder_member`, `unhashed`, `hash_mismatch`, or `directory`), or exits with `unknown_asset` (`20`) if the path is not registered directly or inside a registered directory asset:

```json
{
  "schema_version": 1,
  "match_kind": "exact_asset",
  "canonical_reference": "rpin:okuma-svc",
  "asset_id": "0123456789ABCDEFGHJKMNPQRS",
  "aliases": ["okuma-svc"],
  "entry_kind": "file",
  "root": "manuals",
  "relative_path": "okuma/osp-p300.pdf",
  "resolved_path": "F:\\manuals\\okuma\\osp-p300.pdf",
  "verification": {
    "status": "verified",
    "recorded_sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    "current_sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    "size_bytes": 1048
  },
  "policy": {
    "sensitivity": "internal",
    "license": "unrestricted",
    "quarantine": false
  }
}
```

## `rpin audit --json` response (`schema_version: 1`)

Read-only diagnostic across all roots and registered assets. Never modifies the SQLite registry or files on disk, and distinguishes an unmounted/missing storage root (`status: "offline_root"`) from a deleted/moved file (`status: "missing_file"`) or an in-place edited file (`status: "hash_mismatch"`):

```json
{
  "schema_version": 1,
  "healthy": false,
  "summary": {
    "total_roots": 2,
    "offline_roots": 1,
    "total_assets": 3,
    "ok_assets": 1,
    "offline_root_assets": 1,
    "missing_file_assets": 1,
    "hash_mismatch_assets": 0,
    "permission_denied_assets": 0,
    "unreadable_assets": 0
  },
  "roots": [
    {
      "root": "archive",
      "local_path": "Z:\\archive",
      "status": "offline"
    },
    {
      "root": "manuals",
      "local_path": "F:\\manuals",
      "status": "online"
    }
  ],
  "assets": [
    {
      "asset_id": "0123456789ABCDEFGHJKMNPQRS",
      "canonical_reference": "rpin:okuma-svc",
      "entry_kind": "file",
      "root": "manuals",
      "relative_path": "okuma/osp-p300.pdf",
      "status": "missing_file",
      "recorded_sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
      "detail": "unable to inspect 'F:\\manuals\\okuma\\osp-p300.pdf': The system cannot find the file specified. (os error 2)",
      "policy": {
        "sensitivity": "internal",
        "license": "unrestricted",
        "quarantine": false
      }
    }
  ]
}
```

If a file is locked or a read fails, its entry reports `unreadable` with the path and OS error in `detail`. Access permission errors report `permission_denied`. Both count toward an unhealthy report, omit `current_sha256`, and allow audit to finish checking other assets. Registry query errors still fail the command.

## `rpin repair [--dry-run] [<asset>]` response (`schema_version: 1`)

Scans online roots for relocation candidates matching each missing file's recorded `(size_bytes, sha256)`:

- With `--dry-run`, reports `outcome: "unique_candidate_found"`, `"ambiguous_candidates"`, `"shared_candidate"`, `"no_candidates"`, `"offline_root"`, `"hash_mismatch_needs_revalidate"`, `"unhashed_cannot_scan"`, or `"ok"`. The root-relative `candidates` are available to this asset. Matching locations owned by other assets appear in the optional `registered_matches` map, keyed by root-relative path with an `rpin:<asset_id>` value. If all matches belong to other assets, the outcome is `no_candidates`.
- Without `--dry-run`, preflights every selected asset and applies all unique SHA-256 relocations in one transaction (`outcome: "repaired"`, `repaired_relative_path: "<new/relative/path>"`). If any target has multiple identical SHA-256 candidates, if a scan cannot inspect a reachable entry, or if a candidate escapes its root, the command changes no registry locations and exits with the applicable typed error.
- Repair retains a directory handle from the uniqueness scan through the write transaction. A remapped logical root or a replacement directory at the same path aborts the relocation. Candidate containment, hash, and metadata checks are point-in-time. Another process can replace a candidate after verification and before a later resolver or viewer reads it.
- If multiple missing assets have the same sole candidate in a batch, preview marks each one `shared_candidate`. Applying the batch exits with `ambiguous_relocation` (23). The operator can run `rpin repair <asset>` to select the intended owner. Both repair and `relink --scan` recheck location ownership within the write transaction. A newly claimed destination aborts the transaction.
- Explicit `rpin relink <asset> <path>` checks every storage root containing the path. A path registered to another asset returns `ambiguous_relocation` (23) and names the owner. Relinking an asset to the path it already owns keeps its current root.

The default output is JSON. `--text` renders the same outcomes and root-relative candidates as a readable preview or result. An ambiguous apply exits with `ambiguous_relocation` (23), lists the matches, and directs the caller to explicit `relink`. An interrupted candidate scan fails in both preview and apply. Its error identifies the asset, root, and underlying failure and explains why repair cannot establish uniqueness. Failures go to stderr with empty stdout.

## `rpin revalidate [--dry-run] [--json] <asset>` response (`schema_version: 1`)

Previews (`--dry-run`) or explicitly accepts (`--json`) an updated on-disk SHA-256 fingerprint and byte size for an in-place modified file asset while preserving its `asset_id` and aliases:

```json
{
  "schema_version": 1,
  "dry_run": true,
  "changed": true,
  "canonical_reference": "rpin:okuma-svc",
  "asset_id": "0123456789ABCDEFGHJKMNPQRS",
  "root": "manuals",
  "relative_path": "okuma/osp-p300.pdf",
  "previous_sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
  "new_sha256": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
  "previous_size_bytes": 1048,
  "new_size_bytes": 1112
}
```

- When `--dry-run` is set, no SQLite rows are modified.
- When neither `--dry-run` nor `--json` is passed, `rpin revalidate <asset>` updates the recorded fingerprint and prints `rpin:<asset_id>`.

## `rpin policy <asset> [--sensitivity <level>] [--license <kind>] [--quarantine | --unquarantine] [--admin --reason <text>] [--json]` response (`schema_version: 1`)

Normal policy updates monotonically tighten sensitivity (`public` -> `internal` -> `confidential`), license (`unrestricted` -> `restricted`), or quarantine status. Requested sensitivity/license downgrades and `--unquarantine` fail with `policy_denied` (`31`).

An intentional downgrade or unquarantine requires both `--admin` and a non-empty `--reason`. These flags provide explicit operator intent and an audit record; they are not an authentication or authorization boundary for the local CLI. Every change made by `rpin policy` is recorded in the machine-local `policy_events` table with the previous and new policy, override flag, reason, and timestamp:

```json
{
  "schema_version": 1,
  "changed": true,
  "canonical_reference": "rpin:vendor-pdf",
  "asset_id": "0123456789ABCDEFGHJKMNPQRS",
  "previous_policy": {
    "sensitivity": "internal",
    "license": "unrestricted",
    "quarantine": false
  },
  "policy": {
    "sensitivity": "confidential",
    "license": "restricted",
    "quarantine": true
  }
}
```

- When `--json` is omitted, `rpin policy` updates the asset policy and prints `rpin:<asset_id>`.
- Administrative JSON responses additionally include `admin_override: true` and `reason`.
- Re-add and capture operations always merge policy restrictively and cannot use the administrative override.

## `rpin meta <asset> [--title <text> | --clear-title] [--notes <text> | --clear-notes] [--tag <tag>]... [--untag <tag>]... [--json]` response (`schema_version: 1`)

Curates optional typed descriptive metadata (`title`, `notes`, and normalized lowercase `tags` in `asset_tags`) on a registered asset without touching the source file on disk. Descriptive fields (`title`, `notes`, `tags`, `captured_at`) are also emitted when present on `rpin resolve`, `rpin list`, `rpin of`, `rpin capture --json`, and `rpin export`:

```json
{
  "schema_version": 1,
  "changed": true,
  "canonical_reference": "rpin:okuma-svc",
  "asset_id": "0123456789ABCDEFGHJKMNPQRS",
  "title": "Okuma OSP-P300 Maintenance Manual",
  "notes": "Scanned from Machine #17 electrical cabinet binder",
  "tags": ["manual", "okuma", "spindle"],
  "captured_at": 1793851200
}
```

- `title` must be a non-empty single-line string without control characters; when present on a standalone file asset, `rpin capture --markdown` uses `[<title>](rpin:...)` as the Markdown link label.
- `tags` are normalized to lowercase ASCII (`a-z`, `0-9`, `-`, `_`, `.`, `/`) and accept comma- or semicolon-separated lists (`--tag "okuma,spindle"` or `--tag "cnc;manual"`).
- `meta` edits only the requested fields. Concurrent edits to different fields are preserved. The returned metadata and `changed` flag describe that command's transaction.
- `rpin root add <name> <path>` registers a folder and merges any `--tag` values into its defaults for future assets. Reusing a name requires the same physical directory. A different folder or an unavailable previous location returns `policy_denied` (31) and preserves the mapping and tags. Pass `--allow-remap` to redirect existing references to a new directory and retain the root's default tags.
- On Windows, `root add`, its remap diagnostic, and `root list` display an ordinary `\\server\share` path when that spelling is equivalent. The registry keeps the canonical path. Long paths and names that require verbatim spelling retain the `\\?\UNC\` prefix in output.
- When registering a `.md` / `.markdown` file, `rpin` performs a read-only check of the top YAML frontmatter block (`---\ntitle: ...\ntags: [...]\n---`) to populate initial `title` and `tags`.
- `rpin list [--root <name>] [--tag <tag>]... [--query <text>]` filters the asset list by root, required tags, and case-insensitive substring across `asset_id`, `aliases`, `relative_path`, `title`, `notes`, and `tags`.

## `rpin export [--root <name>] [--out <file>]` response (`schema_version: 1`)

Exports a metadata-only `PortableManifest` containing logical root names, immutable asset IDs, active and retired aliases, root-relative paths, SHA-256 verification hashes, and policy metadata. No machine-local absolute paths or file bytes are exported.

- Any registered `file` asset whose lazy SHA-256 has not yet been computed is verified on disk, hashed, and persisted into SQLite during `rpin export` so every exported `file` entry carries a cryptographic fingerprint (`sha256` and `size_bytes`).
- When `--out <file>` is supplied, the output file is created exclusively (`create_new(true)` after checking `symlink_metadata`); if `<file>` already exists as a file, directory, or symlink, `rpin export` fails closed with `policy_denied` (`31`) without modifying the existing target.

```json
{
  "schema_version": 1,
  "roots": ["manuals", "plc"],
  "assets": [
    {
      "asset_id": "0123456789ABCDEFGHJKMNPQRS",
      "entry_kind": "file",
      "root": "manuals",
      "relative_path": "okuma/osp-p300.pdf",
      "aliases": ["okuma-svc"],
      "retired_aliases": ["old-okuma"],
      "sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
      "size_bytes": 1048,
      "policy": {
        "sensitivity": "internal",
        "license": "unrestricted",
        "quarantine": false
      }
    }
  ]
}
```

## `rpin import [--dry-run] [--map-root <from>=<to>] <file>` response (`schema_version: 1`)

Validates and previews (`--dry-run`) or transactionally imports a `PortableManifest` into the local registry, supporting logical root remapping (`--map-root <from>=<to>`), canonicalization of valid lowercase Crockford asset IDs, on-disk presence and SHA-256 checks, monotonic policy merging, and deterministic conflict reporting. When an unhashed existing file adopts an incoming verified hash, the incoming hash and size are stored together. Policy and metadata writes use the authoritative values inside the transaction; an import cannot overwrite a concurrent tightening:

```json
{
  "schema_version": 1,
  "dry_run": false,
  "ready": true,
  "unmapped_roots": [],
  "summary": {
    "total_entries": 3,
    "created": 3,
    "merged": 0,
    "unchanged": 0,
    "conflicts": 0,
    "verified_targets": 1,
    "directory_present_targets": 1,
    "present_unverified_targets": 0,
    "missing_targets": 1,
    "offline_root_targets": 0,
    "unmapped_root_targets": 0,
    "hash_mismatch_targets": 0
  },
  "conflicts": [],
  "entries": [
    {
      "asset_id": "0123456789ABCDEFGHJKMNPQRS",
      "canonical_reference": "rpin:okuma-svc",
      "entry_kind": "file",
      "source_root": "manuals",
      "effective_root": "cnc-manuals",
      "relative_path": "okuma/osp-p300.pdf",
      "action": "create",
      "target_status": "verified"
    }
  ]
}
```

- Every `entry_kind: "file"` entry in an imported manifest must include a 64-character lowercase hex `sha256` and `size_bytes`; unhashed file entries are rejected with `invalid_reference` (`10`) so an imported asset identity can never bind to unverified local file contents on first resolution.
- `summary.verified_targets` counts only `file` entries whose on-disk bytes matched their manifest `sha256`; existing directory assets are counted separately in `summary.directory_present_targets`.
- `entries[].action`: `"create"`, `"merge"`, `"unchanged"`, or `"conflict"`.
- `entries[].target_status`: `"verified"`, `"directory_present"`, `"present_unverified"`, `"missing_file"`, `"offline_root"`, `"unmapped_root"`, or `"hash_mismatch"`.
- `conflicts[].kind`: `"asset_id_conflict"`, `"location_conflict"`, `"alias_conflict"`, or `"content_mismatch"`.
- In `--dry-run` mode, exits `0` with `ready: false` when `conflicts` or `unmapped_roots` are non-empty so callers can inspect all issues at once. Without `--dry-run`, any conflict aborts with `invalid_reference` (`10`) and any unmapped root aborts with `unmapped_root` (`21`) without modifying SQLite.
