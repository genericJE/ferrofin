# Builds target\Ferrofin, a folder with the program and the libmpv it needs.
# It can be moved anywhere, as long as the two files stay together.
#
# Builds for this computer's kind of processor, or the one given as -Arch.
param(
    [ValidateSet('x64', 'arm64')]
    [string]$Arch = $(if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'arm64' } else { 'x64' })
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$machine = @{ x64 = 'x86_64'; arm64 = 'aarch64' }[$Arch]
$triple = "$machine-pc-windows-msvc"

& (Join-Path $PSScriptRoot 'get-libmpv.ps1') -Arch $Arch
# Cargo looks for .cargo\config.toml from the current folder upwards.
Push-Location $root
try {
    cargo build --release --locked --target $triple
    if ($LASTEXITCODE -ne 0) { throw 'The build failed.' }
} finally {
    Pop-Location
}

$app = Join-Path $root 'target\Ferrofin'
New-Item -ItemType Directory -Force $app | Out-Null
Copy-Item (Join-Path $root "target\$triple\release\ferrofin.exe") $app
Copy-Item (Join-Path $root "target\libmpv\$machine\libmpv-2.dll") $app
Copy-Item (Join-Path $root 'LICENSE') (Join-Path $app 'LICENSE.txt')
Write-Host $app
