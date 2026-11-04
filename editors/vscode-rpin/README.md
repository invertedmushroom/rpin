# Rootpin (`rpin`) for VS Code

Thin VS Code wrapper around the `rpin` CLI for capturing durable line-range references:

- **Rootpin: Copy Reference to Selection** (`rpin.copySelectionReference`) — invokes `rpin capture <file> --lines <start>-<end> --json` and copies the Markdown link or canonical `rpin:` URI to the clipboard.
- **Rootpin: Copy Git-Pinned Reference to Selection** (`rpin.copySelectionPinnedReference`) — invokes `rpin capture <file> --lines <start>-<end> --pin-git --json`, verifying that the working-tree file matches `HEAD` before emitting an immutable `@<commit>` reference.

## Local Development / Installation

Symlink or copy `editors/vscode-rpin` into `~/.vscode/extensions/rootpin.vscode-rpin-0.1.0` (or launch VS Code with `code --extensionDevelopmentPath="<repo>/editors/vscode-rpin"`), and ensure `rpin` is on your `PATH` or configured via `rpin.executablePath`.
