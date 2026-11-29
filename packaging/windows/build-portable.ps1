$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '../..')
try {
    $target = 'x86_64-pc-windows-msvc'
    # Link the C runtime into the portable binaries so a clean PC needs no VC++ redistributable.
    cargo --config 'target.x86_64-pc-windows-msvc.rustflags=["-Ctarget-feature=+crt-static"]' build --locked --release --bins --target $target --target-dir target
    if ($LASTEXITCODE -ne 0) { throw "Cargo build failed ($LASTEXITCODE)" }

    $bin = "target/$target/release"
    $zip = 'target/rpin-windows-x64.zip'
    Compress-Archive -LiteralPath "$bin/rpin.exe", "$bin/rpin-open.exe" -DestinationPath $zip -Force
    Get-FileHash -LiteralPath $zip -Algorithm SHA256
} finally {
    Pop-Location
}
