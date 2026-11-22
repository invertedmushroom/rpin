[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName System.Windows.Forms

$form = New-Object System.Windows.Forms.Form
$form.Text = 'Track folder with Rootpin'
$form.Width = 440
$form.Height = 205
$form.StartPosition = 'CenterScreen'
$form.FormBorderStyle = 'FixedDialog'
$form.MaximizeBox = $false
$form.MinimizeBox = $false

$nameLabel = New-Object System.Windows.Forms.Label
$nameLabel.Text = 'Logical root name:'
$nameLabel.Left = 12
$nameLabel.Top = 12
$nameLabel.Width = 400

$nameBox = New-Object System.Windows.Forms.TextBox
$nameBox.Text = $env:RPIN_TRACK_ROOT_NAME_DEFAULT
$nameBox.Left = 12
$nameBox.Top = 38
$nameBox.Width = 400
$nameBox.TabIndex = 0

$tagsLabel = New-Object System.Windows.Forms.Label
$tagsLabel.Text = 'Optional tags (comma or semicolon separated):'
$tagsLabel.Left = 12
$tagsLabel.Top = 70
$tagsLabel.Width = 400

$tagsBox = New-Object System.Windows.Forms.TextBox
$tagsBox.Left = 12
$tagsBox.Top = 96
$tagsBox.Width = 400
$tagsBox.TabIndex = 1

$ok = New-Object System.Windows.Forms.Button
$ok.Text = 'OK'
$ok.Left = 252
$ok.Top = 132
$ok.DialogResult = [System.Windows.Forms.DialogResult]::OK
$ok.TabIndex = 2

$cancel = New-Object System.Windows.Forms.Button
$cancel.Text = 'Cancel'
$cancel.Left = 337
$cancel.Top = 132
$cancel.DialogResult = [System.Windows.Forms.DialogResult]::Cancel
$cancel.TabIndex = 3

$form.Controls.AddRange(@($nameLabel, $nameBox, $tagsLabel, $tagsBox, $ok, $cancel))
$form.AcceptButton = $ok
$form.CancelButton = $cancel
$form.ActiveControl = $nameBox
$result = $form.ShowDialog()

if ($result -eq [System.Windows.Forms.DialogResult]::OK) {
    'OK:' + (ConvertTo-Json -Compress -InputObject @($nameBox.Text, $tagsBox.Text))
}
else {
    'CANCEL'
}
