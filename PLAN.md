# OpenPeriph — end-to-end plan

One small, open app for mice, keyboards, headsets and monitors of any brand.
Background service + on-demand UI + installable modules. See [ARCHITECTURE.md](ARCHITECTURE.md) for the design.

Status: **Phases 0–1 done.** **Phase 2 in review**: SteelSeries, Razer and Logitech (wired G502 HERO, G610) work on the dev machine. **Phase 3 (design) done**: [DESIGN.md](DESIGN.md) and mockups in `design/mockups/`, approved 2026-12-01. **Phase 4 in review** (UI, IPC, tray popup, overlay; checked on the dev machine 2026-12-02). **Phase 5 in review** (profiles: saved per device, put back on reconnect and resume, named profiles in the window and tray; checked on the dev machine 2026-12-03). **Phase 5b in review** (lighting on the Basilisk V3 Pro, G502 HERO and G610; checked on the dev machine 2026-12-03). **Phase 6 in review** (SteelSeries, Razer and Logitech run as sandboxed WASM modules; checked on the dev machine 2026-12-03, except the monitor retry after resume). **Phase 7 in review** (signed module registry live at r1; a fresh install onboarded on the dev machine 2026-12-03, installing Razer and SteelSeries from the registry). **Phase 8 in review** (VIA definitions, keymap and macro editing in the window and CLI, VIA lighting; the QwertyKey75 edited on the dev machine 2026-12-04). **Phase 9 in review** (fixture tests for all six modules, property tests in CI, vendor-app banners, busy devices, user switching; Synapse banner and sleep/resume checked on the dev machine; busy and user-switching hardware checks postponed). **Phase 10 in review** (Windows MSI and zip, Linux `.deb`/`.rpm`/AUR, release workflow, optional update check; code signing waits on SignPath, Linux and macOS hardware checks open). **v0.1.0** is the first tagged release (Windows and Linux, unsigned); it ships Phases 0–9 and most of 10, well past the v0.1 milestone below. **Phase 11 in review** (CONTRIBUTING.md, code of conduct, "Write a module" guide, issue templates, protocol notes; README screenshots and generated device list open).

---

## Decisions

| # | Decision | Why |
|---|---|---|
| D1 | Rust everywhere | Low memory and CPU, one language for core and modules |
| D2 | Two processes: `openperiphd` service (always on) + `openperiph-ui` (only while the window is open) | Idle cost is only the service |
| D3 | UI toolkit: **Slint** | Native, low memory, strong custom styling and animation for an Apple-inspired look |
| D4 | Design workflow: **Impeccable** for direction, `DESIGN.md` and mockups. **apple-design-skill** reviews against Apple HIG. Then rebuild in Slint | Skills target web mockups; the shipped UI is native |
| D5 | Font: **Inter** (bundled), Segoe UI Variable allowed on Windows. **No SF Pro / SF Symbols** | Apple fonts are licensed for Apple platforms only |
| D6 | UI has no vendor code; modules describe settings in a generic schema | New devices need no UI work |
| D7 | Community modules = WASM components (wasmtime), sandboxed, HID access limited to the manifest | Safety (keyboard access = keylogger risk), one build for all OSes |
| D8 | Licence: MIT OR Apache-2.0 | Lets us reuse OpenLogi's HID++ code. GPL projects (openrazer, HeadsetControl) are reference only |
| D9 | No telemetry, no account, auto-update **off by default** | The whole point vs vendor apps |
| D10 | Windows first, then Linux, then macOS | Dev machine is Windows 11 |
| D11 | Name **OpenPeriph**. GitHub repo/org avoids clashing with `MoonGrt/OpenPeriph` (e.g. `openperiph-app`) | crates.io name `openperiph` is free |

## Resource budgets (checked in CI from Phase 4)

| Metric | Target |
|---|---|
| Service idle RAM | < 10 MB (< 20 MB with WASM runtime + 3 modules) |
| Service idle CPU | < 0.1 % average, no busy polling |
| UI open RAM | < 60 MB; 0 when closed |
| Service binary | < 8 MB without WASM runtime |
| Cold start to tray icon | < 300 ms |
| Battery poll | every 5 min, or immediately when the device pushes a report |

## First target hardware (the dev machine)

| Device | VID:PID | Route |
|---|---|---|
| RDR QwertyKey75 (keyboard) | 320f:5055 | VIA (built-in) ✅ definition, keymap, macros, lighting (Phase 8) |
| 2 monitors | DDC/CI | DDC (built-in) ✅ |
| SteelSeries Arctis Nova 7 | 1038:22a1 | `steelseries` module (iface 3, usage page `ffc0`) ✅ battery; settings write-only |
| Razer Basilisk V3 Pro | 1532:00ab | `razer` module (iface 0, 90-byte feature report) ✅ battery, DPI, polling rate |
| Logitech G502 HERO (wired) | 046d:c08b | `logitech-hidpp` (HID++ on `ff00/0002`, slot `0xFF`) ✅ name, type, DPI |
| Logitech G610 keyboard | 046d:c333 | `logitech-hidpp` (HID++ on `ff43/0602`) ✅ name, type; lighting later |

---

## Phases

Each phase lists tasks and **Done when**. Phase 3 (design) can run alongside phases 1–2.

### Phase 0 — Foundation

- [x] Cargo workspace: `core`, `cli`, `modules/via`, `modules/ddc`
- [x] Core API: `Module`, `Device`, settings schema, `HidHost` with permission filter
- [x] CLI: `list`, `scan`, `get`, `set`
- [x] `git init`, `LICENSE-MIT`, `LICENSE-APACHE`, `README.md`
- [x] Put hidapi behind a `HidTransport` trait; `openperiph_core::testing` has scripted HID devices for module tests
- [x] CI (GitHub Actions): `fmt`, `clippy -D warnings`, `test`, build on Windows/Linux/macOS (written; first run happens when pushed)
- [x] Test `set` on real hardware. Monitor brightness works (changed and restored). The QwertyKey75 uses VIA protocol 11 (v2), and its lighting ignores the standard QMK lighting commands, so v2 lighting is disabled until Phase 8

