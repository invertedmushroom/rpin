$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '../..')
try {
    # Link the C runtime into both executables for machines without a VC++ redistributable.
    cargo --config 'target.x86_64-pc-windows-msvc.rustflags=["-Ctarget-feature=+crt-static"]' build --locked --release --bins --target x86_64-pc-windows-msvc --target-dir target
    if ($LASTEXITCODE -ne 0) { throw "Cargo build failed ($LASTEXITCODE)" }
} finally {
    Pop-Location
}
