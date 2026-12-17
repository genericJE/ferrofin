# Builds target\Ferrofin, a folder with the program and the libmpv it needs.
# It can be moved anywhere, as long as the two files stay together.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot

& (Join-Path $PSScriptRoot 'get-libmpv.ps1')
cargo build --release --locked --manifest-path (Join-Path $root 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw 'The build failed.' }

$app = Join-Path $root 'target\Ferrofin'
New-Item -ItemType Directory -Force $app | Out-Null
Copy-Item (Join-Path $root 'target\release\ferrofin.exe') $app
Copy-Item (Join-Path $root 'target\libmpv\libmpv-2.dll') $app
Write-Host $app