**Done when:** CI is green on 3 OSes and `openperiph set` works on the VIA keyboard and a monitor.

### Phase 1 — Background service + tray + battery

- [x] `crates/daemon` → `openperiphd`: owns `HidHost`, the modules and the open devices. Built-in module list shared with the CLI through `crates/builtin`
- [x] Threading: one worker thread per open device (blocking hidapi reads) + a channel to the main loop. No async runtime. `Device` and `HidTransport` are now `Send`; DDC drops ddc-hi's NVAPI backend (it shares `Rc`s between displays)
- [x] Hotplug: Windows `CM_Register_Notification` for the HID and monitor interface classes, 800 ms settle, then only that class is rescanned. Linux udev / macOS IOKit later (those run headless for now: one scan, battery in the log)
- [x] Battery: poll every 5 min; `Device::has_events` / `wait_event` for devices that push input reports
- [x] Tray (`tray-icon` + a Win32 message loop that sleeps in `MsgWaitForMultipleObjectsEx`): icon (amber when a battery is low), tooltip with battery levels, menu (devices + %, Open, Start at login, Quit). "Open" is enabled once `openperiph-ui.exe` exists (Phase 4)
- [x] Low-battery notification (default 15 %, once per discharge, re-armed by charging or +5 %, survives replug). Toasts use notify-rust, under PowerShell's app id until the MSI has registered ours (Phase 10, done)
- [x] Single instance (exclusive lock on `%LOCALAPPDATA%\OpenPeriph\openperiphd.lock`)
- [x] Start with Windows: `HKCU\...\Run` entry, toggled from the tray, stored as `start_at_login` (off by default)
- [x] Logging: `tracing` to a daily rolling file (7 kept) in `%LOCALAPPDATA%\OpenPeriph\logs`, warn level by default (`log_level` in config, or `OPENPERIPH_LOG`). Panics are logged before the release build aborts
- [x] Config dir: `%APPDATA%\OpenPeriph\` (`config.toml`, `profiles/`, `modules/`). `OPENPERIPH_HOME` overrides both dirs
- [x] Generic HID battery (`modules/hid-battery`): parses the report descriptor for Battery Strength (`0x06`/`0x20`) or Battery System (`0x85`) state of charge + charging, reads it by Get_Report or from pushed input reports. None of the dev-machine devices use it (they need Phase 2 modules)
- [x] Checked by hand: unplugging and replugging the QwertyKey75 rescans HID only (monitors untouched), the device leaves and returns, memory and thread count unchanged

Measured on the dev machine (release build, 1 keyboard + 2 monitors): binary 0.8 MB, 2.4 MB private memory / 13.5 MB working set (most of it shared Windows DLLs), 0.000 s CPU over 20 s idle, 8 threads. The first scan takes ~2.7 s, almost all DDC; the tray icon appears before it.

**Done when:** the service runs at login, shows battery in the tray, survives unplug/replug, and stays within the resource budgets.

### Phase 2 — First vendor modules (built-in for now, moved to WASM in Phase 6)

- [x] `steelseries`: Arctis Nova 7 battery + charging, sidetone, mic volume, auto-off timer. Protocol facts from HeadsetControl (GPL: read the protocol, write our own code). The 22a1 dongle reports battery as a percentage, not the 0–4 bars of the original model (checked with the headset on and off). The headset can't report its settings, so `get` returns the value last set; Phase 5 profiles remember them (and the 22a1 now reads mic volume and sidetone back)
- [x] `razer`: Basilisk V3 Pro battery, charging, DPI, polling rate (125/500/1000 Hz). Protocol facts from openrazer (same rule). Reads and writes checked on the real mouse. DPI stages (count, each stage, current stage) checked on the real mouse; HyperPolling rates are not done yet
- [x] `logitech-hidpp`: HID++ 2.0 over long reports; probes direct + receiver slots 1–6, device name and type, battery (features 0x1004, 0x1000 or 0x1001 with a voltage curve) including pushed battery notifications, DPI (0x2201). Written from the protocol rather than adapted from OpenLogi. Receiver pairing info is not done yet
- [x] Capture tool: `openperiph capture <vid:pid> [dir]` runs every read the modules do (never a setting write) and saves one fixture per opened interface. Fixture text format in `crates/core/src/capture.rs`
- [x] Each module has fixture-based tests; Razer and SteelSeries replay real captures from the dev machine
- [x] Logitech on hardware: wired G502 HERO (name, DPI read and write) and G610 keyboard, both recorded as fixtures. Gaming keyboards use page `0xFF43` usage `0x0602` for the 20-byte HID++ report
- [x] Headset sidetone checked by ear on the 22a1 (High, then Off). It only worked once the save command (0x09) was dropped: only the Gen 2 (227e) takes it. Headset on / off / charging are checked and recorded as fixtures
- [x] Mic volume and auto-off use the same single-write path. Checked on the 22a1 on 2026-12-02: **auto-off works** (1 min → the headset switched itself off), **mic volume works** but only changes what the computer records, not sidetone (sidetone is taken from the mic before the volume stage, so 0 still sounds loud there; that is why the first by-ear check looked like a failure). Command `0x37` with levels 0–7 (0 = silent) is right: the dongle's `0x20` settings reply echoes the level at byte 1 (sidetone at byte 2), a recording reads digital silence (−97 dB) at 0 against speech at 7, and Discord's mic test confirmed the steps by ear. Shown as 0–100 % and snapped to the 8 levels (0, 14, 29 … 100); the module reports the snapped value
- Logitech wireless receivers (slots 1–6, battery, pushed battery notifications) are fixture-tested only: there is no wireless Logitech device on the dev machine. Needs a capture from a contributor (Phase 11 "Support my device" flow)

**Done when:** all dev-machine devices show battery and core settings through the CLI and tray.

### Phase 3 — Design (runs in parallel with 1–2)

Tools: `/impeccable` and `/apple-design` (both installed).

- [x] Impeccable: design direction. Calm, utility-first, Apple-inspired, at home on Windows 11 (light/dark, Mica-like surfaces). Product context in [PRODUCT.md](PRODUCT.md); signature element: the **battery ring** (device glyph + charge in one arc), which is also the app mark
- [x] `DESIGN.md`: colour tokens (light/dark), type scale (Inter, bundled under OFL in `design/mockups/fonts/`), spacing, radii, elevation, motion, icon set (Lucide, ISC), keyboard rules
- [x] HTML mockups of every screen (`design/mockups/index.html`, light and dark, all sample data from the dev machine):
  - Tray popup: device list with battery rings, quick settings
  - Main window: device sidebar + device page rendered from the settings schema (slider, toggle, choice, info) by one generic renderer
  - Onboarding: scan → "We found…" → choose modules → permissions → done
  - Modules page: installed / available, permissions, update, remove (with confirmation)
  - Unknown device page: VID/PID with copy button, capture command, "Help add support" link
  - App settings: start with Windows, theme, accent, notifications, updates (off), about
  - Empty, loading, error, "device busy (vendor app running)" and "device off" states; narrow window (sidebar rail) and 200 % text size
  - On-screen overlay: DPI changed with the mouse's button, low battery; red app mark while a battery is low
- [x] apple-design review of the mockups (HIG: layout, accessibility, dark mode, controls). All Critical/High findings fixed; report in [design/reviews/apple-design-review.md](design/reviews/apple-design-review.md)
- [x] Accessibility: contrast AA (computed table in DESIGN.md), keyboard-only navigation (roving sidebar focus, F6, arrow keys in segmented/tabs), screen reader names on every control (checked by script on every screen), Windows text size (checked at 150 % and 200 %) and contrast themes
- [x] Map each `SettingKind` to a component so the UI stays generic: Range → slider + number field, Toggle → switch, Choice → segmented or menu, Info → read-only value (+ copy), Color → swatch + popover (DESIGN.md › Components). Proposes a `quick` schema flag for the tray

**Done when:** `DESIGN.md` and the approved mockups exist for every screen above, and the apple-design review has no Critical/High findings left. ✅ Mockups approved by the maintainer on 2026-12-01.

### Phase 4 — Communication + UI app

- [x] Communication between processes: Windows named pipe / Unix socket (`interprocess` crate), JSON lines, versioned protocol (`crates/ipc`: `\.\pipe\openperiph-<user>`, Hello handshake with `PROTOCOL_VERSION`, replies matched by id, golden-line and real-pipe tests). Device reads and writes run on the device's worker thread; values are checked against the setting's kind before a module sees them
  - Requests: `ListDevices`, `GetSettings`, `Get`, `Set`, `ListModules`, `InstallModule`, `RemoveModule`, `GetConfig`, `SetConfig` (+ `Rescan`). Install/remove answer with a clear error until Phases 6–7
  - Events (subscribe): `DeviceAdded`, `DeviceRemoved`, `BatteryChanged`, `SettingChanged` (source: client or device), `ModuleChanged` (+ `ConfigChanged`)
- [x] CLI switches from in-process discovery to talking to the service (falls back to in-process if the service isn't running; `--local` forces it). `scan` and `capture` stay in-process
- [x] Extend the settings schema for the UI: `section`, `order`, `unit` (DPI, Hz, %), `advanced` flag, `description`, optional `icon`, plus `quick` (tray), `write_only` ("last set", the Arctis Nova 7) and `live` (cheap to write while dragging). Built with `SettingDescriptor::new(..).section(..).unit(..)`; every module annotated. `DeviceInfo` carries the USB id; `ListDevices` also returns unclaimed HID products with a vendor-defined interface (the Unknown device page)
- [x] Add a `Color` setting kind (RGB value, rendered as a colour picker) so Phase 5b needs no UI rework (`SettingKind::Color`, `Value::Color([r, g, b])`, `#RRGGBB` on the CLI)
- [x] `crates/ui` → `openperiph-ui` in Slint, built from `DESIGN.md` tokens; tray "Open" launches it, closing the window exits it. Inter is bundled as four static weights with tabular digits baked in (`crates/ui/fonts/make-fonts.py`), Lucide SVGs with their ISC licence (`crates/ui/icons/`). Software renderer: 11 MB private memory with the window open (OpenGL was 440 MB). Follows Windows app mode, text size, contrast theme, animation effects and accent; one window at a time (a second launch hands over its target). `--demo` shows the mockups' sample data for side-by-side checks
- [x] Generic device page + tray popup + app settings screens. The popup is `openperiph-ui --popup`, started by the service on a left click on the tray icon (right click keeps the menu); it opens at its final size because `ListDevices` carries each device's quick-setting descriptors, fills the values in after, and closes on Esc, focus loss or a second click
- [x] On-screen overlay from the service (DESIGN.md › On-screen overlay): small Win32 no-activate window, shown when a device changes a setting itself and for low battery; Settings › Notifications chooses overlay or Windows notification. Drawn into a bitmap (own anti-aliased shapes, GDI text in the bundled Inter, Lucide glyphs rasterised at build time), created on demand and destroyed when it hides; hover keeps it, click opens the device, screen readers get an alert event with the window's name. `openperiphd --demo-overlay dpi|choice|battery [dark]` shows the mockup samples. **Capture result** (`openperiph listen 1532:00ab`, new read-only tool): pressing the Basilisk V3 Pro's DPI button changes DPI (2200 → 1600) but sends nothing on any collection Windows lets an app open (the notice goes to the keyboard/mouse collections the OS keeps). So devices can declare `watched` settings, which the service re-reads every 2 s **only while there was keyboard or mouse input in that time** (no reads on an idle PC) and only with "Show changes made on the device" on. Checked on the real mouse: the overlay shows the new DPI and "was …"
- [x] Tray icon turns red (was amber) while a battery is at or below the alert threshold; tooltip names the device ("OpenPeriph: Arctis Nova 7 battery low (14 %)"). The icon is now the app mark, rasterised by the service, in the taskbar's light or dark accent
- [x] Resource budget check in CI (idle RAM/CPU of the service, binary sizes): `scripts/budget.ps1`, run by the `budget` job on Windows. It also opens the UI, measures it, closes its window and checks the UI process exits and the service is back at its idle figure

