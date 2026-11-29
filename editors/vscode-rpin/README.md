# Rootpin (`rpin`) for VS Code

Thin VS Code wrapper around the `rpin` CLI for capturing durable line-range references:

- **Rootpin: Copy Reference to Selection** (`rpin.copySelectionReference`) — invokes `rpin capture <file> --lines <start>-<end> --json` and copies the Markdown link or canonical `rpin:` URI to the clipboard.
- **Rootpin: Copy Git-Pinned Reference to Selection** (`rpin.copySelectionPinnedReference`) — invokes `rpin capture <file> --lines <start>-<end> --pin-git --json`, verifying that the working-tree file matches `HEAD` before emitting an immutable `@<commit>` reference.

A saved Windows text file can use CRLF when the commit uses LF. The pinned link opens the selected lines from that commit. Edits to the text, trailing spaces, or the final newline require a matching commit before you can pin the selection.

## Try the extension

Install `rpin` using the [Rootpin quick start](../../README.md#quick-start). From the Rootpin checkout, open a VS Code Extension Development Host on Linux or Windows:

```sh
code --extensionDevelopmentPath="$PWD/editors/vscode-rpin"
```

1. In the development window, open a saved text file inside a folder you have registered with `rpin root add`.
2. Select some lines and run **Rootpin: Copy Reference to Selection** from the Command Palette.
3. Paste the result into a note. It contains a `#L` link to the selected lines. To pin the link to a Git commit, use **Rootpin: Copy Git-Pinned Reference to Selection** on a saved file that matches `HEAD`.

If VS Code cannot find `rpin`, set **Rootpin › Executable Path** (`rpin.executablePath`) in VS Code User Settings to the full path to the CLI. On Linux, run `command -v rpin` in the terminal to find it. The Linux quick start installs it in `~/.local/bin/rpin`.

For regular use, you can copy or symlink this directory into `~/.vscode/extensions/rootpin.vscode-rpin-0.1.0` and restart VS Code.

## Open a Rootpin link from VS Code

Open a saved Markdown file in VS Code's **Text Editor** and Ctrl-click the `rpin:` URI inside an inline Markdown link. The extension passes the reference to `rpin open`, which verifies it and selects the viewer. The executable comes from your VS Code User Settings or `PATH`.

When using VS Code's visual **Markdown Editor** or **Markdown Preview**, run `rpin open` in the integrated terminal. For example, on Linux:

```sh
rpin open 'rpin:manual#page=1'
```

## Behavior & Guarantees

- On Windows, copying a selection from a saved file whose fingerprint changed opens **Accept and retry**. Accepting copies the original selection. Cancel dismisses the request and preserves the clipboard. Git-pinned capture still verifies the selection against the commit.
- If clipboard delivery fails after capture, **Retry Copy** copies the saved selection reference again without creating another history entry.
- **Saved-buffer requirement:** Both capture commands require the active editor buffer to be saved (`!editor.document.isDirty`). Because `rpin capture` reads the saved file on disk to validate `#Lx-Ly` line bounds and compute SHA-256 fingerprints, blocking capture on dirty buffers prevents line-number drift between the editor view and the file on disk.
- Unpinned line links navigate to the start line in the working file. A Git-pinned text link opens a read-only tab from VS Code's built-in Git extension in the repository window. Rootpin selects the referenced lines in the committed text, including after the working copy changes. The registered file must still exist so Rootpin can check its current location and policy.
