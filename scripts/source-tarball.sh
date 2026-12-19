#!/bin/bash
# Packs the last commit into target/package, twice: as it is, the way GitHub
# packs a tag, and with all crates in vendor/, for the build services that
# have no network. Changes that are not committed are left out.
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
name=ferrofin-$version
out=target/package
rm -rf "$out/$name" "$out/$name.tar.gz" "$out/$name-vendored.tar.xz"
mkdir -p "$out"

git archive --format=tar.gz --prefix="$name/" -o "$out/$name.tar.gz" HEAD
tar -xf "$out/$name.tar.gz" -C "$out"

# cargo prints the settings that make it use the folder.
(
  cd "$out/$name"
  cargo vendor --locked --versioned-dirs vendor > vendor.toml
  { echo; cat vendor.toml; } >> .cargo/config.toml
  rm vendor.toml
)
# The same commit gives the same file, so that Launchpad takes it again
# for another Ubuntu.
tar -C "$out" --sort=name --owner=0 --group=0 --numeric-owner \
  --mtime="@$(git log -1 --format=%ct)" -cf - "$name" | xz -T0 > "$out/$name-vendored.tar.xz"
rm -rf "${out:?}/$name"
ls -l "$out/$name.tar.gz" "$out/$name-vendored.tar.xz"
