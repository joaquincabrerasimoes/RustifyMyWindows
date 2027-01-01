#!/usr/bin/env bash
# Publish a version (installer/Cargo.toml) as two GitHub releases, each only if it isn't there yet:
#   rustify-my-windows-v<version>  the files the updates are read from (installer/src/update.rs):
#                                  every app and plugin on its own, their index and the changelog
#   v<version>                     what people download: only the installer, with everything inside
# The update files go first, and are never the "Latest" one. Installed copies look for them under that tag
# name, so it can't change; the installer is there too, for copies of 0.8.0 and older, which update with it.
# Neither is marked as a pre-release: GitHub doesn't show those on the repository's page.
#   release.sh <folder made by build.ps1: dist/release>
set -euo pipefail
dir="$1"

version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' installer/Cargo.toml | head -n1 | tr -d '\r')

test -f "$dir/packages.json" && test -f "$dir/rustify-my-windows.exe"
grep -qF "\"version\":\"$version\"" "$dir/packages.json"
section=$(tr -d '\r' <CHANGELOG.md | awk -v v="$version" '/^## /{on = ($2 == v); next} on')
if [[ -z "$section" ]]; then
  echo "CHANGELOG.md has no section for $version" >&2
  exit 1
fi

# publish <tag> <title> <notes file> <latest: true|false> <files...>
publish() {
  local tag="$1" title="$2" notes="$3" latest="$4" state
  shift 4
  state=$(gh release view "$tag" --json isDraft --jq .isDraft 2>/dev/null || true)
  if [[ "$state" == false ]]; then
    echo "$tag: already released"
    return
  fi
  if [[ "$state" == true ]]; then
    gh release delete "$tag" --yes # a run that failed half way
  fi
  # a draft until every file is there: nobody must see half a release
  gh release create "$tag" "$@" --draft --title "$title" --notes-file "$notes" --target "$GITHUB_SHA"
  gh release edit "$tag" --draft=false --latest="$latest"
}

cat >updates.md <<END
Nothing to download here by hand: these are the files installed copies update themselves with.

**To install**, get the installer from [Rustify My Windows $version](https://github.com/$GITHUB_REPOSITORY/releases/tag/v$version).
END

# the small installer that gets the newest version by itself has a release of its own (online.yml)
online="online-installer-v$(sed -n 's/^version *= *"\(.*\)"/\1/p' online/Cargo.toml | head -n1 | tr -d '\r')"
[[ $(gh release view "$online" --json isDraft --jq .isDraft 2>/dev/null) == false ]] || online=""

{
  echo "**To install**, download and run **rustify-my-windows.exe**: it has every app and plugin inside, lets you pick which ones to install, and makes a System Restore point before each change."
  echo
  if [[ -n "$online" ]]; then
    echo "The [online installer](https://github.com/$GITHUB_REPOSITORY/releases/tag/$online) is a small program that always gets the newest version, so it is downloaded only once."
    echo
  fi
  echo "Rusty Explorer replaces the whole desktop and is still in development: expect bugs and crashes."
  echo
  echo "## Changes"
  echo "$section"
  echo
  echo "## What is inside"
  jq -r '.packages[] | select(.kind != "manager") | "- \(.name) \(.version)" + (if .kind == "plugin" then " (plugin)" else "" end)' "$dir/packages.json"
} >notes.md

publish "rustify-my-windows-v$version" "Update files $version" updates.md false "$dir"/*
publish "v$version" "Rustify My Windows $version" notes.md true "$dir/rustify-my-windows.exe"
