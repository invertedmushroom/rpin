"use strict";

const { execFile } = require("node:child_process");
const vscode = require("vscode");

const openReferenceCommand = "rpin.openReference";

function provideReferenceLinks(document) {
  const links = [];
  for (const match of document.getText().matchAll(/(?<=\]\()rpin:[^\s()<>]+(?=\))/gi)) {
    const reference = match[0];
    const range = new vscode.Range(
      document.positionAt(match.index),
      document.positionAt(match.index + reference.length)
    );
    const target = vscode.Uri.from({
      scheme: "command",
      path: openReferenceCommand,
      // The command opener decodes the query before parsing its arguments.
      query: encodeURIComponent(JSON.stringify([reference])),
    });
    const link = new vscode.DocumentLink(range, target);
    link.tooltip = "Open with Rootpin";
    links.push(link);
  }
  return links;
}

function openReference(reference) {
  if (typeof reference !== "string" || !/^rpin:/i.test(reference)) return;
  // A linked document can supply the reference. The user chooses the executable.
  const setting = vscode.workspace.getConfiguration("rpin").inspect("executablePath");
  const executable = setting?.globalValue ?? setting?.defaultValue ?? "rpin";
  execFile(executable, ["open", reference], { windowsHide: true }, (error, _stdout, stderr) => {
    if (error) {
      const detail = (stderr || error.message).trim();
      vscode.window.showErrorMessage(`Rootpin open failed: ${detail}`);
    }
  });
}

/**
 * Compute 1-based inclusive line range for the active selection.
 * If the selection ends at column 0 of a line after the start line,
 * exclude that trailing unselected line.
 *
 * @param {vscode.Selection} selection
 * @returns {string}
 */
function selectionLineRange(selection) {
  const startLine = selection.start.line + 1;
  let endLine = selection.end.line + 1;
  if (endLine > startLine && selection.end.character === 0) {
    endLine -= 1;
  }
  return startLine === endLine ? `${startLine}` : `${startLine}-${endLine}`;
}

/**
 * Build the argument array for `rpin capture`, recording the extension's
 * intended clipboard format in capture history while leaving clipboard delivery
 * to VS Code.
 *
 * @param {string} filePath
 * @param {string} lineRange
 * @param {{ pinGit: boolean, copyAsMarkdown: boolean }} options
 * @returns {string[]}
 */
function buildCaptureArgs(filePath, lineRange, { pinGit, copyAsMarkdown }) {
  const args = [
    "capture",
    filePath,
    "--lines",
    lineRange,
    "--json",
    "--copied-form",
    copyAsMarkdown ? "markdown" : "uri",
  ];
  if (pinGit) {
    args.push("--pin-git");
  } else if (process.platform === "win32") {
    args.push("--confirm-changes");
  }
  return args;
}

/**
 * Invoke `rpin capture` using a direct argument array (`execFile`, never a shell string).
 *
 * @param {boolean} pinGit
 */
async function captureActiveSelection(pinGit) {
  const editor = vscode.window.activeTextEditor;
  if (!editor || editor.document.uri.scheme !== "file" || editor.document.isUntitled) {
    vscode.window.showWarningMessage("Rootpin: Open a saved file on disk to capture a reference.");
    return;
  }
  if (editor.document.isDirty) {
    const message = pinGit
      ? "Rootpin: Save and commit changes before capturing a Git-pinned reference."
      : "Rootpin: Save changes before capturing a line selection reference so on-disk lines match the editor.";
    vscode.window.showErrorMessage(message);
    return;
  }

  const config = vscode.workspace.getConfiguration("rpin");
  const rpinExe = config.get("executablePath", "rpin");
  const copyAsMarkdown = config.get("copyAsMarkdown", true);
  const lineRange = selectionLineRange(editor.selection);
  const filePath = editor.document.uri.fsPath;

  const args = buildCaptureArgs(filePath, lineRange, { pinGit, copyAsMarkdown });

  const env = { ...process.env, RPIN_CAPTURE_SOURCE: "vscode" };
  execFile(rpinExe, args, { windowsHide: true, env }, async (error, stdout, stderr) => {
    if (error) {
      const detail = (stderr || error.message || "").trim();
      vscode.window.showErrorMessage(`Rootpin capture failed: ${detail}`);
      return;
    }

    let textToCopy;
    try {
      const outcome = JSON.parse(stdout);
      if (outcome === null) return;
      textToCopy = copyAsMarkdown ? outcome.markdown_link : outcome.canonical_reference;
      if (typeof textToCopy !== "string" || !textToCopy) {
        throw new Error("Missing reference in capture response");
      }
    } catch (parseErr) {
      vscode.window.showErrorMessage(`Rootpin: Unexpected CLI output (${parseErr.message})`);
      return;
    }

    for (;;) {
      try {
        await vscode.env.clipboard.writeText(textToCopy);
      } catch (copyErr) {
        const action = await vscode.window.showErrorMessage(
          `Rootpin saved the capture. Clipboard copy failed: ${copyErr.message}`, "Retry Copy"
        );
        if (action === "Retry Copy") continue;
        return;
      }
      vscode.window.showInformationMessage(`Copied: ${textToCopy}`);
      return;
    }
  });
}

/**
 * @param {vscode.TextEditor | undefined} editor
 * @param {vscode.Position} [gotoPosition] Cursor delivered by a repeated --goto.
 */
function selectPinnedLines(editor, gotoPosition) {
  if (editor?.document.uri.scheme !== "git") return;
  const match = /^rpin-L(\d+)-L(\d+)$/.exec(editor.document.uri.fragment);
  if (!match) return;
  const first = Number(match[1]) - 1;
  const last = Number(match[2]) - 1;
  if (first < 0 || last < first || last >= editor.document.lineCount) return;
  const start = editor.document.lineAt(first).range.start;
  if (gotoPosition && !gotoPosition.isEqual(start)) return;
  const selection = new vscode.Selection(start, editor.document.lineAt(last).range.end);
  if (editor.selection.isEqual(selection)) return;
  editor.selection = selection;
  editor.revealRange(selection, vscode.TextEditorRevealType.InCenterIfOutsideViewport);
}

function activate(context) {
  selectPinnedLines(vscode.window.activeTextEditor);
  context.subscriptions.push(
    vscode.languages.registerDocumentLinkProvider({ language: "markdown", scheme: "file" }, {
      provideDocumentLinks: provideReferenceLinks,
    }),
    vscode.commands.registerCommand(openReferenceCommand, openReference),
    vscode.window.onDidChangeActiveTextEditor(selectPinnedLines),
    vscode.window.onDidChangeTextEditorSelection(({textEditor, selections, kind}) => {
      if (kind === vscode.TextEditorSelectionChangeKind.Command && selections.length === 1 && selections[0].isEmpty) {
        selectPinnedLines(textEditor, selections[0].active);
      }
    }),
    vscode.commands.registerCommand("rpin.copySelectionReference", () =>
      captureActiveSelection(false)
    ),
    vscode.commands.registerCommand("rpin.copySelectionPinnedReference", () =>
      captureActiveSelection(true)
    )
  );
}

function deactivate() {}

module.exports = {
  activate,
  deactivate,
  selectionLineRange,
  buildCaptureArgs,
};
