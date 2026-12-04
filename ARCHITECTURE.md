# OpenPeriph — architecture

> Working name. One small, open replacement for G HUB / Synapse / GG / Samsung Display apps.
> You only install support for the hardware you actually own.

## Goals

1. **Tiny when idle.** Target: < 10 MB RAM and ~0% CPU in the background. No webview, no telemetry, no auto-updater daemon, no "cloud account".
2. **Vendor-neutral.** Mice, keyboards, headsets, monitors — any brand, via modules.
3. **Modular.** The core knows nothing about Logitech, Razer, etc. Everything device-specific is a module you can install or remove from onboarding/settings.
4. **Community-friendly but safe.** A module can talk to your keyboard, so a malicious one is a keylogger. Modules are sandboxed and get only the devices they declare.
5. **Do the 90% case well:** battery level, DPI, polling rate, lighting (brightness, a few effects, one colour per zone), sidetone/EQ, monitor brightness/input, VIA keymaps. Macro editors and RGB effect studios (per-key painting, cross-brand sync) come later, if ever.

## Process layout

```
┌──────────────────────────────┐        ┌───────────────────────────┐
│ openperiphd (always running) │  IPC   │ openperiph-ui (on demand) │
│  • tray icon + battery tip   │◄──────►│  • opens from tray        │
│  • device discovery/hotplug  │ named  │  • exits when closed      │
│  • module host               │ pipe / │  • renders generic        │
│  • profile apply on connect  │ socket │    settings schema        │
└──────────────┬───────────────┘        └───────────────────────────┘
               │
   ┌───────────┼──────────────┬───────────────────┐
   ▼           ▼              ▼                   ▼
 built-in    built-in       built-in         installed modules
 VIA         DDC/CI         generic HID       (WASM, sandboxed):
 keyboards   monitors       battery           logitech-hidpp, razer,
                                              steelseries, corsair, …
```

The key resource win: **the UI is a separate process that only exists while the window is open.** The daemon is just Rust + hidapi + a tray icon. A CLI (`openperiph`) talks to the same daemon, which also makes scripting and testing easy.

**UI toolkit: Slint.** Native Rust, not Tauri/Electron (WebView2 alone costs ~100 MB). Slint has the lowest memory use of the options and good custom styling/animation for the Apple-inspired design. Its `.slint` files are easy for contributors (GPLv3 or royalty-free licence). Design is done with Impeccable + apple-design-skill as HTML mockups, then rebuilt in Slint from `DESIGN.md` tokens. Font: Inter (no SF Pro, which is licensed for Apple platforms only). See [PLAN.md](PLAN.md) Phase 3.

## Inside the service

```
main thread: Win32 message loop, asleep until something happens
  ├─ tray icon + menu
  └─ Service: device list, battery, low-battery alerts, rescans
        ▲ events (mpsc channel + wake event)
        ├─ one worker thread per open device: battery poll every 5 min,
        │  or blocked waiting for pushed reports
        └─ CM_Register_Notification callback: HID / monitor arrival + removal
```

After a hotplug notification the service waits 800 ms for the device's other interfaces to appear, then stops the workers of that class (HID or monitors), re-enumerates, and starts new ones. Nothing runs on a timer while idle.

**Profiles** (`profiles/<device-id>.toml`): every setting change (from a client, or noticed on the device) is saved to the device's active profile. Each new worker's first command is to apply that profile: read each setting, write only what differs, a short pause between writes, never Info settings; write-only settings are always written. Resume from sleep schedules a full rescan, and a battery device that starts answering again (a headset turned on) gets its profile written again.

**Busy devices** (Phase 9). When another program holds a device exclusively, the OS error becomes `openperiph_core::Busy` (its text says "in use by another app", so it survives WASM and IPC). The HID host notes vendor-defined interfaces a module found busy; after discovery the service lists those devices with `busy: true` (no worker, nothing retried) until a rescan finds them free. **Fast user switching:** each user's service closes its devices while another session has the console and reopens them, profiles included, when it gets the console back.

