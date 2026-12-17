# Puts libmpv, which playback needs, into target\libmpv: the DLL, and an
# import library for Microsoft's linker, which the download does not have.
# Does nothing if they are already there.
#
# The builds are those that mpv.io links to. They are only kept for a
# while; for a newer one, change the three values below.
$ErrorActionPreference = 'Stop'
$release = '20261210'
$name = 'mpv-dev-x86_64-20261210-git-afd386480c.7z'
$sha256 = '9f7cb0c52e4e1297aa5ab2e33fe59273b81646a8d93b9361042d8d4c875d3af5'

$target = Join-Path (Split-Path $PSScriptRoot) 'target'
$dir = Join-Path $target 'libmpv'
$dll = Join-Path $dir 'libmpv-2.dll'
$library = Join-Path $dir 'mpv.lib'
if ((Test-Path $dll) -and (Test-Path $library)) { return }
New-Item -ItemType Directory -Force $dir | Out-Null

$archive = Join-Path $target $name
if (-not (Test-Path $archive) -or (Get-FileHash $archive).Hash -ne $sha256) {
    $url = "https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/$release/$name"
    Write-Host "Downloading $url"
    & "$env:SystemRoot\System32\curl.exe" -fL --retry 5 --retry-all-errors -o $archive $url
    if ($LASTEXITCODE -ne 0) { throw 'The download of libmpv failed.' }
    if ((Get-FileHash $archive).Hash -ne $sha256) {
        Remove-Item $archive
        throw 'The downloaded libmpv has the wrong checksum.'
    }
}
& "$env:SystemRoot\System32\tar.exe" -xf $archive -C $dir
if ($LASTEXITCODE -ne 0) { throw 'Unpacking libmpv failed.' }

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path $vswhere)) { throw 'Visual Studio Build Tools with C++ are needed.' }
$lib = & $vswhere -latest -products * -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\lib.exe' |
    Select-Object -Last 1
if (-not $lib) { throw 'The C++ tools of Visual Studio are not installed.' }
$dumpbin = Join-Path (Split-Path $lib) 'dumpbin.exe'

$exports = & $dumpbin /nologo /exports $dll |
    ForEach-Object { if ($_ -match '\s(mpv_\w+)') { $Matches[1] } }
if (-not $exports) { throw 'Found no functions in libmpv-2.dll.' }
$definition = Join-Path $dir 'mpv.def'
@('LIBRARY libmpv-2.dll', 'EXPORTS') + $exports | Set-Content $definition -Encoding ascii
& $lib /nologo "/def:$definition" /machine:x64 "/out:$library"
if ($LASTEXITCODE -ne 0) { throw 'Creating mpv.lib failed.' }
