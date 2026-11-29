param([Parameter(Mandatory)][string]$Zip)

$ErrorActionPreference = 'Stop'
$principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
if ($principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Run the portable test from a non-elevated Windows session.'
}

$id = 'rpin-zip-test-' + [guid]::NewGuid().ToString('N')
$base = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) $id
$classes = "HKCU\Software\Classes\$id"
$testEnv = @{
    RPIN_CONTEXT_MENU_REG_ROOT = $classes
    RPIN_PROTOCOL_REG_KEY = "$classes\rpin"
    RPIN_DB = "$base\registry.sqlite3"
    RPIN_CONFIG = "$base\config.toml"
    RPIN_CLIPBOARD_FILE = "$base\clipboard.txt"
    RPIN_NO_GUI_DIALOG = '1'
    RPIN_OPEN_EXE = $null
}
$savedEnv = @{}
foreach ($key in $testEnv.Keys) { $savedEnv[$key] = [Environment]::GetEnvironmentVariable($key) }

function Invoke-Cli {
    $output = & $cli @args
    if ($LASTEXITCODE -ne 0) { throw "rpin $args exited $LASTEXITCODE" }
    $output
}

$registryPath = "HKCU:\Software\Classes\$id"
$work = New-Item -ItemType Directory -Path $base
try {
    foreach ($key in $testEnv.Keys) { Set-Item -LiteralPath "Env:$key" -Value $testEnv[$key] }
    $folder = Join-Path $work.FullName 'Portable Rootpin'
    Expand-Archive -LiteralPath $Zip -DestinationPath $folder
    $cli = Join-Path $folder 'rpin.exe'
    $opener = Join-Path $folder 'rpin-open.exe'
    $files = @(Get-ChildItem -LiteralPath $folder -Force)
    if ($files.Count -ne 2 -or $files.Name -notcontains 'rpin.exe' -or $files.Name -notcontains 'rpin-open.exe') {
        throw "Unexpected ZIP contents: $files"
    }
    $settings = '# Portable test settings'
    [IO.File]::WriteAllText($env:RPIN_CONFIG, $settings)

    Invoke-Cli --version
    Invoke-Cli install-protocol | Out-Null
    $protocol = Get-Item -LiteralPath "$registryPath\rpin\shell\open\command"
    if ($protocol.GetValue('') -ne ('"{0}" "%1"' -f $opener)) { throw 'Wrong registered protocol command' }
    $verbs = (Invoke-Cli install-context-menu) -join [Environment]::NewLine | ConvertFrom-Json
    if (!$verbs) { throw 'Missing Explorer verbs' }
    $verbPaths = foreach ($verb in $verbs) { $verb.Replace('HKCU\', 'HKCU:\') }
    foreach ($path in $verbPaths) {
        $command = Get-Item -LiteralPath "$path\command"
        if (!$command.GetValue('').StartsWith(('"{0}" ' -f $opener))) { throw "Wrong Explorer handler in $path" }
    }
    $asset = New-Item -ItemType File -Path (Join-Path $work.FullName 'test file.txt')
    Invoke-Cli root add portable $work.FullName | Out-Null
    & $opener capture $asset.FullName --copy | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "rpin-open capture exited $LASTEXITCODE" }
    $link = (Get-Content -LiteralPath $env:RPIN_CLIPBOARD_FILE -Raw).Trim()

    Invoke-Cli uninstall-context-menu
    Invoke-Cli uninstall-protocol
    foreach ($path in @("$registryPath\rpin") + $verbPaths) {
        if (Test-Path -LiteralPath $path) { throw "Retained registration: $path" }
    }
    $resolved = (Invoke-Cli resolve $link) -join [Environment]::NewLine | ConvertFrom-Json
    if ($resolved.location.resolved_path -ne $asset.FullName) { throw 'Saved link failed after unregistering' }
    if ([IO.File]::ReadAllText($env:RPIN_CONFIG) -ne $settings) { throw 'Unregistering changed settings' }
} finally {
    foreach ($key in $savedEnv.Keys) { Set-Item -LiteralPath "Env:$key" -Value $savedEnv[$key] }
    if (Test-Path -LiteralPath $registryPath) { Remove-Item -LiteralPath $registryPath -Recurse -Force }
    if ($work.Parent.FullName -eq [Environment]::GetFolderPath('LocalApplicationData') -and $work.Name -eq $id) {
        Remove-Item -LiteralPath $work.FullName -Recurse -Force
    }
}
