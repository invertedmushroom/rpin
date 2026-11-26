# Invoked by the ignored Windows integration test with an isolated registry and viewer.
param([string]$Rpin, [string]$BaseReference, [string]$TestDir)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -Name Button -Namespace RootpinTest -MemberDefinition @'
    [System.Runtime.InteropServices.DllImport("user32.dll", EntryPoint = "PostMessageW")]
    public static extern bool PostMessage(IntPtr hwnd, uint message, IntPtr wParam, IntPtr lParam);
'@

function Find-SelectedMark($Process, $Contents) {
    $element = [Windows.Automation.AutomationElement]
    $scope = [Windows.Automation.TreeScope]
    $owner = [Windows.Automation.PropertyCondition]::new($element::ProcessIdProperty, $Process.Id)
    $copy = [Windows.Automation.PropertyCondition]::new($element::NameProperty, 'Copy annotation link')
    $selected = [Windows.Automation.AndCondition]::new(
        [Windows.Automation.PropertyCondition]::new($element::ClassNameProperty, 'Edit'),
        [Windows.Automation.PropertyCondition]::new($element::NameProperty, $Contents))
    $deadline = [DateTime]::UtcNow.AddSeconds(12)
    do {
        if ($Process.HasExited) { throw "Sumatra exited before selecting '$Contents'." }
        foreach ($window in $element::RootElement.FindAll($scope::Children, $owner)) {
            $button = $window.FindFirst($scope::Descendants, $copy)
            if ($button -and $window.FindFirst($scope::Descendants, $selected)) { return $button }
        }
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $deadline)
    throw "Sumatra did not select the mark with contents '$Contents'."
}

function Open-Mark($Link, $Contents, [switch]$Copy) {
    $plan = & $Rpin open --dry-run $Link | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $plan.program -ne $env:RPIN_SUMATRAPDF_ANNOTATIONS) {
        throw "Rootpin could not plan a Sumatra open for $Link"
    }
    $arguments = @('-appdata', $TestDir) + $plan.args
    $quoted = $arguments | ForEach-Object { '"{0}"' -f $_ }
    $viewer = Start-Process -FilePath $plan.program -ArgumentList $quoted -WindowStyle Hidden -PassThru
    try {
        $button = Find-SelectedMark $viewer $Contents
        if ($Copy) {
            $sink = $env:RPIN_CLIPBOARD_FILE
            [IO.File]::WriteAllText($sink, '')
            # The native split button handles BM_CLICK on its primary action.
            if (![RootpinTest.Button]::PostMessage($button.Current.NativeWindowHandle, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)) {
                throw "Could not click the Sumatra copy button."
            }
            $deadline = [DateTime]::UtcNow.AddSeconds(10)
            do {
                $text = [IO.File]::ReadAllText($sink)
                if ($text) { return $text }
                Start-Sleep -Milliseconds 100
            } while ([DateTime]::UtcNow -lt $deadline)
            throw "Copy annotation link produced no link for '$Contents'."
        }
    } finally {
        if (!$viewer.HasExited) { $viewer.Kill() }
        $viewer.WaitForExit()
        $viewer.Dispose()
    }
}

$marks = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot '../../tests/fixtures/annotation-v1.json') | ConvertFrom-Json
foreach ($mark in $marks) {
    $expected = "$BaseReference#annot=$($mark.locator)"
    $copied = Open-Mark $expected $mark.contents -Copy
    if ($copied -cne $expected) { throw "Expected $expected for '$($mark.contents)', copied '$copied'." }
    Open-Mark $copied $mark.contents
}
