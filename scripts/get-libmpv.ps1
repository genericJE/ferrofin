# Puts libmpv, which playback needs, into target\libmpv: the DLL, and an
# import library for Microsoft's linker, which the download does not have.
# Does nothing if they are already there.
#
# The builds are those that mpv.io links to. Only those of the last few
# weeks are kept; for a newer one, change the values below. The checksums
# are shown next to the files of the release on GitHub.
param(
    [ValidateSet('x64', 'arm64')]
    [string]$Arch = $(if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'arm64' } else { 'x64' })
)
$ErrorActionPreference = 'Stop'
$release = '20261210'
$commit = 'afd386480c'
$sha256 = @{
    x64   = '9f7cb0c52e4e1297aa5ab2e33fe59273b81646a8d93b9361042d8d4c875d3af5'
    arm64 = '2d6c2be4386b90a7f93340df0382272b16769849e1002a055a85dbc7a31786d9'
}[$Arch]

# The name of the architecture in the download, and in build.rs.
$machine = @{ x64 = 'x86_64'; arm64 = 'aarch64' }[$Arch]
$name = "mpv-dev-$machine-$release-git-$commit.7z"
$target = Join-Path (Split-Path $PSScriptRoot) 'target'
$dir = Join-Path $target "libmpv\$machine"
$dll = Join-Path $dir 'libmpv-2.dll'
$library = Join-Path $dir 'mpv.lib'
if ((Test-Path $dll) -and (Test-Path $library)) { return }
New-Item -ItemType Directory -Force $dir | Out-Null

$archive = Join-Path $target $name
if (-not (Test-Path $archive) -or (Get-FileHash $archive).Hash -ne $sha256) {
    $url = "https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/$release/$name"
    Write-Host "Downloading $url"
    & "$env:SystemRoot\System32\curl.exe" -fsSL --retry 5 --retry-all-errors -o $archive $url
    if ($LASTEXITCODE -ne 0) {
        throw "Cannot download libmpv. If $release is no longer among the releases of " +
            'shinchiro/mpv-winbuild-cmake, put a newer one into scripts\get-libmpv.ps1.'
    }
    if ((Get-FileHash $archive).Hash -ne $sha256) {
        Remove-Item $archive
        throw 'The downloaded libmpv has the wrong checksum.'
    }
}
& "$env:SystemRoot\System32\tar.exe" -xf $archive -C $dir
if ($LASTEXITCODE -ne 0) { throw 'Unpacking libmpv failed.' }

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path $vswhere)) { throw 'Visual Studio Build Tools with C++ are needed.' }
# The tools made for this computer; they can write libraries for any other.
$own = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'arm64' } else { 'x64' }
$lib = & $vswhere -latest -products * -find "VC\Tools\MSVC\**\bin\Host$own\$own\lib.exe" |
    Select-Object -Last 1
if (-not $lib) { throw 'The C++ tools of Visual Studio are not installed.' }
$dumpbin = Join-Path (Split-Path $lib) 'dumpbin.exe'

$exports = & $dumpbin /nologo /exports $dll |
    ForEach-Object { if ($_ -match '\s(mpv_\w+)') { $Matches[1] } }
if (-not $exports) { throw 'Found no functions in libmpv-2.dll.' }
$definition = Join-Path $dir 'mpv.def'
@('LIBRARY libmpv-2.dll', 'EXPORTS') + $exports | Set-Content $definition -Encoding ascii
& $lib /nologo "/def:$definition" "/machine:$Arch" "/out:$library"
if ($LASTEXITCODE -ne 0) { throw 'Creating mpv.lib failed.' }
