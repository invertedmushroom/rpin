# Rootpin (`rpin`) for SumatraPDF

## Copy and reopen a saved annotation

Open the PDF in **SumatraPDF for Rootpin** from the Windows Start menu. Right-click a mark and choose **Edit … Annotation**, or open **Edit Annotations** and select its row. Click **Copy annotation link** below the list. The button's arrow offers **Copy as Markdown**. With the list focused, **Ctrl+Shift+C** copies the URI and **Ctrl+Shift+M** copies Markdown. Save pending annotation edits in Sumatra before copying.

Paste the link into a note, close the PDF, then follow the link. The viewer opens the Annotations window and selects the matching row. Markdown labels include the page and markup type, such as **lm317.pdf · p. 2 · Square**.

If the PDF changed, Rootpin checks the mark in the saved revision first. When exactly one mark matches, the confirmation identifies its page. Choose **Accept and retry** to use that revision for existing unpinned links. If the mark disappeared or several marks match, Rootpin reports the problem and keeps the previous fingerprint. A quarantined PDF is revealed in the file manager.

### Test the annotation links

The [one-page test PDF](../../tests/fixtures/annotation-v1.pdf) has two Square annotations. The red square at the upper right has the embedded name `mark-1`. The blue square at the lower left has no embedded name, so its fingerprint uses the rectangle (including `-0.0` and a fractional coordinate) and creation date. Their Contents fields identify the selected row. Both expected v1 locators are in the [fixture data](../../tests/fixtures/annotation-v1.json).

From the repository root, run the capture and resolve check:

```powershell
cargo test --test registry_and_open_cli annotation_fixture_matches_v1_locators
```

On a Windows desktop with SumatraPDF for Rootpin installed, this check clicks **Copy annotation link** for each mark, compares the copied URI with the expected one, and reopens it to verify the selection:

```powershell
cargo test --test registry_and_open_cli annotation_fixture_round_trips_through_sumatra -- --ignored
```

Each check registers a temporary copy of the PDF. The viewer check also uses private Sumatra settings and sends clipboard output to a temporary file.

### Install on Windows

With Rust, Git, the Visual Studio 2022 C++ build tools and the Windows SDK installed, run `./editors/sumatrapdf/install.ps1` from the repository root. It builds the [native patch](annotation-links.patch) against SumatraPDF 3.6.1, installs the portable viewer and capture helper under `%LOCALAPPDATA%\rpin\SumatraPDF`, and adds the Start menu shortcut. Close this viewer before updating it. Clickable links use the normal [Rootpin protocol registration](../../README.md).

Plain page capture also works in stock SumatraPDF with the settings below.

## Configuration (`SumatraPDF-settings.txt`)

Open `SumatraPDF` → `Menu` → `Settings` → `Advanced Options...` (which opens `%LOCALAPPDATA%\SumatraPDF\SumatraPDF-settings.txt`) and add the following entries inside `ExternalViewers [ ... ]`:

```text
ExternalViewers [
	[
		CommandLine = "E:\packages\cargo\bin\rpin-open.exe" capture "%1" --page %p --copy
		Name = Rootpin: Copy Page Reference
		Filter = *.pdf
		Key = Ctrl+Shift+C
	]
	[
		CommandLine = "E:\packages\cargo\bin\rpin-open.exe" capture "%1" --page %p --markdown --copy
		Name = Rootpin: Copy Page Markdown Link
		Filter = *.pdf
		Key = Ctrl+Shift+M
	]
]
```

*(Adjust the `rpin-open.exe` path if your Cargo bin directory is `%USERPROFILE%\.cargo\bin\rpin-open.exe`.)*

- `%1` is automatically replaced by `SumatraPDF` with the full path of the open PDF.
- `%p` is automatically replaced by `SumatraPDF` with the physical 1-based page number currently displayed.
- Invoking `rpin-open.exe` (`windows_subsystem = "windows"`) executes silently without flashing a console window and copies the reference (or Markdown link) directly to the clipboard.

## After saving annotations

Saving an annotation changes the PDF's fingerprint. When Rootpin offers **Accept and retry**, the dialog shows the full path of the changed file. **Cancel** or **Esc** dismisses the dialog and preserves the previous fingerprint.

With the document focused, the shortcuts capture the current page even when the pointer is over a mark. With the Annotations list focused in SumatraPDF for Rootpin, the same shortcuts capture the selected mark. Both link types retain their original page number. From the CLI, use `rpin revalidate --dry-run <asset-id>` to preview a change and `rpin revalidate <asset-id>` to accept it.
