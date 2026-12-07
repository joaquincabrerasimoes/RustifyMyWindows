# Builds every app in release, then the installer that embeds them, and copies the installer to
# dist\rustify-my-windows.exe.
#
#   .\build.ps1            build everything
#   .\build.ps1 -Test      also run every project's tests (release)
param([switch]$Test)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot

if (-not (Test-Path "$root\apps\rusty-explorer\Cargo.toml")) {
    git -C $root submodule update --init --recursive
}

$projects = @(Get-ChildItem "$root\apps" -Directory | Where-Object { Test-Path "$($_.FullName)\Cargo.toml" }) + @(Get-Item "$root\installer")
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
