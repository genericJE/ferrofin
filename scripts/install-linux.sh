#!/bin/bash
# Puts the built app with its desktop entry, icons and description under a
# prefix, such as /app or "$pkgdir/usr". Every Linux package uses this.
set -euo pipefail
cd "$(dirname "$0")/.."

prefix=${1:?usage: $0 <prefix>}
id=io.github.genericje.ferrofin
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# The release is that version, as of the day of the build.
date=$(date -u ${SOURCE_DATE_EPOCH:+-d "@$SOURCE_DATE_EPOCH"} +%F)

install -Dm755 "${CARGO_TARGET_DIR:-target}/release/ferrofin" "$prefix/bin/ferrofin"
install -Dm644 "assets/linux/$id.desktop" -t "$prefix/share/applications"
install -Dm644 assets/app-icon/ferrofin.svg "$prefix/share/icons/hicolor/scalable/apps/$id.svg"
install -Dm644 assets/app-icon/ferrofin.png "$prefix/share/icons/hicolor/512x512/apps/$id.png"
install -d "$prefix/share/metainfo"
sed -e "s/@VERSION@/$version/" -e "s/@DATE@/$date/" "assets/linux/$id.metainfo.xml" \
  > "$prefix/share/metainfo/$id.metainfo.xml"
chmod 644 "$prefix/share/metainfo/$id.metainfo.xml"
