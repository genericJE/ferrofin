#!/bin/bash
# Builds the package for one Ubuntu, such as noble, in target/package/deb.
# With --source, the source package that Launchpad builds from; it is signed
# if DEB_SIGN_KEYID names a key. Needs the file from
# scripts/source-tarball.sh, debhelper and what debian/control asks for.
set -euo pipefail
cd "$(dirname "$0")/.."

series=${1:?usage: $0 <series> [--source]}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
work=target/package/deb/$series
rm -rf "$work"
mkdir -p "$work"
cp "target/package/ferrofin-$version-vendored.tar.xz" "$work/ferrofin_$version.orig.tar.xz"
tar -xf "$work/ferrofin_$version.orig.tar.xz" -C "$work"
cp -r packaging/debian "$work/ferrofin-$version/debian"

# One version for each Ubuntu, as Launchpad takes a version only once.
cat > "$work/ferrofin-$version/debian/changelog" <<CHANGELOG
ferrofin ($version-1~${series}1) $series; urgency=medium

  * Release $version.

 -- ${DEBFULLNAME:-John Eric} <${DEBEMAIL:-genericJE@users.noreply.github.com}>  $(date -R)
CHANGELOG

cd "$work/ferrofin-$version"
if [ "${2-}" = --source ]; then
  # -d: what the build needs does not have to be installed for this.
  if [ -n "${DEB_SIGN_KEYID-}" ]; then
    dpkg-buildpackage -S -sa -d "-k$DEB_SIGN_KEYID"
  else
    dpkg-buildpackage -S -sa -d -us -uc
  fi
else
  dpkg-buildpackage -b -us -uc
fi
ls -l ..