Measured on the dev machine (release, 5 devices, 2026-12-02): service binary 1.3 MB, 2.7 MB private memory idle, 0.00 % CPU over 20 s, 11 threads; UI binary 10.2 MB, 11.2 MB private / 30.5 MB working set with the window open (software renderer; the OpenGL renderer was 440 MB private, mostly the GPU driver), 6.5 MB for the tray popup; after the window closes the UI process is gone and the service is at 2.65 MB

**Done when:** every Phase 2 setting can be changed from the UI, and closing the UI returns memory use to the service-only budget.

Checked on the dev machine on 2026-12-02, driving the real window through Windows UI Automation (which also exercised the screen-reader names and actions) and reading each value back with the CLI:

| Device | Setting | Result |
|---|---|---|
| Basilisk V3 Pro | DPI (slider) | ✅ 2200 → 1800 → 2200 on the mouse |
| Basilisk V3 Pro | Polling rate (segmented) | ✅ 1000 → 500 → 1000 Hz |
| Arctis Nova 7 (22a1) | Sidetone (segmented) | ✅ High and Off, by ear |
| Arctis Nova 7 (22a1) | Turn off when idle (menu) | ✅ 1 min: the headset switched itself off |
| Arctis Nova 7 (22a1) | Microphone volume (slider) | ✅ 0 % mutes, 100 % is full level, checked in Discord's mic test (not audible through sidetone; Phase 2 note above) |
| Monitor 1 / Monitor 2 | Brightness, contrast (sliders) | ✅ changed and restored, read back over DDC/CI |
| G502 HERO, G610 | DPI | Not plugged in on the day; same generic Range row as the Basilisk |
| QwertyKey75 | Protocol, layers (info) | ✅ shown; keymap, macros and lighting followed in Phase 8 |