**Vendor apps.** The window looks for known vendor apps by process name when a device page opens (`crates/ui/src/vendors.rs`) and names them in the busy banner, or in a note that they may change the device's settings too.

## The core idea: modules describe settings, the UI renders them

The UI has **zero vendor code**. A module returns a list of typed settings:

```rust
SettingDescriptor { id: "dpi", label: "DPI", kind: Range { min: 100, max: 26000, step: 50 }, .. }
SettingDescriptor { id: "sidetone", label: "Sidetone", kind: Range { min: 0, max: 128, step: 1 }, .. }
SettingDescriptor { id: "input", label: "Input", kind: Choice(["HDMI 1", "DisplayPort"]), .. }
```

plus well-known capabilities the shell treats specially (battery in the tray, keymap editor for VIA). A new device becomes usable in the UI the moment a module describes it.

### Keymaps and macros (Phase 8)

Two more kinds, generic so a mouse module could use them later: `Keymap { layers, keys (position, size, row/col), keycodes }` with `Value::Keymap` (one list of 16-bit codes per layer), and `Macro { count, bytes, protocol }` with `Value::Macros` (steps: text, tap, down, up, delay). `crates/core` has the QMK keycode tables for VIA protocols 10–13 (`keycodes`: names, labels, categories, `LT(1,KC_SPC)`-style parsing) and VIA's macro encoding (`macros`). Both kinds are **stored on the device**: profiles don't save them, applies skip them, and they aren't offered to WASM modules (WIT stays 0.1.0).

The VIA module needs the keyboard's **definition** (VIA v3 JSON: matrix, layout, lighting menus, custom keycodes) to draw the keys and name the lighting controls. Definitions are kept per USB ID in `%APPDATA%\OpenPeriph\keyboards\<vvvv>-<pppp>.json`; clients send the text (`SetDefinition`), the service checks it, stores it and reopens the keyboard. Lighting menus become ordinary settings (`ch3_1`, …) with `shown_when` from the menu's `showIf`.

Writing to a keyboard must not be able to break it:

