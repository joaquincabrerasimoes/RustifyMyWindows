#!/usr/bin/env bash
# Publish a GitHub release for every project whose Cargo.toml version has no release yet.
#   release.sh <folder with the built files>
# Tag: <id>-v<version>. Versions with a pre-release part (0.1.0-alpha) become pre-releases.
set -euo pipefail
out="$1"

# id | Cargo.toml folder | display name | files
projects=(
  "rusty-explorer|apps/rusty-explorer|Rusty Explorer|rusty-explorer.exe rusty_explorer.pdb"
  "rusty-taskmanager|apps/rusty-taskmanager|Rusty Task Manager|rusty-taskmanager.exe rusty_taskmanager.pdb"
  "rustify-my-windows|installer|Rustify My Windows installer|rustify-my-windows.exe"
)

for p in "${projects[@]}"; do
  IFS='|' read -r id dir name files <<<"$p"
  version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$dir/Cargo.toml" | head -n1)
  tag="$id-v$version"
  if gh release view "$tag" >/dev/null 2>&1; then
    echo "$tag: already released"
    continue
  fi

  assets=()
  for f in $files; do
    [ -f "$out/$f" ] && assets+=("$out/$f")
  done
  if [ ${#assets[@]} -eq 0 ]; then
    echo "$tag: no files built, skipped"
    continue
  fi

  # changes since this project's previous release
  prev=$(git tag --list "$id-v*" --sort=-creatordate | head -n1 || true)
  range=${prev:+$prev..HEAD}
  notes=$(git log --format='- %s' ${range:-HEAD} -- "$dir" | head -n 50)
  stage=""
  flags=()
  if [[ "$version" == *-* ]]; then
    stage=" (${version#*-})"
    flags+=(--prerelease)
  fi
  if [ "$id" = "rustify-my-windows" ]; then
    body="Install with **rustify-my-windows.exe**: it includes every app, lets you pick which ones to install, and makes a System Restore point before each change. Installed copies check these releases for updates."
  else
    body="Installed and updated by the Rustify My Windows installer. \`$(echo $files | cut -d' ' -f1)\` is the program; the \`.pdb\` makes its crash logs readable."
  fi
  if [ "$id" = "rusty-explorer" ]; then
    body="$body"$'\n\n'"**Alpha**: the least stable of the apps."
  fi
  printf '%s\n\n### Changes\n%s\n' "$body" "${notes:-- First release}" >notes.md

  echo "$tag: publishing ${assets[*]}"
  gh release create "$tag" "${assets[@]}" --title "$name $version$stage" --notes-file notes.md --target "$GITHUB_SHA" "${flags[@]}"
done
