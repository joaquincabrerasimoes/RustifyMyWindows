#!/usr/bin/env bash
# Publish the installer as the GitHub release rustify-my-windows-v<version>, unless that version
# has one. Versions with a pre-release part (0.7.0-beta) become pre-releases.
#   release.sh <rustify-my-windows.exe>
set -euo pipefail
exe="$1"

version_of() { sed -n 's/^version *= *"\(.*\)"/\1/p' "$1/Cargo.toml" | head -n1 | tr -d '\r'; }

version=$(version_of installer)
tag="rustify-my-windows-v$version"
if gh release view "$tag" >/dev/null 2>&1; then
  echo "$tag: already released"
  exit 0
fi

{
  echo "Download and run **rustify-my-windows.exe**: it has every app and plugin inside, lets you pick which ones to install, and makes a System Restore point before each change."
  echo
  echo "Rusty Explorer replaces the whole desktop and is still in development: expect bugs and crashes."
  echo
  echo "### What is inside"
  for d in apps/*/; do echo "- $(basename "$d") $(version_of "$d")"; done
  for ini in plugins/*/plugin.ini; do
    get() { sed -n "s/^$1=//p" "$ini" | head -n1 | tr -d '\r'; }
    echo "- $(get name) plugin $(get version)"
  done
  echo
  echo "### Changes"
  prev=$(git tag --list 'rustify-my-windows-v*' --sort=-creatordate | grep -vxF "$tag" | head -n1 || true)
  git log -n 200 --no-merges --format='- %s' ${prev:+"$prev"..HEAD}
} >notes.md

flags=()
if [[ "$version" == *-* ]]; then
  flags+=(--prerelease)
fi
gh release create "$tag" "$exe" --title "Rustify My Windows $version" --notes-file notes.md --target "$GITHUB_SHA" "${flags[@]}"
