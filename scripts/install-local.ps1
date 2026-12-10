# Dev install: build release and put it where the MSI installs, then restart.
#   pwsh scripts/install-local.ps1 [-NoBuild]
# Stops the running service and window, copies openperiphd.exe,
# openperiph-ui.exe and openperiph.exe to %LOCALAPPDATA%\Programs\OpenPeriph
# and starts the service again. The service rewrites its "Start at login"
# entry to this path when that is on. Settings in %APPDATA%\OpenPeriph are
# left alone. Over an MSI install this swaps the files only; uninstalling
# the MSI still removes them.

param(
    [string]$Bin,                                                   # default: $env:CARGO_TARGET_DIR\release, or target/release
    [string]$Dest = (Join-Path $env:LOCALAPPDATA "Programs\OpenPeriph"),
    [switch]$NoBuild
)

$ErrorActionPreference = "Stop"
$repo = Split-Path -Parent $PSScriptRoot
if (-not $Bin) {
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repo "target" }
    $Bin = Join-Path $target "release"
}
$exes = "openperiphd.exe", "openperiph-ui.exe", "openperiph.exe"

if (-not $NoBuild) {
    Push-Location $repo
    try { cargo build --release -p openperiph-daemon -p openperiph-ui -p openperiph-cli }
    finally { Pop-Location }
    if ($LASTEXITCODE) { throw "cargo build failed" }
}
foreach ($e in $exes) {
    if (-not (Test-Path (Join-Path $Bin $e))) { throw "missing $e in $Bin" }
}

# Stop whatever runs from anywhere: only one service may run (instance lock).
# Also under the 8.3 short name: a window started as OPENPE~1.EXE has that
# process name, would stay open, and every later launch would hand over to
# that old window instead of the new build.
$running = @(Get-Process -ErrorAction SilentlyContinue | Where-Object {
    $_.Name -in "openperiphd", "openperiph-ui" -or $_.Name -like "OPENPE~*"
})
foreach ($p in $running) {
    "stopping $($p.Name) ($($p.Id)) $($p.Path)"
    Stop-Process -Id $p.Id -Force
}
$running | ForEach-Object { $_.WaitForExit(5000) | Out-Null }

New-Item -ItemType Directory -Force $Dest | Out-Null
foreach ($e in $exes) { Copy-Item -Force (Join-Path $Bin $e) $Dest }
"installed to $Dest"

Start-Process -FilePath (Join-Path $Dest "openperiphd.exe") -WorkingDirectory $Dest
"started $(Join-Path $Dest 'openperiphd.exe')"
