#!/bin/bash
# Builds Ferrofin.app and installs it into /Applications with Homebrew.
# Run it again to install a newer build.
#
# The cask goes into a tap that only exists on this Mac, as the app is
# built here and not published anywhere.
set -euo pipefail
cd "$(dirname "$0")/.."

scripts/bundle-macos.sh
app=target/Ferrofin.app
version=$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")
archive=$PWD/target/Ferrofin-$version.zip
rm -f "$archive"
ditto -c -k --keepParent "$app" "$archive"

tap=ferrofin/local
taps=$(brew --repository)/Library/Taps
[ -d "$taps/ferrofin/homebrew-local" ] || brew tap-new --no-git "$tap"
mkdir -p "$taps/ferrofin/homebrew-local/Casks"
cat > "$taps/ferrofin/homebrew-local/Casks/ferrofin.rb" <<CASK
cask "ferrofin" do
  version "$version"
  sha256 "$(shasum -a 256 "$archive" | cut -d ' ' -f 1)"

  url "file://$archive"
  name "Ferrofin"
  desc "Desktop client for Jellyfin"
  homepage "https://github.com/genericJE/ferrofin"

  depends_on arch: :$(uname -m)
  depends_on formula: "mpv"

  app "Ferrofin.app"
end
CASK

# The same version may have been built anew, which `upgrade` would skip.
if brew list --cask ferrofin >/dev/null 2>&1; then
  brew reinstall --cask "$tap/ferrofin"
else
  brew install --cask "$tap/ferrofin"
fi
