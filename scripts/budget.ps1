# Resource budget check (PLAN.md > Resource budgets). Windows, release build:
#   cargo build --release -p openperiph-daemon -p openperiph-ui
#   pwsh scripts/budget.ps1
# Exits non-zero if a budget is broken. Runs the service against a throwaway
# OPENPERIPH_HOME so it never touches the user's settings.

param(
    [string]$Bin,   # default: $env:CARGO_TARGET_DIR\release, or target/release
    [int]$SettleSeconds = 8,
    [int]$IdleSeconds = 20
)

$ErrorActionPreference = "Stop"
if (-not $Bin) {
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "target" }
    $Bin = Join-Path $target "release"
}
$failures = @()
function Check([string]$what, [double]$value, [double]$limit, [string]$unit) {
    $ok = $value -lt $limit
    $mark = if ($ok) { "ok  " } else { "FAIL" }
    "{0}  {1,-38} {2,9:N2} {3}  (budget < {4} {3})" -f $mark, $what, $value, $unit, $limit
    if (-not $ok) { $script:failures += $what }
}

function PrivateMB($p) { $p.Refresh(); $p.PrivateMemorySize64 / 1MB }

$daemon = Join-Path $Bin "openperiphd.exe"
$ui = Join-Path $Bin "openperiph-ui.exe"

# ---- Binary sizes ----
Check "service binary" ((Get-Item $daemon).Length / 1MB) 8 "MB"
"info  {0,-38} {1,9:N2} MB" -f "UI binary", ((Get-Item $ui).Length / 1MB)

# ---- Service idle ----
$opHome = Join-Path ([System.IO.Path]::GetTempPath()) ("openperiph-budget-" + [guid]::NewGuid())
New-Item -ItemType Directory -Force $opHome | Out-Null
$env:OPENPERIPH_HOME = $opHome
# Its own pipe, so a service already running on this PC doesn't interfere.
$env:OPENPERIPH_PIPE = "openperiph-budget-" + $PID
$svc = Start-Process -FilePath $daemon -PassThru
try {
    Start-Sleep -Seconds $SettleSeconds
    if ($svc.HasExited) { throw "the service exited early (code $($svc.ExitCode))" }
    $svc.Refresh()
    $cpu0 = $svc.TotalProcessorTime.TotalSeconds
    $t0 = Get-Date
    Start-Sleep -Seconds $IdleSeconds
    $svc.Refresh()
    $cpu = ($svc.TotalProcessorTime.TotalSeconds - $cpu0) / ((Get-Date) - $t0).TotalSeconds * 100
    $idle = PrivateMB $svc
    Check "service idle private memory" $idle 10 "MB"
    Check "service idle CPU (average)" $cpu 0.1 "%"
    "info  {0,-38} {1,9}" -f "service threads", $svc.Threads.Count

    # ---- UI open, then closed ----
    $win = Start-Process -FilePath $ui -PassThru
    Start-Sleep -Seconds 5
    if ($win.HasExited) { throw "the UI exited early (code $($win.ExitCode))" }
    $uiMB = PrivateMB $win
    Check "UI open private memory" $uiMB 60 "MB"
    "info  {0,-38} {1,9:N2} MB" -f "UI open working set", ($win.WorkingSet64 / 1MB)
    "info  {0,-38} {1,9:N2} MB" -f "service with the UI connected", (PrivateMB $svc)

    # Close it like the user would (the window's close button).
    $win.Refresh()
    if ($win.MainWindowHandle -ne [IntPtr]::Zero) { $null = $win.CloseMainWindow() }
    if (-not $win.WaitForExit(5000)) { $win.Kill(); $failures += "UI did not exit when its window closed" ; "FAIL  UI did not exit when its window closed" }
    else { "ok    UI process exited when its window closed" }
    Start-Sleep -Seconds 2
    $after = PrivateMB $svc
    Check "service memory after the UI closed" $after ($idle + 1) "MB"
}
finally {
    if (-not $svc.HasExited) { Stop-Process -Id $svc.Id -Force }
    Remove-Item -Recurse -Force $opHome -ErrorAction SilentlyContinue
}

if ($failures.Count) { "`nOver budget: " + ($failures -join ", "); exit 1 }
"`nAll budgets met."
