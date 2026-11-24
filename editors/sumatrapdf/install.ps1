# Build the native Annotations window against the SumatraPDF release this patch targets.
[CmdletBinding()]
param(
    [string]$Source = (Join-Path $env:LOCALAPPDATA 'rpin/build/sumatra-3.6.1')
)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$patch = Join-Path $PSScriptRoot 'annotation-links.patch'
$commit = '16c59fde8b824ab54c56f23aef910a6fdd874ad0'
$dest = Join-Path $env:LOCALAPPDATA 'rpin/SumatraPDF'
$vswhere = "${env:ProgramFiles(x86)}/Microsoft Visual Studio/Installer/vswhere.exe"
$msbuild = & $vswhere -latest -version '[17.0,18.0)' -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -find 'MSBuild/Current/Bin/amd64/MSBuild.exe' | Select-Object -First 1
if (!$msbuild) { throw 'Install the Visual Studio 2022 C++ build tools and Windows SDK.' }

if (!(Test-Path -LiteralPath $Source)) {
    git clone --depth 1 --branch 3.6.1rel https://github.com/sumatrapdfreader/sumatrapdf.git $Source
    if ($LASTEXITCODE) { throw 'Could not download SumatraPDF.' }
}
if ((git -C $Source rev-parse HEAD) -ne $commit) { throw "Expected SumatraPDF 3.6.1 in $Source." }
git -C $Source apply --ignore-space-change --reverse --check --quiet $patch
if ($LASTEXITCODE) {
    git -C $Source apply --ignore-space-change $patch
    if ($LASTEXITCODE) { throw 'The annotation patch does not apply to this checkout.' }
}
# Sumatra vendors its libraries. Global vcpkg auto-linking can add duplicate definitions.
& $msbuild (Join-Path $Source 'vs2022/SumatraPDF.vcxproj') '/p:Configuration=Release;Platform=x64;VcpkgAutoLink=false' /m:3 /v:quiet /nologo
if ($LASTEXITCODE) { throw 'SumatraPDF build failed.' }

$manifest = Join-Path $repo 'Cargo.toml'
cargo build --locked --release --manifest-path $manifest --bin rpin-open
if ($LASTEXITCODE) { throw 'Rootpin build failed.' }
$meta = cargo metadata --locked --no-deps --format-version 1 --manifest-path $manifest | ConvertFrom-Json
New-Item -ItemType Directory -Force -Path $dest | Out-Null
Copy-Item -LiteralPath (Join-Path $Source 'out/rel64/SumatraPDF.exe'), (Join-Path $meta.target_directory 'release/rpin-open.exe') -Destination $dest -Force

$settings = Join-Path $dest 'SumatraPDF-settings.txt'
if (!(Test-Path -LiteralPath $settings)) {
    $helper = Join-Path $dest 'rpin-open.exe'
    @"
ExternalViewers [
    [
        CommandLine = "$helper" capture "%1" --page %p --copy
        Name = Rootpin: Copy Page Reference
        Filter = *.pdf
        Key = Ctrl+Shift+C
    ]
    [
        CommandLine = "$helper" capture "%1" --page %p --markdown --copy
        Name = Rootpin: Copy Page Markdown Link
        Filter = *.pdf
        Key = Ctrl+Shift+M
    ]
]
"@ | Set-Content -LiteralPath $settings -Encoding UTF8
}
$programs = [Environment]::GetFolderPath('Programs')
$shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path $programs 'SumatraPDF for Rootpin.lnk'))
$shortcut.TargetPath = Join-Path $dest 'SumatraPDF.exe'
$shortcut.WorkingDirectory = $dest
$shortcut.Save()
Write-Output "Installed SumatraPDF for Rootpin in $dest"
