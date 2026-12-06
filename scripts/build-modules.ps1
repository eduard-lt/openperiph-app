# Build every WASM module in modules/ (the folders with a module.toml) and
# put it next to the binaries, where the service and CLI find bundled modules:
#   <Bin>\modules\<id>\module.toml
#   <Bin>\modules\<id>\module.wasm
#
#   rustup target add wasm32-wasip2   (once)
#   pwsh scripts/build-modules.ps1                  # into <target>\release
#   pwsh scripts/build-modules.ps1 -Bin target\debug
#
# <target> is $env:CARGO_TARGET_DIR when it is set, otherwise target.

param([string]$Bin)

$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
Push-Location $root
try {
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "target" }
    if (-not $Bin) { $Bin = Join-Path $target "release" }
    $out = Join-Path $Bin "modules"
    foreach ($toml in Get-ChildItem modules -Filter module.toml -Recurse -Depth 1) {
        $dir = $toml.Directory
        $package = (Select-String -Path (Join-Path $dir "Cargo.toml") -Pattern '^name\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
        $id = (Select-String -Path $toml.FullName -Pattern '^id\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
        # A 64 KB stack instead of Rust's default 1 MB: each device's store
        # commits its module's initial memory, stack included.
        cargo rustc --release --target wasm32-wasip2 --crate-type cdylib -p $package -- -C link-arg=-zstack-size=65536
        if ($LASTEXITCODE) { throw "building $package failed" }
        $wasm = Join-Path $target "wasm32-wasip2/release/$($package -replace '-', '_').wasm"
        $dest = Join-Path $out $id
        New-Item -ItemType Directory -Force $dest | Out-Null
        Copy-Item $toml.FullName (Join-Path $dest "module.toml")
        Copy-Item $wasm (Join-Path $dest "module.wasm")
        "{0,-16} {1,8:N0} KB  -> {2}" -f $id, ((Get-Item $wasm).Length / 1KB), $dest
    }
}
finally { Pop-Location }
