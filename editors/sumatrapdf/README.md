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

Saving an annotation changes the PDF's fingerprint. If you intended the edit, preview it with `rpin revalidate --dry-run <asset-id>`, then accept it with `rpin revalidate <asset-id>`. The error message identifies the asset. You can also find its ID with `rpin of "D:\Manuals\example.pdf"`.

Press the capture shortcut again to copy the current page. Existing unpinned links use the accepted PDF and retain their original page numbers. The shortcuts capture a page, including when the cursor is over an annotation.
