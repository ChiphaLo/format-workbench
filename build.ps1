$ErrorActionPreference = 'Stop'
cargo build --release --manifest-path (Join-Path $PSScriptRoot 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
$out = Join-Path $PSScriptRoot 'portable'
New-Item -ItemType Directory -Force -Path $out | Out-Null
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $PSScriptRoot 'target' }
$exe = Join-Path $target 'release/format-workbench.exe'
Copy-Item -LiteralPath $exe -Destination (Join-Path $out 'FormatWorkbench.exe') -Force
Write-Host ('Built: ' + (Join-Path $out 'FormatWorkbench.exe'))
