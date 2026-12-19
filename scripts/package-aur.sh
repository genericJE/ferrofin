#!/bin/bash
# Builds the package for Arch Linux in target/package/aur, to try out
# packaging/aur/PKGBUILD: with the last commit in place of a released tag.
# Needs the file from scripts/source-tarball.sh and base-devel; makepkg
# does not run as root.
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
work=target/package/aur
rm -rf "$work"
mkdir -p "$work"
cp "target/package/ferrofin-$version.tar.gz" "$work/"
sed -e "s/^pkgver=.*/pkgver=$version/" \
  -e "s|^source=.*|source=(\"ferrofin-$version.tar.gz\")|" \
  -e "s/^sha256sums=.*/sha256sums=('SKIP')/" \
  packaging/aur/PKGBUILD > "$work/PKGBUILD"
cd "$work"
makepkg -f "$@"
ls -l ./*.pkg.tar.*
