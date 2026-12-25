# scripts/package-rpm.sh fills in the version and builds this.
Name:           ferrofin
Version:        @VERSION@
Release:        1%{?dist}
Summary:        A desktop client for Jellyfin

# The crates built into the program have licenses of their own, which all
# go together with this one.
License:        GPL-3.0-or-later
URL:            https://github.com/genericJE/ferrofin
# Made by scripts/source-tarball.sh: a release with its crates in vendor/,
# as the build has no network.
Source0:        ferrofin-%{version}-vendored.tar.xz

ExclusiveArch:  x86_64 aarch64

BuildRequires:  cargo >= 1.100
BuildRequires:  gcc-c++
BuildRequires:  pkgconfig(mpv)
BuildRequires:  pkgconfig(xkbcommon)
BuildRequires:  pkgconfig(xkbcommon-x11)
BuildRequires:  pkgconfig(wayland-client)
BuildRequires:  pkgconfig(wayland-egl)
BuildRequires:  pkgconfig(egl)
BuildRequires:  pkgconfig(xcb)
BuildRequires:  pkgconfig(fontconfig)
BuildRequires:  pkgconfig(freetype2)
BuildRequires:  desktop-file-utils

# These are loaded while the app runs, so rpm does not find them itself.
Requires:       libwayland-client
Requires:       fontconfig
Requires:       vulkan-loader
Requires:       hicolor-icon-theme

# The release build has no debug information to put into a package.
%global debug_package %{nil}

%description
Ferrofin plays the films, shows and music of a Jellyfin server, and
downloads them to watch without a connection.

%prep
%autosetup

%build
cargo build --release --locked --offline

%install
scripts/install-linux.sh %{buildroot}%{_prefix}

%check
cargo test --release --locked --offline
desktop-file-validate %{buildroot}%{_datadir}/applications/io.github.genericje.ferrofin.desktop

%files
%license LICENSE assets/app-icon/LICENSE.md
%doc README.md
%{_bindir}/ferrofin
%{_datadir}/applications/io.github.genericje.ferrofin.desktop
%{_datadir}/icons/hicolor/scalable/apps/io.github.genericje.ferrofin.svg
%{_datadir}/icons/hicolor/512x512/apps/io.github.genericje.ferrofin.png
%{_metainfodir}/io.github.genericje.ferrofin.metainfo.xml
