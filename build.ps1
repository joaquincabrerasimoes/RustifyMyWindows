# Builds every app and official plugin in release, then the installer that embeds them, and copies the installer to
# dist\rustify-my-windows.exe. dist\release has the files of a GitHub release: the installer, each app and plugin on
# its own, and their index.
#
#   .\build.ps1            build everything
#   .\build.ps1 -Test      also run every project's tests (release)
#   .\build.ps1 -Online    only the online installer -> dist\online (it has a release of its own, see online\)
param([switch]$Test, [switch]$Online)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot

if ($Online) {
    Push-Location "$root\online"
    try {
        cargo build --release
        if ($LASTEXITCODE) { throw "cargo build failed in online" }
        $exe = "$root\online\target\release\rustify-my-windows-online.exe"
        if ([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($exe)) -match 'VCRUNTIME140') { throw "$exe needs VCRUNTIME140.dll" }
        if ($Test) {
            cargo test --release
            if ($LASTEXITCODE) { throw "cargo test failed in online" }
        }
    } finally { Pop-Location }
    New-Item -ItemType Directory -Force "$root\dist\online" | Out-Null
    Copy-Item $exe "$root\dist\online\" -Force
    Write-Host "Online installer: $root\dist\online\rustify-my-windows-online.exe" -ForegroundColor Green
    return
}

# Rusty Explorer embeds its Open / Save As DLL (64-bit and 32-bit, for both kinds of apps),
# so that is built first.
Write-Host "== Rusty Explorer\filedialog (x64, x86)" -ForegroundColor Cyan
rustup target add x86_64-pc-windows-msvc i686-pc-windows-msvc | Out-Null
Push-Location "$root\apps\Rusty Explorer\filedialog"
try {
    foreach ($t in 'x86_64-pc-windows-msvc', 'i686-pc-windows-msvc') {
        cargo build --release --target $t
        if ($LASTEXITCODE) { throw "cargo build failed for filedialog ($t)" }
    }
    if ($Test) {
        cargo test --release --target x86_64-pc-windows-msvc
        if ($LASTEXITCODE) { throw "cargo test failed in filedialog" }
    }
} finally { Pop-Location }

# apps, then the official plugins (plugins\<id>, embedded by the installer with Rusty Explorer;
# plugins\sdk is source included by each plugin), then the installer without anything inside, which is what stays on
# the PC (updater), and the installer
$cargoDirs = { param($d) @(Get-ChildItem $d -Directory | Where-Object { Test-Path "$($_.FullName)\Cargo.toml" }) }
$projects = (& $cargoDirs "$root\apps") + (& $cargoDirs "$root\plugins") + @(Get-Item "$root\updater", "$root\installer")
foreach ($p in $projects) {
    Write-Host "== $($p.Name)" -ForegroundColor Cyan
    Push-Location $p.FullName
    try {
        cargo build --release
        if ($LASTEXITCODE) { throw "cargo build failed in $($p.Name)" }
        # .cargo\config.toml builds the C runtime in; a clean Windows doesn't have the DLL
        $id = [regex]::Match((Get-Content Cargo.toml -Raw), '(?m)^name\s*=\s*"([^"]+)"').Groups[1].Value
        foreach ($f in "$id.exe", "$($id -replace '-', '_').dll", "$id.dll") {
            $f = "$($p.FullName)\target\release\$f"
            if ((Test-Path $f) -and [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($f)) -match 'VCRUNTIME140') { throw "$f needs VCRUNTIME140.dll" }
        }
        if ($Test) {
            cargo test --release
            if ($LASTEXITCODE) { throw "cargo test failed in $($p.Name)" }
        }
    } finally { Pop-Location }
}

New-Item -ItemType Directory -Force "$root\dist" | Out-Null
Copy-Item "$root\installer\target\release\rustify-my-windows.exe" "$root\dist\" -Force
# one installer, always under the same name
Get-ChildItem "$root\dist" -Filter 'rustify-my-windows*.exe' | Where-Object Name -ne 'rustify-my-windows.exe' | Remove-Item -Force
# what the release on GitHub is made of
$release = "$root\dist\release"
if (Test-Path $release) { Remove-Item "$release\*" -Recurse -Force }
$p = Start-Process "$root\dist\rustify-my-windows.exe" -ArgumentList '--release-files', "`"$release`"" -Wait -PassThru
if ($p.ExitCode) { throw "the installer couldn't write the files of the release" }
Copy-Item "$root\dist\rustify-my-windows.exe", "$root\CHANGELOG.md" $release -Force
Write-Host "Installer: $root\dist\rustify-my-windows.exe" -ForegroundColor Green
