param(
    [Parameter(Mandatory)][string]$Baseline,
    [Parameter(Mandatory)][string]$Upgrade,
    [Parameter(Mandatory)][string]$PortableZip,
    [switch]$ReleaseOnCleanProfile
)
$ErrorActionPreference = 'Stop'
$principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
if ($principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Run as a standard user.' }
$baselinePath = (Resolve-Path -LiteralPath $Baseline).Path
$upgradePath = (Resolve-Path -LiteralPath $Upgrade).Path
$name = if ($ReleaseOnCleanProfile) { 'Rootpin' } else { 'Rootpin MSI Test' }
$classes = if ($ReleaseOnCleanProfile) { 'HKCU\Software\Classes' } else { 'HKCU\Software\Classes\rpin-msi-test' }
$pathVariable = if ($ReleaseOnCleanProfile) { 'Path' } else { 'RPIN_MSI_TEST_PATH' }
$classesPath = $classes.Replace('HKCU\', 'HKCU:\')
$protocol = "$classesPath\rpin"
$menu = "$classesPath\Directory\shell\rpin.track"
$copy = "$classesPath\*\shell\rpin.copy"
$oldPdf = "$classesPath\SystemFileAssociations\.pdf\shell\rpin.copy.page"
$dir = Join-Path $env:LOCALAPPDATA "Programs/$name"
$cli = Join-Path $dir 'rpin.exe'
$helper = Join-Path $dir 'rpin-open.exe'
$engine = New-Object -ComObject WindowsInstaller.Installer
function PackageProperty($file, $property) {
    $db = $engine.OpenDatabase($file, 0)
    $view = $db.OpenView("SELECT Value FROM Property WHERE Property='$property'")
    [void]$view.Execute()
    $view.Fetch().StringData(1)
}
$family = PackageProperty $baselinePath UpgradeCode
if ((PackageProperty $baselinePath ProductName) -ne $name -or (PackageProperty $upgradePath ProductName) -ne $name -or
    (PackageProperty $upgradePath UpgradeCode) -ne $family -or @($engine.RelatedProducts($family)).Count -gt 0) {
    throw "Expected two uninstalled packages from the $name test family."
}
foreach ($path in @($dir, $protocol, $menu, $copy, $oldPdf, "HKCU:\Software\$name\Installer")) {
    if (Test-Path -LiteralPath $path) { throw "Use a clean test profile. Existing state at $path" }
}

$scratch = New-Item -ItemType Directory -Path (Join-Path $env:LOCALAPPDATA ('rpin-msi-check-' + [guid]::NewGuid().ToString('N')))
$settings = Join-Path $scratch.FullName 'settings.toml'
$file = Join-Path $scratch.FullName 'installation notes.txt'
$oldDir = Join-Path $scratch.FullName 'Portable Rootpin'
$old = Join-Path $oldDir 'rpin.exe'
$envValues = @{
    RPIN_DB = (Join-Path $scratch.FullName 'assets.sqlite3'); RPIN_CONFIG = $settings; RPIN_OPEN_EXE = $null
    RPIN_PROTOCOL_REG_KEY = "$classes\rpin"; RPIN_CONTEXT_MENU_REG_ROOT = $classes
}
$saved = @{}
$logs = 0
function Run-Msi($verb, $package, $options = '', $expected = 0) {
    $script:logs++
    $log = Join-Path $scratch.FullName "msi-$logs.log"
    $process = Start-Process msiexec.exe -ArgumentList ('/{0} "{1}" /qn /norestart /L*v "{2}" {3}' -f $verb,$package,$log,$options) -Wait -PassThru -WindowStyle Hidden
    if ($process.ExitCode -ne $expected) {
        if (Test-Path -LiteralPath $log) {
            Select-String -LiteralPath $log -Pattern 'actual error|Return value 3|Error [0-9]{4}|policy|forbidden' |
                Select-Object -Last 30 -ExpandProperty Line
            Get-Content -LiteralPath $log -Tail 12
        }
        throw "msiexec /$verb returned $($process.ExitCode), expected $expected. Log: $log"
    }
}
function Run-Cli($exe) {
    $text = & $exe @args
    if ($LASTEXITCODE -ne 0) { throw "$exe $args failed ($LASTEXITCODE)" }
    $text
}
function CommandValue($key) { (Get-Item -LiteralPath "$key\command" -ErrorAction Stop).GetValue('') }
function Expect($ok, $message) { if (!$ok) { throw $message } }
function PathHasInstall {
    $entries = [Environment]::GetEnvironmentVariable($pathVariable, 'User') -split ';'
    return $dir -in @($entries | ForEach-Object { $_.TrimEnd('\') })
}
$ok = $false
try {
    foreach ($key in $envValues.Keys) {
        $saved[$key] = [Environment]::GetEnvironmentVariable($key)
        Set-Item -LiteralPath "Env:$key" -Value $envValues[$key]
    }
    Expand-Archive -LiteralPath $PortableZip -DestinationPath $oldDir
    [IO.File]::WriteAllText($settings, '# MSI test settings')
    [IO.File]::WriteAllText($file, 'persistent asset')
    Run-Cli $old root add installer $scratch.FullName | Out-Null
    $link = Run-Cli $old capture $file
    Run-Msi i $baselinePath 'ADDLOCAL=Core'
    Expect ((Test-Path -LiteralPath $helper) -and (PathHasInstall)) 'Missing core installation or user PATH'
    Expect (Test-Path -LiteralPath (Join-Path $dir 'LICENSE') -PathType Leaf) 'Missing license notice'
    Expect (!(Test-Path -LiteralPath $protocol) -and !(Test-Path -LiteralPath $menu)) 'Core-only install registered the desktop'
    Run-Msi x $baselinePath
    Expect (!(Test-Path -LiteralPath $dir) -and !(PathHasInstall)) 'Core uninstall left files or a PATH entry'

    Run-Cli $old install-protocol | Out-Null
    Run-Cli $old install-context-menu | Out-Null
    $portableCommand = CommandValue "$protocol\shell\open"
    Run-Msi i $baselinePath '' 1603
    Expect ((CommandValue "$protocol\shell\open") -eq $portableCommand) 'Installer claimed the portable handler'
    Run-Cli $old uninstall-protocol
    # An Explorer conflict must also roll back an otherwise eligible protocol.
    Run-Msi i $baselinePath '' 1603
    Expect (!(Test-Path -LiteralPath $protocol) -and !(Test-Path -LiteralPath $cli)) 'Partial install survived menu conflict'
    Run-Cli $old uninstall-context-menu

    Run-Msi i $baselinePath 'ADDLOCAL=Core,Links'
    $originalHashes = (Get-FileHash -LiteralPath $cli,$helper).Hash
    $expectedCommand = '"{0}" "%1"' -f $helper
    Expect ((CommandValue "$protocol\shell\open") -eq $expectedCommand) 'Protocol points at the wrong launcher'
    $baselineCode = PackageProperty $baselinePath ProductCode
    $legacy = '"{0}" track-folder "%1"' -f $helper
    New-Item -Path "$menu\command" -Force | Out-Null
    Set-Item -LiteralPath $menu -Value 'Rootpin: Track Folder'
    Set-Item -LiteralPath "$menu\command" -Value $legacy
    Run-Msi i $upgradePath 'ADDLOCAL=Core,Links,Explorer RPIN_TEST_FAIL=1' 1603
    Expect ($engine.ProductState($baselineCode) -eq 5 -and (Test-Path -LiteralPath $cli)) 'Failed upgrade lost the original installation'
    Expect (!(Compare-Object $originalHashes (Get-FileHash -LiteralPath $cli,$helper).Hash)) 'Rollback lost the original binary contents'
    Expect ((CommandValue $menu) -eq $legacy -and !(Test-Path -LiteralPath $copy)) 'Rollback lost the original verb or kept a new verb'
    Expect ((CommandValue "$protocol\shell\open") -eq $expectedCommand) 'Rollback lost the original handler'
    Remove-Item -LiteralPath "$menu\command"
    Remove-Item -LiteralPath $menu

    Run-Msi i $upgradePath
    foreach ($hash in (Get-FileHash -LiteralPath $cli,$helper).Hash) {
        Expect ($hash -notin $originalHashes) 'Upgrade kept an old executable'
    }
    Expect ((CommandValue "$protocol\shell\open") -eq $expectedCommand -and !(Test-Path -LiteralPath $menu)) 'Upgrade changed the feature selection'
    Expect ((PathHasInstall) -and $engine.ProductState($baselineCode) -ne 5) 'Upgrade lost PATH or kept the old product installed'
    Expect (((Run-Cli $cli resolve $link | ConvertFrom-Json).location.resolved_path) -eq $file) 'Upgrade broke an existing reference'
    # Older Rootpin versions used the CLI for the PDF menu. The MSI action runs from a temporary EXE.
    New-Item -Path "$oldPdf\command" -Force | Out-Null
    Set-Item -LiteralPath "$oldPdf\command" -Value ('"{0}" capture "%1" --prompt-page --markdown --copy' -f $cli)
    Run-Msi i $upgradePath 'ADDLOCAL=Explorer'
    Expect (!(Test-Path -LiteralPath $oldPdf) -and (CommandValue $menu).StartsWith(('"{0}" ' -f $helper))) 'Enabling Explorer did not update its verbs'
    Run-Msi i $upgradePath 'REMOVE=Explorer'
    Expect (!(Test-Path -LiteralPath $menu) -and (CommandValue "$protocol\shell\open") -eq $expectedCommand) 'Removing Explorer affected link handling'
    Run-Msi i $upgradePath 'ADDLOCAL=Explorer'
    $foreign = '"C:\Other App\handler.exe" "%1"'
    Set-Item -LiteralPath "$protocol\shell\open\command" -Value $foreign
    Set-Item -LiteralPath "$menu\command" -Value $foreign
    Run-Msi x $upgradePath
    Expect ((CommandValue "$protocol\shell\open") -eq $foreign -and (CommandValue $menu) -eq $foreign) 'Uninstall changed a foreign registration'
    Expect (!(Test-Path -LiteralPath $copy) -and !(Test-Path -LiteralPath $dir) -and !(PathHasInstall)) 'Uninstall left owned files, verbs, or PATH entry'
    Expect (((Run-Cli $old resolve $link | ConvertFrom-Json).location.resolved_path) -eq $file) 'Uninstall damaged asset data'
    Expect (([IO.File]::ReadAllText($settings) -eq '# MSI test settings') -and ([IO.File]::ReadAllText($file) -eq 'persistent asset')) 'User files changed'
    $ok = $true
    Write-Output 'MSI installation, rollback, major upgrade, feature changes and removal passed.'
} finally {
    foreach ($key in $saved.Keys) { Set-Item -LiteralPath "Env:$key" -Value $saved[$key] }
    if ($ok) {
        # Both keys were absent before this test and now contain our two sentinel commands.
        foreach ($path in @($protocol, $menu)) {
            $commandKey = if ($path -eq $protocol) { "$path\shell\open" } else { $path }
            if ((CommandValue $commandKey) -eq $foreign) { Remove-Item -LiteralPath $path -Recurse -Force }
        }
        if ($scratch.Parent.FullName -eq $env:LOCALAPPDATA -and $scratch.Name -like 'rpin-msi-check-*') {
            Remove-Item -LiteralPath $scratch.FullName -Recurse -Force
        }
    } else { Write-Output "MSI test diagnostics: $($scratch.FullName)" }
}
