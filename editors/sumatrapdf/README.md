# Rootpin (`rpin`) for SumatraPDF

Instead of prompting for a page number from Windows Explorer, capture the **currently viewed page** directly inside `SumatraPDF` using its built-in `ExternalViewers` setting.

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

Saving an annotation changes the PDF's fingerprint. The next time you use a capture shortcut or click an unpinned link, Rootpin shows the full path of the changed file. Choose **Accept and retry** to use that version for existing unpinned links and finish the original action. **Cancel** or **Esc** dismisses the dialog and preserves the previous fingerprint.

Existing links retain their original page numbers. The shortcuts capture a page, including when the cursor is over an annotation. From the CLI, use `rpin revalidate --dry-run <asset-id>` to preview a change and `rpin revalidate <asset-id>` to accept it.
