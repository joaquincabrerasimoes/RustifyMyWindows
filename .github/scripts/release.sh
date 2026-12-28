#!/usr/bin/env bash
# Publish the GitHub release rustify-my-windows-v<version>, unless that version has one: the installer,
# every app and plugin as single files, and their index (packages.json), which the updates are read from
# (installer/src/index.rs, installer/src/update.rs). Versions with a pre-release part (0.7.0-beta) become
# pre-releases. The notes are the version's section of CHANGELOG.md.
#   release.sh <folder made by build.ps1: dist/release>
set -euo pipefail
dir="$1"

version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' installer/Cargo.toml | head -n1 | tr -d '\r')
tag="rustify-my-windows-v$version"
state=$(gh release view "$tag" --json isDraft --jq .isDraft 2>/dev/null || true)
if [[ "$state" == false ]]; then
  echo "$tag: already released"
  exit 0
fi
[[ "$state" == true ]] && gh release delete "$tag" --yes # a run that failed half way

test -f "$dir/packages.json" && test -f "$dir/rustify-my-windows.exe"
grep -qF "\"version\":\"$version\"" "$dir/packages.json"
section=$(tr -d '\r' <CHANGELOG.md | awk -v v="$version" '/^## /{on = ($2 == v); next} on')
if [[ -z "$section" ]]; then
  echo "CHANGELOG.md has no section for $version" >&2
  exit 1
fi

{
  echo "**To install**, download and run **rustify-my-windows.exe**: it has every app and plugin inside, lets you pick which ones to install, and makes a System Restore point before each change. The other files are the same apps and plugins one by one: installed copies update themselves with them."
  echo
  echo "Rusty Explorer replaces the whole desktop and is still in development: expect bugs and crashes."
  echo
  echo "## Changes"
  echo "$section"
  echo
  echo "## What is inside"
  jq -r '.packages[] | select(.kind != "manager") | "- \(.name) \(.version)" + (if .kind == "plugin" then " (plugin)" else "" end)' "$dir/packages.json"
} >notes.md

flags=()
if [[ "$version" == *-* ]]; then
  flags+=(--prerelease)
fi
# a draft until every file is there: installed copies must never see half a release
gh release create "$tag" "$dir"/* --draft --title "Rustify My Windows $version" --notes-file notes.md --target "$GITHUB_SHA" "${flags[@]}"
gh release edit "$tag" --draft=false