- **One choke point.** `modules/via/src/protocol.rs` sends only an allow-list of VIA commands. Bootloader jump, EEPROM reset, keymap reset, macro reset, bulk keymap write and set-keyboard-value can't be sent from anywhere in OpenPeriph; a test checks it, and the module tests' simulated keyboard fails on any other command.
- **Bounds.** A key is written only if it is in the definition's layout and the board's matrix and layer count; macros only within the board's buffer. Keycodes that jump to the bootloader or clear memory are refused.
- **Read back.** Every key write is read back; on a mismatch the old code is written back and the whole keymap read again. Macro chunks and lighting values likewise (a lighting value is saved to EEPROM only after it reads back right).
- **Backups** in `%APPDATA%\OpenPeriph\backups\<device>\`: `original.json` (as first found, never overwritten), `before-<time>.json` before the first change of a session (10 kept) and `manual-<time>.json`. Restore takes a fresh backup first and writes only the keys and macros that differ.

## Module tiers

| Tier | What | Who writes it | Sandbox |
|---|---|---|---|
| **Built-in** | VIA, DDC/CI monitors, generic HID battery | Core team, Rust, compiled in (cargo features) | Trusted |
| **WASM modules** | Vendor protocols: Logitech HID++, Razer, SteelSeries, Corsair… | Anyone (Rust/C/Zig/Go → `wasm32-wasip2`) | Yes: wasmtime, only declared HIDs |
| **Data packs** | Device lists, VIA keyboard JSON definitions, DPI tables | Anyone, TOML/JSON, no code | Nothing to sandbox |

### Why WASM and not DLLs/.so plugins

- Rust has no stable ABI → native plugins break on every compiler update and must be built per OS/arch. One `.wasm` runs on Windows, Linux and macOS.
- A native plugin has full access to your machine. A WASM module can only call the host functions we give it.
- The host API is defined once in WIT (`wit/openperiph.wit`), so modules can be written in any language that targets the component model.
- Cost (measured in Phase 6, release build): wasmtime with its compiler takes the service binary from 1.3 to 7.6 MB. Idle memory is 2.5 MB with no vendor device plugged in (nothing is loaded) and 3.8 MB with the 3 vendor modules and 4 devices open (compiled modules come from a cache; the first start, which compiles them, peaks at 8.8 MB). `wasmi` would add only ~1.2 MB but can't run components.

### The WASM runtime (`crates/wasm-host`)

- The interface is `wit/openperiph.wit`. The host provides HID (`open`, `write`, `read-timeout`, feature reports), `log`, `now`, `sleep` and a small key-value store; the module provides `manifest`, `discover` and a `device` resource with `battery`, `wait-event`, `settings`, `watched`, `get` and `set`, the same shape as the `Module` and `Device` traits.
- Module code is plain Rust against `openperiph-core` (built without hidapi); `crates/module-sdk` exports it with `export_module!(MyModule)`. The same code and the same fixture tests run natively and in the sandbox (`--features wasm-tests`).
- **One store per physical device.** Interfaces are grouped by vendor, product and serial; each group gets its own store and `discover` call, so devices of one module run on their own worker threads. Devices on one receiver share a store (a call on one can wait up to the other's 1 s event wait).
- **Permissions.** `discover` gets only the interfaces matching `module.toml`, as numbered handles; `hid.open` refuses any other number and only works during `discover`. The module's own id must match `module.toml`, and its device ids must start with it.
- **Limits.** 16 MB of memory per store; 500 ms of guest CPU per call (epoch interruption; time in host calls doesn't count, and the ticker thread only runs while guest code does); `sleep` ≤ 1 s, reads ≤ 5 s, reports ≤ 4 KB, text interned per module ≤ 256 KB. A trap stops that store until the device is opened again.
- **WASI.** Rust's std imports some WASI; modules get an empty environment and a random seed (for `HashMap`), and everything else traps: no files, clocks, network. Time comes from `openperiph_core::clock`, which the SDK points at the host.
- **Loading.** Only `module.toml` is read at start. The `.wasm` is compiled (or mapped from `%LOCALAPPDATA%\OpenPeriph\cache\modules`) when a matching device appears, and dropped with its last device.
- **Where modules live.** `%APPDATA%\OpenPeriph\modules\<id>\` (installed) and `<exe dir>\modules\<id>\` (bundled; for development, built by `scripts/build-modules.ps1`; releases ship none). Each holds `module.toml` and `module.wasm`, and an installed one also `module.minisig` (from the registry) or `module.approved` (installed from a file: the hashes of the two files the user approved). An installed module wins over a bundled one. Built-in ids (`via`, `ddc`, `hid-battery`) can't be taken.
- **Checked on every load.** The service checks an installed module's signature (or approval) each time it starts or rescans, and pins the `.wasm` hash it checked: the host refuses to compile a file that changed since. A module that fails is skipped and logged.

### Permission model

Each module ships a `module.toml`:

```toml
id = "steelseries"
name = "SteelSeries"
version = "0.1.0"

authors = ["OpenPeriph contributors"]
licence = "MIT OR Apache-2.0"
min_host = "0.1.0"     # oldest OpenPeriph it works with
ddc = false            # DDC/CI permission (not offered to WASM modules yet)

