# Fill the winget manifest templates (packaging/winget) from a built MSI.
#   pwsh scripts/winget-manifest.ps1 -Msi dist/OpenPeriph-0.1.0-x64.msi [-Out dist/winget]
# The result goes into a winget-pkgs pull request under
# manifests/o/OpenPeriph/OpenPeriph/<version>/ (not submitted yet: PLAN.md Phase 10).

param(
    [Parameter(Mandatory)][string]$Msi,
    [string]$Version,   # default: the MSI's file name (OpenPeriph-<version>-x64.msi)
    [string]$Out        # default: winget/ next to the MSI
)

$ErrorActionPreference = "Stop"
$repo = Split-Path -Parent $PSScriptRoot
$Msi = (Resolve-Path $Msi).Path

if (-not $Version) {
    if ((Split-Path -Leaf $Msi) -notmatch '^OpenPeriph-(.+)-x64\.msi$') { throw "pass -Version" }
    $Version = $Matches[1]
}
if (-not $Out) { $Out = Join-Path (Split-Path -Parent $Msi) "winget" }

# ProductCode from the MSI's Property table (WiX makes a new one per build).
function Get-MsiProperty([string]$path, [string]$name) {
    $installer = New-Object -ComObject WindowsInstaller.Installer
    $db = $installer.GetType().InvokeMember("OpenDatabase", "InvokeMethod", $null, $installer, @($path, 0))
    $view = $db.GetType().InvokeMember("OpenView", "InvokeMethod", $null, $db,
        @("SELECT Value FROM Property WHERE Property = '$name'"))
    $view.GetType().InvokeMember("Execute", "InvokeMethod", $null, $view, $null) | Out-Null
    $record = $view.GetType().InvokeMember("Fetch", "InvokeMethod", $null, $view, $null)
    $value = $record.GetType().InvokeMember("StringData", "GetProperty", $null, $record, 1)
    $view.GetType().InvokeMember("Close", "InvokeMethod", $null, $view, $null) | Out-Null
    [System.Runtime.InteropServices.Marshal]::ReleaseComObject($db) | Out-Null
    $value
}

$values = @{
    "{{VERSION}}"      = $Version
    "{{MSI_SHA256}}"   = (Get-FileHash -Algorithm SHA256 $Msi).Hash
    "{{PRODUCT_CODE}}" = Get-MsiProperty $Msi "ProductCode"
    "{{RELEASE_DATE}}" = (Get-Date).ToUniversalTime().ToString("yyyy-MM-dd")
}

New-Item -ItemType Directory -Force $Out | Out-Null
foreach ($t in Get-ChildItem (Join-Path $repo "packaging\winget\*.yaml")) {
    $text = Get-Content $t.FullName -Raw
    foreach ($k in $values.Keys) { $text = $text.Replace($k, $values[$k]) }
    if ($text -match '\{\{[A-Z_]+\}\}') { throw "unfilled placeholder in $($t.Name): $($Matches[0])" }
    $text = $text -replace '(?m)^# Filled from a release.*\r?\n', ''
    Set-Content -NoNewline -Encoding utf8 (Join-Path $Out $t.Name) $text
}
Get-ChildItem $Out | ForEach-Object { $_.FullName }
