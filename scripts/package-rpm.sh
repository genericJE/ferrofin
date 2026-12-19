#!/bin/bash
# Builds the source package for Fedora, and from it the package itself, in
# target/package/rpm. With --source, only the former. Needs the file from
# scripts/source-tarball.sh, rpm-build and what the spec file asks for.
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
top=$PWD/target/package/rpm
rm -rf "$top"
mkdir -p "$top/SOURCES" "$top/SPECS"
cp "target/package/ferrofin-$version-vendored.tar.xz" "$top/SOURCES/"
sed "s/@VERSION@/$version/" packaging/rpm/ferrofin.spec > "$top/SPECS/ferrofin.spec"

rpmbuild --define "_topdir $top" -bs "$top/SPECS/ferrofin.spec"
if [ "${1-}" != --source ]; then
  rpmbuild --define "_topdir $top" --rebuild "$top"/SRPMS/*.src.rpm
fi
find "$top/SRPMS" "$top/RPMS" -name '*.rpm' 2> /dev/null
