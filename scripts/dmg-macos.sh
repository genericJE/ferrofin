#!/bin/bash
# Builds target/Ferrofin-macos-<arch>.dmg, a disk image with an app that also
# runs on Macs without Homebrew: libmpv, and all it needs, is copied into it.
#
# Homebrew's libraries are made for the macOS they are installed on, so the
# app needs the macOS of the Mac that builds it, or a later one.
set -euo pipefail
cd "$(dirname "$0")/.."

scripts/bundle-macos.sh
root=target/dmg
app=$root/Ferrofin.app
program=$app/Contents/MacOS/ferrofin
libraries=$app/Contents/Frameworks
rm -rf "$root"
mkdir "$root"
cp -R target/Ferrofin.app "$root/"
mkdir "$libraries"
cp LICENSE "$app/Contents/Resources/LICENSE.txt"

# What a program or library loads, other than what comes with macOS. For a
# library, otool also lists its own name, which is left out.
needs() {
  local own
  own=$(otool -D "$1" | tail -n +2)
  otool -L "$1" | awk -v own="$own" \
    'NR > 1 && $1 != own && $1 !~ /^\/(usr\/lib|System)\// { print $1 }'
}

# Copies what $1 needs, and what that needs in turn, and makes the copy of $1
# at $2 load it from $3, the folder of the libraries as seen from there.
collect() {
  local original=$1 copy=$2 folder=$3 library name source
  for library in $(needs "$original"); do
    name=$(basename "$library")
    case $library in
      # Only used by libraries that belong together and share a folder.
      @*) source=$(dirname "$original")/$name ;;
      *) source=$(realpath "$library") ;;
    esac
    if [ ! -e "$libraries/$name" ]; then
      cp "$source" "$libraries/$name"
      chmod u+w "$libraries/$name"
      install_name_tool -id "@loader_path/$name" "$libraries/$name"
      collect "$(realpath "$source")" "$libraries/$name" @loader_path
    fi
    # It warns that this breaks the signature; a new one is made below.
    install_name_tool -change "$library" "$folder/$name" "$copy"
  done
}
collect target/Ferrofin.app/Contents/MacOS/ferrofin "$program" @executable_path/../Frameworks

# Anything still loaded from elsewhere would only be missed on other Macs.
for file in "$program" "$libraries"/*; do
  for library in $(needs "$file"); do
    if [ ! -e "$libraries/$(basename "$library")" ] ||
      [[ $library != @loader_path/* && $library != @executable_path/* ]]; then
      echo "$file still needs $library" >&2
      exit 1
    fi
  done
done

# The app needs the newest macOS that any of its parts needs.
minimum=$(for file in "$program" "$libraries"/*; do
  vtool -show-build "$file" | awk '$1 == "minos" || $1 == "version" { print $2; exit }'
done | sort -V | tail -1)
plutil -replace LSMinimumSystemVersion -string "$minimum" "$app/Contents/Info.plist"

# Not signed by a known developer, so macOS asks before the first start.
codesign --force --sign - "$libraries"/*
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"

ln -s /Applications "$root/Applications"
image=target/Ferrofin-macos-$(uname -m).dmg
hdiutil create -quiet -ov -volname Ferrofin -srcfolder "$root" -format ULFO "$image"
echo "$image  (macOS $minimum or later)"
