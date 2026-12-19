<p align="center">
  <img src="assets/app-icon/ferrofin.png" width="200" alt="The Ferrofin logo: the Jellyfin mark inside a rust-orange cog">
</p>

<h1 align="center">Ferrofin</h1>

<p align="center">A desktop client for <a href="https://jellyfin.org">Jellyfin</a>, written in Rust with <a href="https://gpui.rs">gpui</a>.</p>

<p align="center">
  <img src="assets/screenshot/movies.webp" width="800" alt="The Movies page of Ferrofin: a grid of film posters, with a sidebar for the libraries and downloads">
</p>

Ferrofin runs on macOS, Windows and Linux.

On macOS, install it with Homebrew:

```sh
brew install genericje/tools/ferrofin
ferrofin
```

Or download the dmg file from the [latest release](https://github.com/genericJE/ferrofin/releases/latest) and drag the app into Applications.
It needs macOS 15 or later and an Apple processor.
As the app is not notarized by Apple, macOS blocks it at first: start it once, then allow it under System Settings > Privacy & Security.

On Windows, download the zip file from the [latest release](https://github.com/genericJE/ferrofin/releases/latest), `x64` for most computers and `arm64` for those with an ARM processor.
Unpack it and start `ferrofin.exe`.

Or build it with [Rust](https://rustup.rs) and the C++ workload of the Visual Studio Build Tools.
This also downloads libmpv and puts the app into `target\Ferrofin`:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\bundle-windows.ps1
```

On Linux, download the flatpak file from the [latest release](https://github.com/genericJE/ferrofin/releases/latest), `x64` for most computers and `arm64` for those with an ARM processor.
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
On Fedora:

```sh
sudo dnf install gcc-c++ mpv-devel libxkbcommon-devel libxkbcommon-x11-devel wayland-devel libxcb-devel fontconfig-devel freetype-devel
cargo run --release
```

Licensed under [GPL-3.0-or-later](LICENSE), the [logo](assets/app-icon/LICENSE.md) under CC BY-SA 4.0.
The posters in the screenshot have [their own](assets/screenshot/CREDITS.md).
Not affiliated with the Jellyfin project or the Rust Foundation.