[[hid]]            # the only devices this module may open
vendor_id = 0x1038 # required; product_id, usage_page, usage optional
usage_page = 0xFFC0
```

The host opens HID handles **on behalf of** the module and refuses anything outside its filters (`HidHost::open_for`, and the handle check in `crates/wasm-host`). Installing a module shows "This module can talk to: SteelSeries devices." Same model as phone permissions.

## Onboarding

Until the config says `onboarded`, the service opens `openperiph-ui --onboarding` once it has scanned:

1. **Scan.** The UI asks the service for every HID interface on the PC (`ListInterfaces`) and downloads the registry index.
2. **Devices.** What already works (built-in modules) and what a registry module would add.
3. **Modules.** The registry modules whose `[[hid]]` filters match those interfaces, ticked if Verified, unticked with a warning if Community.
4. **Permissions.** What each chosen module may talk to; installing downloads, checks and hands each package to the service (`InstallModule`).
5. **Done.** Sets `onboarded`; closing the window early does too. Settings › Modules installs, updates (manual check), removes and installs from a file later.

Offline, everything else works; onboarding and the Modules page show why the registry couldn't be reached, and installing from a file still works.

**Registry:** [eduard-lt/openperiph-modules](https://github.com/eduard-lt/openperiph-modules), one `registry.toml` per module pinning a source commit. Its CI builds each module twice (the builds must match), signs it with minisign and publishes `index.json` (also signed) as the latest GitHub release. No server.

- **What's signed.** A module's signature covers its `.wasm`; the signed (trusted) comment carries `id`, `version`, `tier` and the sha256 of its `module.toml`, so neither its permissions nor its tier can be changed. The app ships the public key (`openperiph_registry::PUBLIC_KEY`).
- **Who downloads.** Only the UI, over HTTPS, with size limits; it checks the index signature, each file's hash and size, and the module signature before handing the folder to the service. The service has no network code and checks the signature again itself.
- **From a file.** Settings › Modules › Install from file: a module that isn't signed by the registry is installed only after the user approves its permissions, shown with an "unverified" warning.

## Protocol sources (read the licence before copying)

| Area | Reference | Licence | Notes |
|---|---|---|---|
| Logitech HID++ | OpenLogi, Solaar, libratbag | MIT/Apache, GPL, MIT | OpenLogi code can be reused directly if we are MIT/Apache |
| Razer | openrazer | GPL-2.0 | Use as protocol documentation only, write our own code |
| SteelSeries / headsets | HeadsetControl | GPL-3.0 | Covers battery/sidetone for many headsets. Docs only, unless we go GPL |
| Monitors (Samsung, Dell, LG…) | DDC/CI MCCS standard | — | One generic module handles brightness/contrast/input for most monitors |
| QMK/VIA keyboards | VIA protocol, `the-via/keyboards` | GPL-3 / MIT | Raw HID usage page `0xFF60`, usage `0x61` |

**Recommended licence: MIT OR Apache-2.0**, the same as OpenLogi, so its HID++ code can be reused. That means GPL projects are reference material only.

## Roadmap

See [PLAN.md](PLAN.md) for phases, tasks and milestones.

## Repo layout

```
crates/core         device model, Module/Device traits, settings schema, HID host + permission filter
crates/builtin      the modules CLI and service run: built-in (cargo features) + installed WASM modules
crates/registry     module.toml, registry index, signatures, downloader, `openperiph-registry` tool
crates/wasm-host    the WASM module runtime (wasmtime): sandbox, permissions, limits
crates/module-sdk   guest-side glue: export a Rust `Module` as a WASM component
wit/openperiph.wit  the module interface
templates/module    a module to copy when writing a new one
crates/daemon       `openperiphd`: tray, hotplug, one worker thread per device, low-battery alerts
crates/ipc          protocol between the service and its clients: JSON lines over a named pipe / Unix socket
crates/ui           `openperiph-ui`: the Slint window and tray popup, only running while open
crates/cli          `openperiph` binary (talks to the service; in-process when it isn't running)
modules/via         built-in: QMK/VIA keyboards over raw HID
modules/ddc         built-in: monitors over DDC/CI
modules/hid-battery built-in: battery from the standard HID battery usages, any brand
modules/steelseries vendor (WASM): Arctis Nova 7 headsets
modules/razer       vendor (WASM): Razer mice (90-byte feature reports)
modules/logitech-hidpp vendor (WASM): Logitech HID++ 2.0 receivers and devices
```
