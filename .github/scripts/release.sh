#!/usr/bin/env bash
# Publish a GitHub release for every project whose Cargo.toml version has no release yet.
#   release.sh <folder with the built files>
# Tag: <id>-v<version>. Versions with a pre-release part (0.1.0-alpha) become pre-releases.
set -euo pipefail
out="$1"

# id | Cargo.toml folder | display name | files
projects=(
  "rusty-explorer|apps/Rusty Explorer|Rusty Explorer|rusty-explorer.exe rusty_explorer.pdb"
  "rusty-taskmanager|apps/Rusty Task Manager|Rusty Task Manager|rusty-taskmanager.exe rusty_taskmanager.pdb"
  "rusty-calculator|apps/Rusty Calculator|Rusty Calculator|rusty-calculator.exe rusty_calculator.pdb"
  "rusty-camera|apps/Rusty Camera|Rusty Camera|rusty-camera.exe rusty_camera.pdb"
  "rusty-photos|apps/Rusty Photos|Rusty Photos|rusty-photos.exe rusty_photos.pdb"
  "rusty-paint|apps/Rusty Paint|Rusty Paint|rusty-paint.exe rusty_paint.pdb"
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
  notes=$(git log --format='- %s' ${range:-HEAD} -- "$dir" "apps/$id" | head -n 50) # apps/<id>: the folder's name before it took the app's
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
    body="$body"$'\n\n'"**Beta**: it replaces the whole desktop, so expect bugs and crashes."
  fi
  printf '%s\n\n### Changes\n%s\n' "$body" "${notes:-- First release}" >notes.md

  echo "$tag: publishing ${assets[*]}"
  gh release create "$tag" "${assets[@]}" --title "$name $version$stage" --notes-file notes.md --target "$GITHUB_SHA" "${flags[@]}"
done

# Official plugins: plugin-<id>-v<version> (version from plugin.ini), assets plugin.ini and the
# entry file, from <out>/plugins/<id>/. Rusty Explorer's Plugins page installs and updates from
# these (apps/Rusty Explorer/src/plugins/catalog.rs).
for ini in plugins/*/plugin.ini; do
  dir=$(dirname "$ini")
  id=$(sed -n 's/^id=\(.*\)/\1/p' "$ini" | head -n1 | tr -d '\r')
  version=$(sed -n 's/^version=\(.*\)/\1/p' "$ini" | head -n1 | tr -d '\r')
  name=$(sed -n 's/^name=\(.*\)/\1/p' "$ini" | head -n1 | tr -d '\r')
  tag="plugin-$id-v$version"
  if gh release view "$tag" >/dev/null 2>&1; then
    echo "$tag: already released"
    continue
  fi
  files=("$out/plugins/$id"/*)
  if [ ! -f "$out/plugins/$id/plugin.ini" ] || [ ${#files[@]} -lt 2 ]; then
    echo "$tag: not built, skipped"
    continue
  fi
  prev=$(git tag --list "plugin-$id-v*" --sort=-creatordate | head -n1 || true)
  range=${prev:+$prev..HEAD}
  notes=$(git log --format='- %s' ${range:-HEAD} -- "$dir" plugins/sdk | head -n 50)
  flags=()
  [[ "$version" == *-* ]] && flags+=(--prerelease)
  printf '%s\n\n### Changes\n%s\n' "Official Rusty Explorer plugin. Install or update it from Settings > Plugins in Rusty Explorer (the installer also includes it)." "${notes:-- First release}" >notes.md
  echo "$tag: publishing ${files[*]}"
  gh release create "$tag" "${files[@]}" --title "$name plugin $version" --notes-file notes.md --target "$GITHUB_SHA" --latest=false "${flags[@]}"
done
