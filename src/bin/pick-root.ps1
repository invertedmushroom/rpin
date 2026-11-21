$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName System.Windows.Forms
$dialog = [System.Windows.Forms.FolderBrowserDialog]::new()
try {
    $dialog.Description = "Choose the storage folder that contains $env:RPIN_CAPTURE_FILE"
    $dialog.SelectedPath = $env:RPIN_INITIAL_FOLDER
    $dialog.ShowNewFolderButton = $false
    if ($dialog.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
        'OK:' + $dialog.SelectedPath
    } else {
        'CANCEL'
    }
} finally {
    $dialog.Dispose()
}
