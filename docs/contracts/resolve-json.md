# `kref resolve`, `kref open --dry-run`, `kref root list`, and `kref list` JSON contract v1

- **Status:** Implemented in `src/registry.rs` and `src/opener.rs`.
- **Scope:** Local CLI output for `kref resolve <ref>`, `kref open --dry-run <ref>`, `kref root list`, and `kref list`.
- **Security boundary:** `location.resolved_path`, `local_path`, and `location.root` are machine-local filesystem details permitted on the local CLI only. A future HTTP or MCP interface must not expose raw filesystem paths without an explicit authorization boundary.

## `kref resolve <ref>` response (`schema_version: 1`)

When resolution succeeds, `kref resolve <ref>` exits with code `0` and writes a JSON object with `schema_version: 1` to stdout:

```json
{
  "schema_version": 1,
  "canonical_reference": "kref:machine-17-ladder@3f2a1c70123456789abcdef0123456789abcdef0#L2-L5",
  "asset_id": "0123456789ABCDEFGHJKMNPQRS",
  "aliases": ["machine-17-ladder"],
  "retired_aliases": ["old-ladder"],
  "deprecated_alias": true,
  "entry_kind": "file",
  "location": {
    "status": "resolved",
    "root": "plc",
    "relative_path": "machine-17/ladder/main.st",
    "resolved_path": "F:\\plc\\machine-17\\ladder\\main.st"
  },
  "verification": {
    "state": "verified",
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
- `canonical_reference`: canonical opaque `kref:` reference. When resolving a folder member on Windows or across Unicode normalization forms, member segments reflect the on-disk filename spelling. When `@<revision>` is present, `canonical_reference` emits the expanded full commit hash.
- `asset_id`: 26-character uppercase Crockford Base32 identifier.
- `aliases`: sorted list of active (`retired = 0`) aliases assigned to this asset.
- `retired_aliases` *(omitted when empty)*: sorted list of retired (`retired = 1`) aliases permanently bound to this asset.
- `deprecated_alias` *(omitted when `false`)*: `true` when the input reference addressed the asset via a retired alias.
- `entry_kind`: `"file"` or `"directory"` for the resolved target (a file member inside a directory asset resolves with `entry_kind: "file"`).
- `location`:
  - `status`: `"resolved"`.
  - `root`: logical storage root name.
  - `relative_path`: slash-separated path relative to `root` (including any resolved member segments).
  - `resolved_path`: canonical machine-local path on disk without Windows `\\?\` extended-length prefixes.
- `verification`:
  - `state`: `"verified"` for files or `"directory"` for directories.
  - `sha256`: 64-character lowercase hex SHA-256 digest (`null` when `entry_kind` is `"directory"`).
  - `size_bytes`: file size in bytes (`null` when `entry_kind` is `"directory"`).
  - `revision` *(omitted when `null`)*: expanded full Git commit hash verified against the enclosing Git repository and working-tree file.
- `policy`:
  - `sensitivity`: `"public"`, `"internal"`, or `"confidential"`.
  - `license`: `"unrestricted"` or `"restricted"`.
  - `quarantine`: boolean (`true` forces file-manager reveal only).
- `fragment`: `null` when no fragment is present, or a tagged object:
  - `{"type": "pdf_page", "page": 142}`
  - `{"type": "lines", "start": 220, "end": 246}`
  - `{"type": "time", "start_ms": 125000, "end_ms": 175000}`
  - `{"type": "image_region", "x": 10, "y": 20, "width": 300, "height": 200}`

## `kref open --dry-run <ref>` response

Prints the validated `LaunchPlan` JSON without spawning a process:

- **SumatraPDF viewer launch (`action: "viewer"`, `handler: "sumatrapdf"`):**
  ```json
  {
    "action": "viewer",
    "handler": "sumatrapdf",
    "program": "C:\\Users\\user\\AppData\\Local\\SumatraPDF\\SumatraPDF.exe",
    "args": ["-page", "142", "F:\\manuals\\okuma\\osp-p300.pdf"]
  }
  ```
- **VS Code viewer launch (`action: "viewer"`, `handler: "vscode"`):**
  ```json
  {
    "action": "viewer",
    "handler": "vscode",
    "program": "C:\\Users\\user\\AppData\\Local\\Programs\\Microsoft VS Code\\Code.exe",
    "args": ["--reuse-window", "--goto", "F:\\plc\\machine-17\\ladder\\main.st:220:1"]
  }
  ```
- **File-manager reveal (`action: "reveal_in_file_manager"`):** emitted when `policy.quarantine` is `true` or when the file type has no dedicated viewer handler and no fragment selector is present:
  ```json
  {
    "action": "reveal_in_file_manager",
    "program": "explorer.exe",
    "args": ["/select,F:\\incoming\\vendor-drop.pdf"],
    "target_path": "F:\\incoming\\vendor-drop.pdf"
  }
  ```

## `kref root list` and `kref list` responses

- `kref root list` outputs a JSON array of `RootSummary` objects (`root`, `local_path`, `exists`).
- `kref list` outputs a JSON array of `AssetSummary` objects (`asset_id`, `canonical_reference`, `aliases`, optional `retired_aliases`, `entry_kind`, `root`, `relative_path`, `sha256`, `size_bytes`, `policy`).
