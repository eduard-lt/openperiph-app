# Windows release packages (PLAN.md Phase 10): the MSI and the portable zip.
#   pwsh scripts/package-windows.ps1 [-Version 0.1.0] [-NoBuild]
# Writes dist/OpenPeriph-<version>-x64.msi, dist/OpenPeriph-<version>-x64.zip
# and dist/SHA256SUMS.txt.
#
# Needs the WiX Toolset v5 .NET tool and its Util extension:
#   dotnet tool install --global wix --version 5.0.2
#   wix extension add -g WixToolset.Util.wixext/5.0.2
# (cargo-wix only drives WiX v3, which newer GitHub runners no longer have;
# WiX 6+ adds a maintenance-fee EULA, so v5 is pinned.)

param(
    [string]$Version,   # default: [workspace.package] version in Cargo.toml
    [string]$Bin,       # default: $env:CARGO_TARGET_DIR\release, or target/release
    [string]$Out,       # default: dist/ in the repo
    [switch]$NoBuild    # package binaries that are already built
)

$ErrorActionPreference = "Stop"
$repo = Split-Path -Parent $PSScriptRoot

if (-not $Version) {
    $cargo = Get-Content (Join-Path $repo "Cargo.toml") -Raw
    if ($cargo -notmatch '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"') {
        throw "no [workspace.package] version in Cargo.toml"
    }
    $Version = $Matches[1]
}
$Version = $Version.TrimStart("v")
# MSI versions are numeric major.minor.patch: 1.2.0-rc.1 installs as 1.2.0.
$msiVersion = ($Version -split '[-+]')[0]
if ($msiVersion -notmatch '^\d+\.\d+\.\d+$') { throw "version '$Version' is not semver" }

if (-not $Bin) {
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repo "target" }
    $Bin = Join-Path $target "release"
}
if (-not $Out) { $Out = Join-Path $repo "dist" }
$exes = "openperiphd.exe", "openperiph-ui.exe", "openperiph.exe"

if (-not $NoBuild) {
    cargo build --release -p openperiph-daemon -p openperiph-ui -p openperiph-cli
    if ($LASTEXITCODE) { throw "cargo build failed" }
}
foreach ($e in $exes) {
    if (-not (Test-Path (Join-Path $Bin $e))) { throw "missing $e in $Bin (build first, or drop -NoBuild)" }
}
if (-not (Get-Command wix -ErrorAction SilentlyContinue)) {
    throw "the WiX v5 tool is not installed (see the top of this script)"
}

New-Item -ItemType Directory -Force $Out | Out-Null
$name = "OpenPeriph-$Version-x64"

# ---- MSI ----
$msi = Join-Path $Out "$name.msi"
wix build (Join-Path $repo "packaging\windows\openperiph.wxs") -arch x64 `
    -ext WixToolset.Util.wixext `
    -d "Version=$msiVersion" -d "BinDir=$Bin" -d "RepoDir=$repo" `
    -o $msi
if ($LASTEXITCODE) { throw "wix build failed" }
Remove-Item (Join-Path $Out "$name.wixpdb") -ErrorAction SilentlyContinue

# ---- Portable zip: the three exes and the licences ----
$stage = Join-Path ([System.IO.Path]::GetTempPath()) ("openperiph-zip-" + [guid]::NewGuid())
$root = Join-Path $stage "OpenPeriph"
New-Item -ItemType Directory -Force (Join-Path $root "licenses") | Out-Null
try {
    foreach ($e in $exes) { Copy-Item (Join-Path $Bin $e) $root }
    Copy-Item (Join-Path $repo "LICENSE-MIT") (Join-Path $root "licenses\LICENSE-MIT.txt")
    Copy-Item (Join-Path $repo "LICENSE-APACHE") (Join-Path $root "licenses\LICENSE-APACHE.txt")
    Copy-Item (Join-Path $repo "crates\ui\fonts\LICENSE-Inter.txt") (Join-Path $root "licenses")
    Copy-Item (Join-Path $repo "crates\ui\icons\LICENSE-Lucide.txt") (Join-Path $root "licenses")
    @"
OpenPeriph $Version (portable)

Run openperiphd.exe: the service, with the tray icon. openperiph-ui.exe is the
window, openperiph.exe the command line. Keep the three files together.

Settings, profiles and modules live in %APPDATA%\OpenPeriph, logs in
%LOCALAPPDATA%\OpenPeriph. To remove: turn off "Start with Windows" in the
tray menu, quit, and delete this folder.

Notifications show under PowerShell's name in the portable copy; the MSI
registers OpenPeriph's own.

This build is not code-signed yet, so SmartScreen may say "Windows protected
your PC" on first run: click More info, then Run anyway. To avoid it, right-
click the zip before extracting, Properties, tick Unblock. Check the zip
against SHA256SUMS.txt from the release page first.

https://github.com/eduard-lt/openperiph-app
"@ | Set-Content -Encoding utf8 (Join-Path $root "README.txt")
    $zip = Join-Path $Out "$name.zip"
    Remove-Item $zip -ErrorAction SilentlyContinue
    Compress-Archive -Path $root -DestinationPath $zip
}
finally {
    Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
}

# ---- Checksums (also what the winget manifest needs) ----
$sums = foreach ($f in $msi, $zip) {
    "{0}  {1}" -f (Get-FileHash -Algorithm SHA256 $f).Hash.ToLower(), (Split-Path -Leaf $f)
}
$sums | Set-Content -Encoding ascii (Join-Path $Out "SHA256SUMS.txt")
$sums
