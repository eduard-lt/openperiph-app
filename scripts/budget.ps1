# Resource budget check (PLAN.md > Resource budgets). Windows, release build:
#   cargo build --release -p openperiph-daemon -p openperiph-ui
#   pwsh scripts/budget.ps1
# Exits non-zero if a budget is broken. Runs the service against a throwaway
# OPENPERIPH_HOME so it never touches the user's settings.

param(
    [string]$Bin,   # default: $env:CARGO_TARGET_DIR\release, or target/release
    [int]$SettleSeconds = 8,
    [int]$IdleSeconds = 20,
    [int]$TopThreads = 8   # busiest service threads listed after the idle check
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

# Idle CPU from cycle counts. Process.TotalProcessorTime is charged in whole
# clock ticks (15.6 ms), so over 20 s one tick is already 0.08 % and the
# 0.1 % budget can't be told from noise. QueryProcessCycleTime and
# QueryThreadCycleTime count the cycles really used; they are converted to
# time with the processor's nominal frequency (the cycle counter runs at it).
Add-Type -Namespace OpenPeriph -Name Cycles -MemberDefinition @'
[DllImport("kernel32.dll", SetLastError = true)]
public static extern bool QueryProcessCycleTime(IntPtr process, out ulong cycles);
[DllImport("kernel32.dll", SetLastError = true)]
public static extern bool QueryThreadCycleTime(IntPtr thread, out ulong cycles);
[DllImport("kernel32.dll", SetLastError = true)]
public static extern IntPtr OpenThread(uint access, bool inherit, uint id);
[DllImport("kernel32.dll")]
public static extern bool CloseHandle(IntPtr h);
[DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
public static extern int GetThreadDescription(IntPtr thread, out IntPtr description);
[DllImport("kernel32.dll")]
public static extern IntPtr LocalFree(IntPtr mem);
'@
# Read with the .NET API: Get-ItemProperty fails on this key on some machines
# (a binary value it can't convert).
$mhz = [Microsoft.Win32.Registry]::GetValue("HKEY_LOCAL_MACHINE\HARDWARE\DESCRIPTION\System\CentralProcessor\0", "~MHz", 0)
if (-not $mhz) { $mhz = (Get-CimInstance Win32_Processor | Select-Object -First 1).MaxClockSpeed }
if (-not $mhz) { throw "processor frequency unknown" }
$cpuHz = [double]$mhz * 1e6

function ProcessCycles($p) {
    [uint64]$c = 0
    if (-not [OpenPeriph.Cycles]::QueryProcessCycleTime($p.Handle, [ref]$c)) { throw "QueryProcessCycleTime failed" }
    $c
}

# Cycles and name of each thread of the process, by thread id.
function ThreadCycles($p) {
    $THREAD_QUERY_LIMITED_INFORMATION = 0x0800
    $out = @{}
    $p.Refresh()
    foreach ($t in $p.Threads) {
        $h = [OpenPeriph.Cycles]::OpenThread($THREAD_QUERY_LIMITED_INFORMATION, $false, [uint32]$t.Id)
        if ($h -eq [IntPtr]::Zero) { continue }
        try {
            [uint64]$c = 0
            if (-not [OpenPeriph.Cycles]::QueryThreadCycleTime($h, [ref]$c)) { continue }
            $name = ""
            $d = [IntPtr]::Zero
            if ([OpenPeriph.Cycles]::GetThreadDescription($h, [ref]$d) -ge 0 -and $d -ne [IntPtr]::Zero) {
                $name = [Runtime.InteropServices.Marshal]::PtrToStringUni($d)
                $null = [OpenPeriph.Cycles]::LocalFree($d)
            }
            if (-not $name) { $name = "(unnamed)" }
            $out[$t.Id] = [pscustomobject]@{ Name = $name; Cycles = $c }
        }
        finally { $null = [OpenPeriph.Cycles]::CloseHandle($h) }
    }
    $out
}

$daemon = Join-Path $Bin "openperiphd.exe"
$ui = Join-Path $Bin "openperiph-ui.exe"

# ---- Binary sizes ----
Check "service binary" ((Get-Item $daemon).Length / 1MB) 8 "MB"
"info  {0,-38} {1,9:N2} MB" -f "UI binary", ((Get-Item $ui).Length / 1MB)

# ---- Service idle ----
$opHome = Join-Path ([System.IO.Path]::GetTempPath()) ("openperiph-budget-" + [guid]::NewGuid())
New-Item -ItemType Directory -Force $opHome | Out-Null
# Onboarding already done: otherwise the service opens the first-run window,
# which connects to it and asks for devices while the idle figure is taken.
[IO.File]::WriteAllText((Join-Path $opHome "config.toml"), "onboarded = true`n")
$env:OPENPERIPH_HOME = $opHome
# Its own pipe, so a service already running on this PC doesn't interfere.
$env:OPENPERIPH_PIPE = "openperiph-budget-" + $PID
$svc = Start-Process -FilePath $daemon -PassThru
try {
    Start-Sleep -Seconds $SettleSeconds
    if ($svc.HasExited) { throw "the service exited early (code $($svc.ExitCode))" }
    $svc.Refresh()
    $ticks0 = $svc.TotalProcessorTime.TotalSeconds
    $threads0 = ThreadCycles $svc
    $cycles0 = ProcessCycles $svc
    $t0 = Get-Date
    Start-Sleep -Seconds $IdleSeconds
    $cycles1 = ProcessCycles $svc
    $threads1 = ThreadCycles $svc
    $wall = ((Get-Date) - $t0).TotalSeconds
    $svc.Refresh()
    $cpu = ($cycles1 - $cycles0) / $cpuHz / $wall * 100
    $ticks = ($svc.TotalProcessorTime.TotalSeconds - $ticks0) / $wall * 100
    $idle = PrivateMB $svc
    Check "service idle private memory" $idle 10 "MB"
    Check "service idle CPU (average)" $cpu 0.1 "%"
    "info  {0,-38} {1,9:N3} %  (whole clock ticks, coarse)" -f "service idle CPU by Windows' timer", $ticks
    "info  {0,-38} {1,9}" -f "service threads", $svc.Threads.Count
    # Where the idle time went: device-<n>-<module> is one device's thread.
    $rows = foreach ($id in $threads1.Keys) {
        $before = if ($threads0.ContainsKey($id)) { $threads0[$id].Cycles } else { [uint64]0 }
        $used = $threads1[$id].Cycles - $before
        if ($used -gt 0) {
            [pscustomobject]@{ Name = $threads1[$id].Name; Percent = $used / $cpuHz / $wall * 100 }
        }
    }
    $rows | Sort-Object Percent -Descending | Select-Object -First $TopThreads | ForEach-Object {
        "info    thread {0,-31} {1,9:N3} %" -f $_.Name, $_.Percent
    }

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
