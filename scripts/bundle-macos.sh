#!/bin/bash
# Builds target/Ferrofin.app, a macOS app bundle with the icon.
#
# Playback uses the libmpv that Homebrew installed (`brew install mpv`); it
# is not copied into the bundle, so a Mac without it cannot run the app.
set -euo pipefail
cd "$(dirname "$0")/.."

# The shaders are compiled when the app starts. Doing it here would need
# Apple's Metal Toolchain, a large extra download for Xcode.
cargo build --release --features gpui_platform/runtime_shaders
program=target/release/ferrofin
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

# The oldest macOS that can run it: what the program needs, or libmpv if
# that was built for a newer one.
oldest() { vtool -show-build "$1" | awk '$1 == "minos" { print $2; exit }'; }
libmpv=$(otool -L "$program" | awk '/libmpv/ { print $1; exit }')
minimum=$({ oldest "$program"; [ -z "$libmpv" ] || oldest "$libmpv"; } | sort -V | tail -1)

# Put together next to the final place, so that a failure half-way does
# not leave a broken app there.
app=target/Ferrofin.app
new=target/Ferrofin.app.new
rm -rf "$new"
mkdir -p "$new/Contents/MacOS" "$new/Contents/Resources"
cp "$program" "$new/Contents/MacOS/ferrofin"
cp assets/app-icon/ferrofin.icns "$new/Contents/Resources/"

cat > "$new/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Ferrofin</string>
    <key>CFBundleDisplayName</key><string>Ferrofin</string>
    <key>CFBundleIdentifier</key><string>io.github.genericje.ferrofin</string>
    <key>CFBundleExecutable</key><string>ferrofin</string>
    <key>CFBundleIconFile</key><string>ferrofin</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>$minimum</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.video</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSLocalNetworkUsageDescription</key>
    <string>Ferrofin connects to Jellyfin servers on your network.</string>
    <key>NSDownloadsFolderUsageDescription</key>
    <string>Ferrofin saves films, episodes and music you download there.</string>
</dict>
</plist>
PLIST
plutil -lint -s "$new/Contents/Info.plist"

# Signed for this Mac only; giving the app to others needs a developer
# certificate and notarization.
codesign --force --sign - "$new"

rm -rf "$app"
mv "$new" "$app"
echo "$app  (version $version, macOS $minimum or later)"
