# Installing Ferrofin

Ferrofin runs on macOS, Windows and Linux.
Every release comes in these packages:

| System | Package | For | Processors |
|---|---|---|---|
| macOS | [Homebrew](#homebrew) | macOS 15 or later | Apple |
| macOS | [dmg file](#dmg-file) | macOS 15 or later | Apple |
| Windows | [zip file](#windows) | Windows 10 or later | x64, arm64 |
| Fedora | [Copr](#fedora) | Fedora 44 and 45 | x64, arm64 |
| Ubuntu | [PPA](#ubuntu) | 24.04, 26.04 and 26.10 | x64, arm64 |
| Any Linux | [Flatpak](#flatpak) | what Flatpak runs on | x64, arm64 |

Homebrew, Copr and the PPA bring later versions by themselves, with `brew upgrade`, `dnf upgrade` and `apt upgrade`.
The files of a release are downloaded again for each one; `SHA256SUMS` next to them has their checksums.
Arch Linux has no package yet, see [below](#arch-linux).

Everywhere, the app can also be [built from the source](#from-the-source).

## macOS

### Homebrew

```sh
brew install genericje/tools/ferrofin
ferrofin
```

Homebrew builds the app on your Mac, which takes a few minutes, and brings mpv along for playback.
It keeps the app in a folder of its own.
To have Ferrofin among your other apps, copy it there, and again after every `brew upgrade`:

```sh
rm -rf /Applications/Ferrofin.app
ditto "$(brew --prefix ferrofin)/Ferrofin.app" /Applications/Ferrofin.app
```

A link in place of the copy would not do: Spotlight and Launchpad leave links out.

### dmg file

Download `Ferrofin-macos-arm64.dmg` from the [latest release](https://github.com/genericJE/ferrofin/releases/latest) and drag the app into Applications.
It has all it needs inside.
As the app is not notarized by Apple, macOS blocks it at first: start it once, then allow it under System Settings > Privacy & Security.

## Windows

Download the zip file from the [latest release](https://github.com/genericJE/ferrofin/releases/latest): `Ferrofin-windows-x64.zip` for most computers, `Ferrofin-windows-arm64.zip` for those with an ARM processor.
Unpack it and start `ferrofin.exe`.
It has all it needs inside.

## Linux

### Fedora

For Fedora 44 and 45, from [Copr](https://copr.fedorainfracloud.org/coprs/genericje/ferrofin/):

```sh
sudo dnf copr enable genericje/ferrofin
sudo dnf install ferrofin
```

### Ubuntu

For Ubuntu 24.04 (noble), 26.04 (resolute) and 26.10 (stonking), from a [PPA](https://launchpad.net/~genericje/+archive/ubuntu/ppa):

```sh
sudo add-apt-repository ppa:genericje/ppa
sudo apt install ferrofin
```

### Flatpak

For every other Linux, and for these too.
Download the flatpak file from the [latest release](https://github.com/genericJE/ferrofin/releases/latest): `Ferrofin-linux-x64.flatpak` for most computers, `Ferrofin-linux-arm64.flatpak` for those with an ARM processor.
Install it with [Flatpak](https://flatpak.org/setup/), which gets what else the app needs from Flathub:

```sh
flatpak install --user Ferrofin-linux-x64.flatpak
flatpak run io.github.genericje.ferrofin
```

A file installed this way stays at its version: for a later one, download and install its file.

### Arch Linux

Ferrofin is not in the AUR yet.
Until it is, use the Flatpak, or build the app from the source.

## From the source

All of this needs [Rust](https://rustup.rs) and a copy of this repository.

### macOS

With mpv from Homebrew (`brew install mpv`), this builds `target/Ferrofin.app`:

```sh
scripts/bundle-macos.sh
```

### Windows

With the C++ workload of the Visual Studio Build Tools.
This also downloads libmpv and puts the app into `target\Ferrofin`:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\bundle-windows.ps1
```

### Linux

As a Flatpak, with flatpak-builder:

```sh
scripts/bundle-flatpak.sh --install
```

Or without Flatpak, with the libraries of the system.
First install a C++ compiler, libmpv and what the window needs.

On Fedora:

```sh
sudo dnf install gcc-c++ mpv-devel libxkbcommon-devel libxkbcommon-x11-devel wayland-devel libglvnd-devel libxcb-devel fontconfig-devel freetype-devel
```

On Debian and Ubuntu:

```sh
sudo apt install g++ pkg-config libmpv-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libegl-dev libxcb1-dev libfontconfig-dev libfreetype-dev
```

On Arch Linux:

```sh
sudo pacman -S --needed base-devel mpv libxkbcommon libxkbcommon-x11 wayland libglvnd libxcb fontconfig freetype2
```

Then build and start the app:

```sh
cargo run --release
```
