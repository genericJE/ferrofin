# Installing Ferrofin

Ferrofin runs on macOS, Windows and Linux.

## macOS

Install it with Homebrew:

```sh
brew install genericje/tools/ferrofin
ferrofin
```

Or download the dmg file from the [latest release](https://github.com/genericJE/ferrofin/releases/latest) and drag the app into Applications.
It needs macOS 15 or later and an Apple processor.
As the app is not notarized by Apple, macOS blocks it at first: start it once, then allow it under System Settings > Privacy & Security.

## Windows

Download the zip file from the [latest release](https://github.com/genericJE/ferrofin/releases/latest), `x64` for most computers and `arm64` for those with an ARM processor.
Unpack it and start `ferrofin.exe`.

Or build it with [Rust](https://rustup.rs) and the C++ workload of the Visual Studio Build Tools.
This also downloads libmpv and puts the app into `target\Ferrofin`:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\bundle-windows.ps1
```

## Linux

Download the flatpak file from the [latest release](https://github.com/genericJE/ferrofin/releases/latest), `x64` for most computers and `arm64` for those with an ARM processor.
Install it with [Flatpak](https://flatpak.org/setup/), which gets what else the app needs from Flathub:

```sh
flatpak install --user Ferrofin-linux-x64.flatpak
flatpak run io.github.genericje.ferrofin
```

Or build and install it with flatpak-builder:

```sh
scripts/bundle-flatpak.sh --install
```

Or build it without Flatpak, with [Rust](https://rustup.rs) and the libraries of the system.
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
