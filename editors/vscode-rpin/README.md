# Rootpin (`rpin`) for VS Code

Thin VS Code wrapper around the `rpin` CLI for capturing durable line-range references:

- **Rootpin: Copy Reference to Selection** (`rpin.copySelectionReference`) — invokes `rpin capture <file> --lines <start>-<end> --json` and copies the Markdown link or canonical `rpin:` URI to the clipboard.
- **Rootpin: Copy Git-Pinned Reference to Selection** (`rpin.copySelectionPinnedReference`) — invokes `rpin capture <file> --lines <start>-<end> --pin-git --json`, verifying that the working-tree file matches `HEAD` before emitting an immutable `@<commit>` reference.

A saved Windows text file can use CRLF when the commit uses LF. The pinned link opens the selected lines from that commit. Edits to the text, trailing spaces, or the final newline require a matching commit before you can pin the selection.

## Behavior & Guarantees

- On Windows, copying a selection from a saved file whose fingerprint changed opens **Accept and retry**. Accepting copies the original selection. Cancel dismisses the request and preserves the clipboard. Git-pinned capture still verifies the selection against the commit.
- If clipboard delivery fails after capture, **Retry Copy** copies the saved selection reference again without creating another history entry.
- **Saved-buffer requirement:** Both capture commands require the active editor buffer to be saved (`!editor.document.isDirty`). Because `rpin capture` reads the saved file on disk to validate `#Lx-Ly` line bounds and compute SHA-256 fingerprints, blocking capture on dirty buffers prevents line-number drift between the editor view and the file on disk.
- Unpinned line links navigate to the start line in the working file. A Git-pinned text link opens a read-only tab from VS Code's built-in Git extension in the repository window. Rootpin selects the referenced lines in the committed text, including after the working copy changes. The registered file must still exist so Rootpin can check its current location and policy.

## Local Development / Installation

Symlink or copy `editors/vscode-rpin` into `~/.vscode/extensions/rootpin.vscode-rpin-0.1.0` (or launch VS Code with `code --extensionDevelopmentPath="<repo>/editors/vscode-rpin"`), and ensure `rpin` is on your `PATH` or configured via `rpin.executablePath`.
