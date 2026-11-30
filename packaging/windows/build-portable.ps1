$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '../..')
try {
    & "$PSScriptRoot/build-binaries.ps1"
    $bin = 'target/x86_64-pc-windows-msvc/release'
    $zip = 'target/rpin-windows-x64.zip'
    Compress-Archive -LiteralPath "$bin/rpin.exe", "$bin/rpin-open.exe", 'LICENSE' -DestinationPath $zip -Force
    Get-FileHash -LiteralPath $zip -Algorithm SHA256
} finally {
    Pop-Location
}
