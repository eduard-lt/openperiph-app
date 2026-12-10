# OpenPeriph

One small, open app for your mice, keyboards, headsets and monitors, from any brand.

Vendor apps (G HUB, Synapse, GG, monitor utilities) use hundreds of MB to show a battery level and change a DPI value. OpenPeriph is a tiny background service written in Rust, with a UI that only runs while its window is open. You install support only for the hardware you own.

> **Status: first release, v0.1.0 (Windows and Linux).** A background service with a tray icon, a settings window that runs only while open, and a CLI. macOS, code signing and screenshots with a generated device list come before v1.0. See [CHANGELOG.md](CHANGELOG.md) and [PLAN.md](PLAN.md).

## Install

Download from the [latest release](https://github.com/eduard-lt/openperiph-app/releases/latest):

- **Windows (x64):** the `.msi` (installs for your user, no admin rights) or the portable `.zip`.
- **Linux (x86_64):** the `.deb` (Ubuntu 24.04+, Debian 13+) or `.rpm` (Fedora), or build the attached AUR `PKGBUILD`. Start the service at login with `systemctl --user enable --now openperiphd`.

### Windows SmartScreen warning

The Windows builds are **not code-signed yet** (signing through [SignPath](https://signpath.org/), free for open source, is pending). Until then Windows doesn't know the publisher, so:

- Your browser may say the file "isn't commonly downloaded". Choose **Keep** (in Edge: **…** › **Keep** › **Show more** › **Keep anyway**).
- Running the MSI, or `openperiphd.exe` from the zip, shows "Windows protected your PC". Click **More info**, check that the file is the one you downloaded, then **Run anyway**. For the zip you can instead right-click it before extracting, **Properties** › tick **Unblock** › **OK**.

To be sure the file is the one this repository built, compare its hash with `SHA256SUMS.txt` from the same release:

```powershell
Get-FileHash .\OpenPeriph-0.1.0-x64.msi   # the SHA256 must match the line in SHA256SUMS.txt
```

Every release file is built by the [release workflow](.github/workflows/release.yml) from the tagged source; nothing is built by hand.

## What works today

| Device type | How | Status |
|---|---|---|
| QMK keyboards with VIA (any brand) | Raw HID, VIA protocol | Layers, keymap editor, macros, lighting (VIA v3 firmware) |
| External monitors (any brand) | DDC/CI | Brightness, contrast |
| Devices with standard HID battery reporting | HID Battery Strength / Battery System usages | Battery level and charging in the tray |
| SteelSeries Arctis Nova 7 | Vendor protocol | Battery, charging, sidetone, mic volume, auto-off |
| Razer Basilisk V3 Pro | Vendor protocol | Battery, charging, DPI and DPI stages, polling rate, lighting |
| Logitech HID++ 2.0 devices (receivers and wired) | Vendor protocol | Name, battery, DPI, lighting; tested on a wired G502 HERO and G610 |
| Corsair, HyperX, others | Vendor modules | Detected and suggested by `scan`; modules planned |

## Build from source

Requires a Rust toolchain (stable) with the WASM target, which the vendor modules are built for. On Linux, install `libudev-dev` first.

Vendor modules aren't part of the app: on first run OpenPeriph scans your devices and offers the ones that fit from the signed [module registry](https://github.com/eduard-lt/openperiph-modules) (Settings › Modules later). To work on the modules themselves, build them next to the binaries instead:

```sh
rustup target add wasm32-wasip2
pwsh scripts/build-modules.ps1 -Bin target/debug   # dev only: vendor modules, next to the binaries
cargo run -p openperiph-cli --            # list supported devices and settings
cargo run -p openperiph-cli -- scan       # every HID device + which module would support it
cargo run -p openperiph-cli -- get 0 layers
cargo run -p openperiph-cli -- set 1 brightness 40
cargo run -p openperiph-cli -- capture 1532:00ab   # record a device's exchanges into fixture files
cargo test --workspace                    # runs without any hardware attached
cargo run -p openperiph-daemon            # the background service (tray icon on Windows)
```

`<dev>` is the index shown by `list` or the full device id.

`OPENPERIPH_REGISTRY` points the app at another registry: an `https://` URL of an `index.json`, or a folder holding one (offline or for testing).

The service keeps its settings in `%APPDATA%\OpenPeriph\config.toml` and its logs in `%LOCALAPPDATA%\OpenPeriph\logs`. Set `OPENPERIPH_LOG=info` for more detail.

## How it's built

- `crates/core`: device model, module API, generic settings schema, HID access with per-module permissions
- `crates/daemon`: `openperiphd`, the background service: tray, battery, hotplug
- `crates/cli`: the `openperiph` command
- `crates/builtin`: the modules both of them run: built-in ones and installed WASM modules
- `crates/registry`: `module.toml`, the registry index, signatures, the downloader (UI only) and the `openperiph-registry` tool the registry's CI builds and signs with
- `crates/wasm-host`: runs WASM modules in a sandbox (wasmtime); `wit/openperiph.wit` is the module interface
- `crates/module-sdk`: the glue that turns a Rust module into a WASM component
- `modules/via`, `modules/ddc`, `modules/hid-battery`: built-in modules for any brand
- `modules/steelseries`, `modules/razer`, `modules/logitech-hidpp`: vendor modules, run as sandboxed WASM
- `templates/module`: start here to write a module

Device support comes from **modules**. The UI never contains brand-specific code: modules describe their settings (slider, toggle, choice) and the UI draws them. Vendor modules run as sandboxed WebAssembly and can only open the devices listed in their `module.toml`. Details in [ARCHITECTURE.md](ARCHITECTURE.md).

## Contributing

The most useful thing right now: run `openperiph scan` and open a [Support my device](https://github.com/eduard-lt/openperiph-app/issues/new?template=support-my-device.yml) issue for devices you'd like supported.

- [CONTRIBUTING.md](CONTRIBUTING.md): how to set up, test and send a change
- [Write a module](docs/writing-a-module.md): add a device, from capture to the module registry
- [Protocol notes](docs/protocols/): what we know about each vendor's protocol
- [Code of conduct](CODE_OF_CONDUCT.md)

## Licence

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

Brand names are used only to describe compatibility. OpenPeriph is not affiliated with any hardware vendor.
