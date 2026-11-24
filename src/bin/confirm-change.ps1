$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
[System.Windows.Forms.Application]::EnableVisualStyles()

$form = [System.Windows.Forms.Form]::new()
try {
    $form.Text = 'Rootpin - File changed'
    $form.StartPosition = 'CenterScreen'
    $form.FormBorderStyle = 'FixedDialog'
    $form.MaximizeBox = $false
    $form.MinimizeBox = $false
    $form.AutoSize = $true
    $form.AutoSizeMode = 'GrowAndShrink'

    $layout = [System.Windows.Forms.FlowLayoutPanel]::new()
    $layout.AutoSize = $true
    $layout.FlowDirection = 'TopDown'
    $layout.WrapContents = $false
    $layout.Padding = [System.Windows.Forms.Padding]::new(14)
    $form.Controls.Add($layout)

    $message = [System.Windows.Forms.Label]::new()
    $message.AutoSize = $true
    $message.MaximumSize = [System.Drawing.Size]::new(460, 0)
    $message.UseMnemonic = $false
    $matched = if ($env:RPIN_MATCHED_PAGE) {
        "The annotation still matches on page $env:RPIN_MATCHED_PAGE.`r`n`r`n"
    }
    $message.Text = "This file has changed:`r`n$env:RPIN_CHANGED_FILE`r`n`r`n${matched}Use this version for existing unpinned links and retry?"
    $layout.Controls.Add($message)

    $buttons = [System.Windows.Forms.FlowLayoutPanel]::new()
    $buttons.AutoSize = $true
    $buttons.Anchor = 'Right'
    $layout.Controls.Add($buttons)
    $accept = [System.Windows.Forms.Button]::new()
    $accept.AutoSize = $true
    $accept.Text = 'Accept and retry'
    $accept.DialogResult = 'OK'
    $cancel = [System.Windows.Forms.Button]::new()
    $cancel.Text = 'Cancel'
    $cancel.DialogResult = 'Cancel'
    $buttons.Controls.AddRange(@($accept, $cancel))
    $form.AcceptButton = $cancel
    $form.CancelButton = $cancel
    $cancel.Select()

    if ($form.ShowDialog() -eq 'OK') { 'OK:' } else { 'CANCEL' }
} finally {
    $form.Dispose()
}
