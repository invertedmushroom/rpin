param([switch]$TestUpgrade, [switch]$Fixture, [string]$OutputDirectory = 'target')
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '../..')
try {
    $metadata = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw 'Could not read Cargo package version' }
    $Version = ($metadata.packages | Where-Object name -eq rpin).version
    if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "Expected a three-part MSI version, got $Version" }
    $out = [IO.Path]::GetFullPath($OutputDirectory, (Get-Location).Path)
    $bin = Join-Path (Get-Location).Path 'target/x86_64-pc-windows-msvc/release'
    $dotnet = (Get-Command dotnet.exe -ErrorAction SilentlyContinue).Source
    if (!$dotnet) { $dotnet = Join-Path $env:ProgramFiles 'dotnet/dotnet.exe' }
    $variant = if ($Fixture) { 'yes' } else { 'no' }
    $test = if ($TestUpgrade) { 'yes' } else { 'no' }
    if ($TestUpgrade -or $Fixture) {
        if ($out -eq [IO.Path]::GetFullPath('target', (Get-Location).Path)) { throw 'Use a separate output directory for test packages.' }
    }
    if ($TestUpgrade) {
        $v = [version]$Version
        $Version = '{0}.{1}.{2}' -f $v.Major, $v.Minor, ($v.Build + 1)
    }
    & "$PSScriptRoot/build-binaries.ps1"
    if ($TestUpgrade) {
        # An unsigned PE can carry trailing data. Give the test payloads distinct
        # hashes so the upgrade test can tell whether MSI replaced each file.
        $testBin = [IO.Directory]::CreateDirectory((Join-Path $out 'test-payload')).FullName
        foreach ($exe in @('rpin.exe','rpin-open.exe')) {
            $copy = Join-Path $testBin $exe
            Copy-Item -LiteralPath (Join-Path $bin $exe) -Destination $copy -Force
            $stream = [IO.File]::Open($copy, [IO.FileMode]::Append)
            try { $stream.WriteByte(0) } finally { $stream.Dispose() }
        }
        $bin = $testBin
    }
    & $dotnet build "$PSScriptRoot/Rootpin.wixproj" --no-incremental --configuration Release --output $out "-p:BinDir=$bin" "-p:PackageVersion=$Version" "-p:Fixture=$variant" "-p:TestUpgrade=$test" "-p:BaseIntermediateOutputPath=$out/msi-obj/"
    if ($LASTEXITCODE -ne 0) { throw 'MSI build failed' }
} finally {
    Pop-Location
}
