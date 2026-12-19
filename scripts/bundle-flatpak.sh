#!/bin/bash
# Builds target/Ferrofin-linux-<arch>.flatpak, for the kind of processor this
# computer has. With --install, the app is also installed for this user.
#
# Needs flatpak and flatpak-builder; the latter may be the one from Flathub
# (`flatpak install flathub org.flatpak.Builder`). What else the build needs
# is downloaded from Flathub.
set -euo pipefail
cd "$(dirname "$0")/.."

id=io.github.genericje.ferrofin
flathub=https://dl.flathub.org/repo/flathub.flatpakrepo
install=()
case "${1-}" in
  --install) install=(--install) ;;
  "") ;;
  *) echo "usage: $0 [--install]" >&2; exit 2 ;;
esac

if command -v flatpak-builder > /dev/null; then
  builder=(flatpak-builder)
else
  builder=(flatpak run org.flatpak.Builder)
fi

# The files are named as those for Windows and macOS are.
case "$(flatpak --default-arch)" in
  x86_64) arch=x64 ;;
  aarch64) arch=arm64 ;;
  *) arch=$(flatpak --default-arch) ;;
esac

flatpak remote-add --user --if-not-exists flathub "$flathub"
root=target/flatpak
"${builder[@]}" --user --force-clean --disable-rofiles-fuse \
  --install-deps-from=flathub --state-dir="$root/state" --repo="$root/repo" \
  "${install[@]}" "$root/build" "flatpak/$id.yml"

# With the address of Flathub inside, installing the file also gets the
# runtime from there.
bundle=target/Ferrofin-linux-$arch.flatpak
flatpak build-bundle --runtime-repo="$flathub" "$root/repo" "$bundle" "$id"
echo "$bundle"