Found and fixed during the check: sliders exposed their value only as text (now a numeric range with set-value), menu options had no default action, and HID devices were labelled "Wired" by guess.

Screenshots of the Slint app next to the mockups (light and dark: device page, headset page, modules, settings, unknown device, narrow rail, tray popup, overlay) match in layout, type, colour and states. Known differences: the native Windows title bar instead of the mockup's drawn one (coloured to match), no tooltip on icon-only buttons (accessible names are set), and the overlay announces itself with a Win32 alert event rather than a UIA notification.

### Phase 5 — Profiles

- [x] Save the last-applied settings per device (`profiles/<device-id>.toml`, `crates/daemon/src/profiles.rs`). Every value set from the window, tray popup or CLI, and every change a watched setting makes on the device (DPI button), goes to the active profile. Writes are batched (at most one save per second while a slider moves) and atomic; a file that doesn't parse is left untouched and the device runs on a fresh profile in memory. The first time a device appears its readable values are recorded, so every profile holds every setting. Device ids become file names with `:` and other unsafe characters turned into `-`
- [x] Re-apply on reconnect and after sleep/resume. The worker reads each setting first and writes only those that differ, one at a time (20 ms apart on HID, 150 ms on DDC/CI monitors), never Info settings; write-only settings are always written (they can't be checked), so `get` on the Arctis Nova 7's auto-off returns the saved value after a restart. Triggers: service start, hotplug rescan, "Scan again", resume from sleep (`PowerRegisterSuspendResumeNotification`, then a full rescan 3 s later), a device whose battery stops and starts answering again (a headset turned back on; written without checking first), and a retry when an earlier apply couldn't read or write something
- [x] Arctis Nova 7 (22a1): mic volume and sidetone are read back from the dongle's `0x20` settings reply (`20 <mic 0–7> <sidetone 0–3>`, checked on hardware 2026-12-02), so they show real values and re-apply only when they differ. Auto-off stays write-only; other Nova 7 product ids stay write-only until checked
- [x] Named profiles per device (e.g. "Work", "Game"), designed first (DESIGN.md › Profiles, `design/mockups/app.html#device/basilisk/profile-new` and the tray popup): a Profile group at the top of the device page (active profile as a Choice row; New profile / Rename / Delete, edited and confirmed in place) and a Profiles group in the tray popup for devices with two or more. A new profile copies the active one; deleting the active one switches to the first left; names are unique ignoring case, at most 32 characters, 16 profiles per device. IPC: `UseProfile`, `NewProfile`, `RenameProfile`, `DeleteProfile` → `Profiles`, event `ProfilesChanged`, `DeviceSummary.profiles`. CLI: `openperiph profile <dev> [use|new|delete <name> | rename <old> <new>]`
- [x] Hardware check on the dev machine, 2026-12-02/03 (Basilisk V3 Pro with Default and Game profiles, Arctis Nova 7 22a1, two DDC/CI monitors). Every setting held, with no user action, through: headset off/on, the mouse sleeping and being switched off under its belly, unplugging and replugging both dongles, sleep/resume, and a reboot with Start with Windows on. Switching profiles from the tray popup applies them. The check found four bugs, now fixed and covered by tests:
  - With the Nova 7 off, the dongle accepts writes but keeps reporting its old mic/sidetone; the read-back saved those over the user's choice. While the headset is off, `get` now returns the value set, and it is sent again when the headset turns on.
  - The Nova 7 dongle pushes reports that nothing read; after the headset turned on, every query timed out behind them ("Couldn't read settings"). Queued reports are dropped before each query, and the module now listens for them: each one triggers a status read, so off/on shows within a second (new `DeviceEvent::Offline`).
  - A device that was off was only checked every 5 min, so a waking mouse stayed "Off" and didn't get its profile back. While off it is checked every 2 s when someone is using the PC (15 s otherwise).
  - Switched off and on, the Basilisk comes back with its stored DPI, and the DPI watch took that for a button press and saved it over the profile. A failed watched read now checks the battery at once and forgets the last value, so the first one after it is not treated as a change. (Needs "Show changes made on the device" on, as the watch does.)
- [ ] Later: per-app profiles (switch on foreground window change)
- [ ] Import/export profiles

Known trade-off: a monitor whose brightness was changed with its own buttons gets the profile's value back the next time it is reopened (monitor hotplug, resume), because a readable value that differs from the profile is treated as forgotten. Changing it in OpenPeriph instead keeps it.

**Done when:** unplug/replug and reboot keep all settings without user action.

### Phase 5b — Lighting

Per-device lighting through the normal settings schema: brightness, a few effects, one colour per zone. Profiles (Phase 5) remember it, and the generic device page shows it with no lighting-specific UI.

- [x] Schema: a "Lighting" section per zone (logo, scroll wheel, underglow, backlight…) with `effect` (Choice: off, static, breathing, spectrum…), `color` (Color) and `brightness` (Range). Modules expose only what the device supports. Helpers in `crates/core/src/lighting.rs`. A setting can be `shown_when` another Choice has certain values: Colour shows only for Static and Breathing, and a hidden colour is kept
- [x] `razer`: Basilisk V3 Pro zones (logo, scroll wheel, underglow), static / breathing / spectrum / off, brightness. Protocol facts from openrazer. All read back from the mouse
- [x] `logitech-hidpp`: G502 HERO via the colour LED effects features (`0x8070` / `0x8071`); G610 white backlight brightness and effects. Check against real captures from the dev machine. `0x8070` is enough for both: set-effect takes the effect's position in the zone's list, not its id. The G502 has no brightness control; the G610 can't report its lighting, so it shows the last value set
- [ ] VIA: QwertyKey75 lighting needs the keyboard definition file and comes with Phase 8
- [x] `openperiph set` works for every lighting setting; fixture tests from `openperiph capture` (Basilisk, G502 and G610 fixtures re-recorded with lighting)
- [ ] Later, if there is demand: an MSI Mystic Light module (motherboard RGB, `1462:7d77`)
- Out of scope: per-key colour painting, effects synced across brands, audio- or screen-reactive lighting, an "RGB studio". They need a constantly running effects engine, which goes against the idle budget

**Done when:** the Razer and Logitech mice on the dev machine can change effect, colour and brightness from the CLI and the UI, and the setting survives replug (Phase 5 profiles).

Checked on the dev machine on 2026-12-03:

- Effect, colour and brightness changed from the CLI and the UI on the Basilisk V3 Pro, G502 HERO and G610; the Colour row hides under Off and Spectrum and comes back for Static and Breathing.
- After a replug, each device first shows its own power-on lighting (the G610's wave, the G502's light blue) and about a second later the profile puts the user's lighting back. Every host app has this gap; the device boots before the host sees it.
- With Razer Synapse running, the Basilisk's colours changed back on their own: Synapse repaints the lighting. Closed, the lighting stays as set. Phase 9 detects vendor apps.
- Found while testing: a mouse waking from sleep took up to 15 s to show as awake. It now shows within about 2 s while the PC is in use (the watched-setting read notices it), and the offline poll is 2 s while the PC is in use, 15 s when idle.
- Found while testing: a stray dot on controls after a click was the keyboard focus ring, drawn at zero size and turned on when Slint refocused a control after rows changed. Rings now fill their control and only Tab turns them on.

### Phase 6 — WASM module runtime

- [x] `wit/openperiph.wit`: the module interface (`openperiph:module@0.1.0`)
  - Host provides: `hid.open(granted-handle)`, `write`, `read-timeout`, `get/send-feature-report`, `log`, `now`, `sleep`, small key-value storage (64 KB, 256 keys per module, `module-data/<id>.json`)
  - Module provides: `manifest`, `discover(candidates) -> list<device>`, `battery`, `settings`, `get`, `set`, plus `has-events` / `wait-event` and `watched`. The settings schema carries everything the core one does: Color, `shown_when`, `write_only`, sections, icons, units
  - Guest side: `crates/module-sdk` (`export_module!(Type)`), so a module is ordinary Rust against `openperiph-core` and also runs natively in tests. Time goes through `openperiph_core::clock`, which the SDK points at the host
- [x] Host in `crates/wasm-host` with wasmtime 51: component model; one store per physical USB device (a module on two devices runs twice, and one trapping doesn't stop the other); 16 MB memory cap per store; 500 ms of guest CPU per call by epoch interruption (host time doesn't count, and the ticker thread only runs while guest code does); a trapped store stays stopped until the device is plugged in again. Handles can be opened only during `discover` and only for the candidates the manifest grants. WASI is not offered beyond an empty environment and a random seed; anything else traps. A module is compiled only when a matching device is present and unloaded with its last device; compiled code is cached (`<sha256>.cwasm`). Tested with a module that misbehaves on purpose (`crates/wasm-host/test-module`, 8 tests: it tries handles 0–15 and only its own device opens)
- [x] Measure size/RAM. Service binary 1.3 → 7.6 MB with wasmtime and Cranelift (under the 8 MB check; 2.3 MB without the compiler). Idle with no vendor device (the CI budget case): 2.5 MB, 0.00 % CPU, unchanged. With the 3 modules and 4 devices: 3.8 MB from the compile cache, 8.8–10.5 MB on a first start while compiling; a 64 KB module stack instead of Rust's 1 MB took that from 12.7 MB. `wasmi` would add about 1.2 MB but can't run components, so wasmtime stays
- [x] `module.toml` format: id, name, version, authors, licence, min host version, description, `[[hid]]` filters (each needs a `vendor_id`), `ddc` flag (refused for WASM modules for now). Unknown fields are refused
- [x] Module template (`templates/module`, to become its own repo) builds to `wasm32-wasip2` with `cargo build`; an example lamp with a fixture test that runs natively and, with `--features wasm-tests`, in the real sandbox host. CI checks it
- [x] Move `steelseries`, `razer` and `logitech-hidpp` to WASM; VIA, DDC and generic battery stay built-in. `scripts/build-modules.ps1` builds them into `<bin>/modules/<id>/`; the service also loads modules from `%APPDATA%\OpenPeriph\modules`. Their fixture tests run both natively and against the WASM build (`--features wasm-tests`, in CI). Device ids and profiles are unchanged
- [x] Hardware check on the dev machine, 2026-12-03: Basilisk V3 Pro (cable and dongle), G502 HERO, G610 and Arctis Nova 7 through the WASM modules, plus the two monitors. Settings, the DPI overlay, replugging every device and sleep/resume all worked, with saved profiles and Phase 5b lighting put back. The check found one bug outside the WASM path: after resume the monitors were looked for once, 3 s in, while the screens were still dark, and never again (they don't leave Windows' device list, so no hotplug follows). Now monitors that were there before are looked for again every 5 s for about 30 s (two tests). **That fix is not yet checked on hardware**

**Done when:** vendor modules run as WASM with the same fixture tests passing, and a module can't open a device outside its manifest (tested).

### Phase 7 — Module registry + onboarding install

- [x] Registry repo ([`eduard-lt/openperiph-modules`](https://github.com/eduard-lt/openperiph-modules)): one folder per module pinning a source commit, CI builds `.wasm` twice and requires identical builds, publishes a signed `index.json` (id, version, HID filters, sha256, size, signature) as the latest release. Vendor modules are no longer bundled with the app
- [x] Signing with minisign; the app ships the public key and refuses unsigned or mismatched modules. The signed comment ties the `.wasm` to its id, version, tier and `module.toml`; the service checks it on every load and the host refuses a `.wasm` changed since
- [x] Two tiers: **Verified** (reviewed by maintainers) and **Community** (shown with a warning, unticked in onboarding)
- [x] Onboarding flow from Phase 3 wired to the registry: scan → match HID interfaces → install with permission prompt (`openperiph-ui --onboarding`, opened by the service until the config says `onboarded`)
- [x] Modules page: install, update (manual check), remove
- [x] Offline mode: everything works without the registry; install from a local `.wasm` file (with `module.toml` next to it) after approving its permissions. `OPENPERIPH_REGISTRY` points at another registry URL or a local folder

**Done when:** a fresh install on a new PC finds the user's devices and installs the right modules in one onboarding flow.

### Phase 8 — VIA keymap editor + macros

- [x] Load keyboard definitions (VIA JSON): from a file, or downloaded from the VIA library on request (its compiled form; 145 of the library's 580 v3 definitions checked to parse, and a board it doesn't have, like the QwertyKey75, is reported as such); stored per USB ID in `%APPDATA%\OpenPeriph\keyboards`, shown on the device page (banner until loaded, About › Keyboard definition). Reading one from the keyboard itself is left for later (no board here supports it)
- [x] Keymap editor: layers, keycode picker (categories, search, layer keys, Any with a live explanation), QMK special keys; keys that reboot to the bootloader or clear EEPROM are never assigned. Every write is read back; backups (original, before each session, manual) and restore. The QwertyKey75 answers `0x04` (get one key) with junk, so keys are read back from the keymap buffer
- [x] VIA macros (saved with the VIA app's sequence: plain chunk writes leave the QwertyKey75's buffer reading FF), lighting effects (channels 1/2/3/5)
- [x] Generic schema: `Keymap` (QMK keycodes or a fixed action list, for mouse buttons) and `Macro` kinds, stored on the device so profiles leave them alone. No mouse module uses them yet

**Done when:** the QwertyKey75 keymap can be edited without the VIA web app.

Checked on the dev machine 2026-12-04: definition loaded from file; lighting changes kept after replug; a key remapped (from the CLI and from the window), typed correctly after replug, then undone; a macro typed "hi" and was cleared; backups listed and the original restored. Budgets met (`scripts/budget.ps1`, window on its first device page: UI 11.7 MB private; service binary 7.8 MB of its 8 MB budget).

### Phase 9 — Quality + vendor app coexistence

- [x] Fixture tests for every module (from `openperiph capture`), all run by `cargo test` in CI:
  - `via`: a read-only capture of the QwertyKey75 (`modules/via/fixtures/qwertykey75.txt`: protocol, layers, the whole keymap buffer, macros, channel-3 lighting) replayed with a definition shaped like its own. Tests check the capture holds only read commands (never `0x04`, which this firmware answers with junk) and that it reads the same with a stray report after every keymap reply
  - `ddc`: monitors now go through a small `Vcp` trait, so they can be recorded and replayed like HID. `openperiph capture ddc [dir]` reads every monitor (never writes; no serial numbers kept); both dev-machine monitors are recorded (one counts to 50, the other to 100)
  - `hid-battery`: the QwertyKey75's five standard interfaces, captured, which it must skip; plus one constructed fixture with a Battery Strength feature (no device here has the standard battery usages; marked as constructed)
  - `steelseries`, `razer`, `logitech-hidpp`: the real captures from Phase 2/5b (natively and in the WASM sandbox)
- [x] Fuzz the WASM host interface and the settings parsing. **proptest, not cargo-fuzz**: it runs on stable on all three CI OSes inside `cargo test`; cargo-fuzz needs nightly and libFuzzer, which is fragile on Windows/MSVC (the platform that ships first). Every `fuzz_*` test runs 256 cases in the normal run and 20 000 in CI's `fuzz` job (`PROPTEST_CASES`); proptest is a dev-dependency only, so the service binary is unchanged. Covered: `Value::parse_for`/`check_for` over any setting kind and value, `keycodes::Table::parse`/`format`, `macros::from_text`/`to_text` and VIA macro buffers from the keyboard, the fixture format, VIA definitions (random text, random JSON, and the test definition with random parts replaced: accepted keys must stay inside the matrix) and menu values from firmware, IPC lines (text, JSON, request-shaped JSON round-trip) and the service answering random requests, and the WASM host side of the interface (settings schemas, values, battery, storage limits and a damaged storage file). **Found and fixed:** a module range with `min > max` panicked in `check_for` (an abort in the release service) and the step rounding overflowed at the ends of `i64`; `\` before a non-ASCII character slipped past the macro text check
- [x] Detect running vendor apps and say so on the device page (`crates/ui/src/vendors.rs`): Razer Synapse (3 and 4) and Razer Central, Logitech G HUB and its agent, Logitech Gaming Software, Logi Options+, SteelSeries GG, and Samsung Easy Setting Box / Samsung Settings for Samsung monitors. Found by process name when a device page opens (one process-list snapshot, cached 5 s; nothing polls, and the service doesn't do it). An info banner "Razer Synapse is running" says it may change this mouse's settings too and how to stop it (DESIGN.md › States). On the dev machine it finds Synapse 4 (`RazerAppEngine`) and GG
- [x] Handle a busy device (exclusive access). hidapi errors that mean "another program has it" (Windows access denied / sharing violation, Linux `EBUSY`, macOS exclusive access) become a typed `Busy` error in `openperiph-core`, which survives the trip through WASM modules and IPC as text. The HID host notes vendor-defined interfaces a module found busy during discovery (system mouse/keyboard collections don't count), and the service lists those devices with `busy: true` instead of dropping them: no worker, no timer, requests answered at once with why. A device that turns busy while open stops its worker and becomes busy the same way. Only a rescan looks again: hotplug, resume, "Scan again", or **Try again** on the busy banner, which names the vendor app when one is running
- [x] Sleep/resume and fast user switching tests. Each user runs their own service, so when another user's session takes the console (`WTS_CONSOLE_DISCONNECT`, from `WTSRegisterSessionNotification` on a message-only window) the service closes every device and ignores hotplug, resume and rescans; when its session gets the console back it reopens them after the resume pause and puts its own profiles back. Service tests: settings come back after sleep (mice and monitors), stale events from before sleep are ignored, two quick resumes rescan once, a busy device is looked at again after resume, switching user lets go of devices and takes them back with the profile, a rescan pending when the user switches away is dropped; plus the earlier resume and monitor-retry tests

**Done when:** every module has fixture tests in CI, a busy device shows the "device busy" state without crashing, and sleep/resume tests pass.

Measured 2026-12-04 (release): service binary 7.83 MB of its 8 MB budget (7.81 before), idle and UI figures unchanged (`scripts/budget.ps1`). Checked on the dev machine 2026-12-04: the "Razer Synapse is running" banner on the Basilisk V3 Pro's page with Synapse running, and sleep/resume (settings came back after waking). **Postponed hardware checks** (covered by the service tests until then): the busy banner with a real program holding a device exclusively (no program on the dev machine is known to do that), and switching users with devices plugged in (the dev machine has one Windows user).

### Phase 10 — Packaging + release

- [x] Windows MSI (`packaging/windows/openperiph.wxs`, WiX v5 via `scripts/package-windows.ps1`; cargo-wix only drives WiX v3, which newer runners lack, and WiX 6+ adds a maintenance-fee EULA). Per-user into `%LOCALAPPDATA%\Programs\OpenPeriph`, no admin; Start menu shortcut to the window; registers the `OpenPeriph` AppUserModelID, and the service shows toasts under it once registered (portable copies keep PowerShell's); closes the running service and window before replacing files and starts the service after install; a full uninstall removes the `Run` entry and leaves `%APPDATA%\OpenPeriph` alone; a rebuild of the same version upgrades in place. Checked on the dev machine 2026-12-08: install over the hand-copied build, toast under OpenPeriph, clean uninstall, reinstall, same-version upgrade (one product left)
- [x] Portable zip: the three exes, `licenses/` (MIT, Apache-2.0, Inter OFL, Lucide ISC) and a README
- [x] winget manifest templates (`packaging/winget`), filled from a built MSI by `scripts/winget-manifest.ps1` (passes `winget validate`). Not submitted to winget-pkgs yet
- [x] Release workflow (`.github/workflows/release.yml`): a `v*` tag checks it against the Cargo.toml version, builds the release binaries, MSI, zip, checksums and winget manifest, and attaches them to a **draft** GitHub release; `workflow_dispatch` builds them as an artifact only. CI's Windows job builds the packages too
- [x] `scripts/install-local.ps1`: dev install (build release, stop the running service, copy the exes to the MSI's folder, start it)
- [ ] Code signing (SignPath, free for open source): waits for the SignPath application; marked as disabled TODO steps in `release.yml` (exes before packaging, then the MSI)
- [x] App icon: the app mark as `packaging/windows/openperiph.ico` (drawn by `make-icon.py`), in the three exes with version info (`packaging/windows/winres.rs`, +30 KB on the service) and in Apps & features. A final icon is still Open questions 2
- [x] Linux `.deb` and `.rpm` from one nfpm config (`packaging/linux/nfpm.yaml`, `scripts/package-linux.sh`): the three binaries in `/usr/bin`, udev rules `70-openperiph.rules` tagging every `hidraw` node and `i2c-dev` bus `uaccess` (the user at the seat gets access, nobody else), `i2c-dev` loaded at boot (`modules-load.d`), a desktop entry and scalable icon for the window, the licences (MIT, Apache-2.0, Inter OFL, Lucide ISC) in `/usr/share/licenses/openperiph`. The service is a systemd **user** unit (`openperiphd.service`), not enabled by default, like Windows' "Start at login" (`systemctl --user enable --now openperiphd`); the window also starts it when it isn't running. That matches what the Linux service does today: headless (no tray, no hotplug, the "Start at login" setting answers "not supported"). Built on Ubuntu 24.04, so glibc 2.39+ (Ubuntu 24.04, Debian 13, current Fedora). CI builds both on every PR and installs, runs and removes them in Ubuntu 24.04, Debian 13 and Fedora containers (`scripts/test-linux-package.sh`); `release.yml` attaches them to the draft release
- [x] AUR: `packaging/linux/aur/PKGBUILD` builds from the tag's source; CI builds, installs and removes it in an Arch container from the checkout, and the release attaches a copy with the version filled in. Not submitted to the AUR yet
- [ ] Linux on hardware: install the `.deb` on a desktop and check a device without root (uaccess ACL on `/dev/hidraw*`, DDC on `/dev/i2c-*`) and the window from the app menu. Flatpak later (hidraw access is difficult there)
- [ ] macOS: `.dmg`, notarisation (needs an Apple developer account), Input Monitoring permission prompt
- [x] Optional update check (off by default): compares GitHub release version, never downloads silently. Settings › Updates › **Check for updates** (`check_updates`, off). Only the UI process asks (`crates/ui/src/update.rs`), never the service: when the window opens, at most once a day (`update-check.txt` next to the logs; a failed try counts too), GitHub's latest published release (drafts and pre-releases left out), compared by semver with the running version. A newer one shows "Update" on the Settings entry and an About row "OpenPeriph X is available" with **Release page**; nothing is downloaded. Off sends nothing. `OPENPERIPH_RELEASES` points it at another release URL for testing. Checked on the dev machine 2026-12-09: on (found a newer test release), cached on reopening, quiet with no release published yet (404), off (no request)
- [ ] Release process: changelog, semver, signed artifacts. `CHANGELOG.md` (Keep a Changelog) gives the tag's release notes, tags are checked against the Cargo.toml version; signing is not done. v0.1.0 prepared 2026-12-10: CHANGELOG section, README install notes with the SmartScreen workaround and checksum check for unsigned builds

**Done when:** v1.0 installs on all three OSes from official packages.

### Phase 11 — Community

- [ ] `README.md` with screenshots, supported device list (generated from `index.json`)
- [x] `CONTRIBUTING.md`, code of conduct
- [x] "Write a module" guide: capture → decode → module → fixture tests → submit ([docs/writing-a-module.md](docs/writing-a-module.md))
- [x] Issue templates: "Support my device" (asks for `openperiph scan` output and a capture), bug report. The Unknown device page's "Open on GitHub" opens the Support my device form
- [x] Protocol notes folder (`docs/protocols/`) per vendor, written in our own words: Razer, SteelSeries, Logitech HID++

**Done when:** an outside contributor can add a device by following the guide alone.

### Phase 12 — Sound (Windows audio devices)

Eduard's ask (2026-12-12): tweak the PC speakers (a Realtek codec) from the app, switch the default audio device, and turn devices off without digging through the Control Panel. Lives in `crates/audio` (Windows Core Audio; Linux/macOS return "not supported" for now), used by the window and the CLI, not the service.

- [x] List outputs and inputs (working and turned off; unplugged/absent ones hidden like Windows' pickers), default device, volume and mute
- [x] Make a device the default for apps, media and calls (`IPolicyConfig::SetDefaultEndpoint`, the interface the Sound control panel uses; undocumented but stable since Windows 7)
- [x] Turn a device off or on (`IPolicyConfig::SetEndpointVisibility`, the panel's Disable/Enable)
- [x] Home: a Sound card opens the Audio section (default output menu, volume, mute); a Sound page lists every device; shortcuts to the Sound control panel and, when installed, Realtek Audio Console
- [x] CLI: `openperiph sound [list | default | volume | mute | enable | disable | panel | realtek]`
- [x] Follow changes made elsewhere: default switched in Windows, a headset plugged in, volume keys. The window reads again every 2 s while Home or Sound is shown (cheap, no COM callbacks); `IMMNotificationClient` would make it instant if ever needed
- [ ] Tray: a "Sound output" submenu to switch without opening the window (needs the audio crate in the service; cost is a COM call on click only)
- [x] Per-device options on the Sound page: own volume and mute, balance (channel volumes), format (sample rate / bit depth via `IPolicyConfig::SetDeviceFormat`, offering what `IAudioClient::IsFormatSupported` accepts in exclusive mode), audio enhancements (`PKEY_AudioEndpoint_Disable_SysFx` through `IPolicyConfig::SetPropertyValue`)
- [ ] Exclusive-mode switches, communications ducking
- [x] Equalizer (Eduard, 2026-12-12: both): Realtek's EQ, room correction and jack settings live in Realtek's own APO and driver with no public API, so the Realtek Audio Console button stays, captioned that it edits the driver's settings. A 10-band EQ with presets for any output goes through Equalizer APO (open source, separate install): the app writes `openperiph.txt` (one `Device: {guid}` block per curve) and includes it from `config.txt` once; without Equalizer APO the page links to it
- [ ] Per-app output (Windows 11 "App volume and device preferences", `IAudioPolicyConfigFactory`): undocumented and changed between builds; only if asked

**Done when:** switching output, volume and turning devices off never needs the Windows Sound panel.

---

## Order and milestones

```
Phase 0 ─► Phase 1 ─► Phase 2 ─► Phase 4 ─► Phase 5 ─► Phase 5b ─► Phase 6 ─► Phase 7 ─► Phase 10 (v1.0)
              Phase 3 (design) ──┘                                       Phase 8, 9, 11 run alongside 6–10
```

| Milestone | Phases | What you get |
|---|---|---|
| **v0.1 "Battery"** | 0–2 | Tray with battery for all your devices, CLI for settings |
| **v0.2 "Window"** | 3–5 | Full UI, profiles that stick |
| **v0.2.x "Lighting"** | 5b | Effects, colour and brightness for mice and keyboards |
| **v0.3 "Modules"** | 6–7 | Install support for any brand from the app |
| **v0.4 "Keys"** | 8 | VIA keymap editor |
| **v1.0** | 9–11 | Signed installers on 3 OSes, contributor guide |

## Risks

| Risk | Mitigation |
|---|---|
| Vendor apps lock devices or overwrite settings | Detect and explain (Phase 9); profiles re-apply on reconnect |
| Protocol changes in new firmware | Fixtures per firmware version; modules check versions and degrade to battery-only |
| Malicious community module | WASM sandbox, HID filter, signatures, Verified/Community tiers |
| wasmtime too heavy for the RAM budget | Load modules only while their device is present; fall back to `wasmi` |
| GPL code copied by accident | Review rule: GPL projects are cited as protocol references only, never copied |
| DDC/CI is slow or flaky on some monitors | Cache values, rate-limit writes, run DDC on its own thread |
| macOS signing/notarisation cost | Ship macOS last; community builds until then |
| Trademarks (Razer, Logitech… names, Apple look) | Use brand names only to describe compatibility, no logos; Apple-inspired, no Apple assets |

## Open questions

1. GitHub organisation/repo name (`openperiph-app`?).
2. ~~Logo and icon~~: Phase 3 proposes an app mark (the battery ring left open, DESIGN.md › Shapes); a final app icon for the installer is still open.
3. Who reviews Verified modules once there are other contributors?
4. Per-app profiles: Phase 5 or after v1.0?
