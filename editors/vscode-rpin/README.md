# Rootpin (`rpin`) for VS Code

Thin VS Code wrapper around the `rpin` CLI for capturing durable line-range references:

- **Rootpin: Copy Reference to Selection** (`rpin.copySelectionReference`) — invokes `rpin capture <file> --lines <start>-<end> --json` and copies the Markdown link or canonical `rpin:` URI to the clipboard.
- **Rootpin: Copy Git-Pinned Reference to Selection** (`rpin.copySelectionPinnedReference`) — invokes `rpin capture <file> --lines <start>-<end> --pin-git --json`, verifying that the working-tree file matches `HEAD` before emitting an immutable `@<commit>` reference.

## Behavior & Guarantees

- If clipboard delivery fails after capture, **Retry Copy** copies the saved selection reference again without creating another history entry.
- **Saved-buffer requirement:** Both capture commands require the active editor buffer to be saved (`!editor.document.isDirty`). Because `rpin capture` reads the saved file on disk to validate `#Lx-Ly` line bounds and compute SHA-256 fingerprints, blocking capture on dirty buffers prevents line-number drift between the editor view and the file on disk.
- **Reopening `#Lx-Ly` ranges:** When opening a `#Lx-Ly` reference, `rpin` validates that the full `[start, end]` line range exists on disk and launches VS Code with `--reuse-window --goto <path>:<start>:1`, which navigates the cursor to the start line (`<start>`) of the referenced range.

## Local Development / Installation

Symlink or copy `editors/vscode-rpin` into `~/.vscode/extensions/rootpin.vscode-rpin-0.1.0` (or launch VS Code with `code --extensionDevelopmentPath="<repo>/editors/vscode-rpin"`), and ensure `rpin` is on your `PATH` or configured via `rpin.executablePath`.
