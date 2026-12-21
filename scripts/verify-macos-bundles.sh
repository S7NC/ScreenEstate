#!/usr/bin/env bash
set -euo pipefail

bundle_dir=${1:?Usage: verify-macos-bundles.sh bundle-directory archive-filename}
archive_name=${2:?Usage: verify-macos-bundles.sh bundle-directory archive-filename}
archive="$bundle_dir/macos/$archive_name"
app_name='Screen Estate.app'
codesign --verify --deep --strict --verbose=4 "$bundle_dir/macos/$app_name"

if [ ! -f "$archive" ]; then
  printf 'Missing macOS distribution archive: %s\n' "$archive" >&2
  exit 1
fi

shopt -s nullglob
dmgs=("$bundle_dir"/dmg/*.dmg)
if [ "${#dmgs[@]}" -ne 1 ]; then
  printf 'Expected exactly one DMG, found %s.\n' "${#dmgs[@]}" >&2
  exit 1
fi

work=$(mktemp -d)
mounted=false
cleanup() {
  if [ "$mounted" = true ]; then
    hdiutil detach "$work/dmg" > /dev/null || return
  fi
  rm -rf "$work"
}
trap cleanup EXIT

# Check the shipped containers, not just the app left in the build directory.
mkdir "$work/archive"
tar -xzf "$archive" -C "$work/archive"
codesign --verify --deep --strict --verbose=4 "$work/archive/$app_name"

hdiutil verify "${dmgs[0]}"
hdiutil attach -readonly -nobrowse -mountpoint "$work/dmg" "${dmgs[0]}"
mounted=true
codesign --verify --deep --strict --verbose=4 "$work/dmg/$app_name"
printf '%s\n' 'macOS bundle signatures and package integrity verified; Gatekeeper trust requires Developer ID signing and notarization.'
