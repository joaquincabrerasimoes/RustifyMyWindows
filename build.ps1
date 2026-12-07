# Builds every app and official plugin in release, then the installer that embeds them, and copies the installer to
# dist\rustify-my-windows.exe.
#
#   .\build.ps1            build everything
#   .\build.ps1 -Test      also run every project's tests (release)
param([switch]$Test)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot

# Rusty Explorer embeds its Open / Save As DLL (64-bit and 32-bit, for both kinds of apps),
# so that is built first.
Write-Host "== rusty-explorer\filedialog (x64, x86)" -ForegroundColor Cyan
rustup target add x86_64-pc-windows-msvc i686-pc-windows-msvc | Out-Null
Push-Location "$root\apps\rusty-explorer\filedialog"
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
# plugins\sdk is source included by each plugin), then the installer
$cargoDirs = { param($d) @(Get-ChildItem $d -Directory | Where-Object { Test-Path "$($_.FullName)\Cargo.toml" }) }
$projects = (& $cargoDirs "$root\apps") + (& $cargoDirs "$root\plugins") + @(Get-Item "$root\installer")
foreach ($p in $projects) {
    Write-Host "== $($p.Name)" -ForegroundColor Cyan
    Push-Location $p.FullName
    try {
        cargo build --release
        if ($LASTEXITCODE) { throw "cargo build failed in $($p.Name)" }
        if ($Test) {
            cargo test --release
            if ($LASTEXITCODE) { throw "cargo test failed in $($p.Name)" }
        }
    } finally { Pop-Location }
}

New-Item -ItemType Directory -Force "$root\dist" | Out-Null
Copy-Item "$root\installer\target\release\rustify-my-windows.exe" "$root\dist\" -Force
Write-Host "Installer: $root\dist\rustify-my-windows.exe" -ForegroundColor Green
