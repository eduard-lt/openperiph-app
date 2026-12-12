# Changelog

All notable changes to OpenPeriph. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow
[Semantic Versioning](https://semver.org/).

To release: move the **Unreleased** entries under a new `## [x.y.z] - date`
heading, set `version` in `Cargo.toml` to match, and push the tag `vx.y.z`.
The release workflow uses that section as the release notes.

## [Unreleased]

### Added

- Razer Basilisk V3 Pro, the extras from Synapse: scrolling mode (Tactile or
  Free-spin), Smart-Reel, scroll acceleration, sleep timer and low power
  mode for wireless, switching the on-board profile, and button mapping in
  both layers (Standard and Hypershift) of the active on-board profile.
  Razer module 0.3.0.
- Razer: the on-board profile menu lists only the profiles the mouse has,
  by the names Synapse gave them, so profiles made in Synapse show up as
  they are.
- Import profiles from Razer Synapse (`.synapse4` exports): DPI stages,
  polling rate, scroll settings, button actions, lighting colour and
  brightness. **Import…** on the device page, or
  `openperiph profile <dev> import <file>`.
- A profile that names an on-board profile follows the mouse: pressing its
  profile button switches to that profile, with its lighting.
- Button mapping like Synapse: the buttons around a mouse; click one and
  pick its action from categories (Mouse, Sensitivity, Keyboard with every
  key, Switch profile, Multimedia, Windows shortcuts). Razer module 0.4.0.

## [0.1.0] - 2026-12-10

First release. Windows and Linux.

### Added

- Background service `openperiphd` with a tray icon: battery and charging for
  every device, low-battery notifications, start with Windows, an on-screen
  overlay for DPI and battery changes.
- Window `openperiph-ui` (runs only while open): device pages built from each
  device's settings, profiles, lighting, modules, app settings, onboarding.
- Command line `openperiph`: scan, get and set settings, profiles, and
  `capture` for recording a device's protocol.
- Built-in support for QMK/VIA keyboards (layers, keymap editor, macros,
  lighting), DDC/CI monitors (brightness, contrast) and standard HID battery
  reporting.
- Vendor modules (SteelSeries Arctis Nova 7, Razer Basilisk V3 Pro,
  Logitech HID++ 2.0) as sandboxed WASM, installed from the signed module
  registry.
- Profiles per device that come back after replug, sleep and user switching.
- Notes on running vendor apps (Synapse, G HUB, GG and others) and a
  "device busy" state when one holds a device.
- Windows packages: a per-user MSI (no admin rights) and a portable zip;
  notifications under OpenPeriph's own name when installed by the MSI.
- Linux packages: `.deb` and `.rpm` (x86_64, glibc 2.39+) and an AUR
  PKGBUILD, with udev rules giving the logged-in user access to HID devices
  and I2C buses for DDC/CI, a desktop entry, and a systemd user unit for the
  service.
- Optional update check (off by default, Settings › Updates): at most once
  a day while the window is open, compares the latest GitHub release with the
  running version and links to its release page. Nothing is downloaded.
- Razer Basilisk V3 Pro: DPI stages (how many, each stage's DPI, the
  current stage), in the Sensor section and kept in profiles. A profile puts
  its DPI back after the current stage, so a DPI that isn't one of the
  stages is kept. DPI and stages go to the mouse's active on-board profile
  (Synapse may leave a profile other than the factory one active). Razer
  module 0.2.0.
- The DPI button shows on screen within about 0.2 s: settings a device
  changes by itself are read every 150 ms while the PC is in use (every 2 s
  after a few seconds without input, never when idle). Rapid presses update
  one overlay, which says what the DPI was before the first press.
- Lighting: a device with several zones gets one Lighting section with
  "All zones" effect, colour and brightness, and "Customise each zone" for
  the rest. A Lighting page sets one effect and colour for every device, with
  a switch per device to follow it.
- Clearer window: "Applying…" and "Saved to ‹profile›" on each change, last
  values shown at once on pages opened before, tooltips, shorter device
  names, and permissions in words ("Razer devices (USB 1532)").
- Other devices: **Look for a module** offers the module that fits and
  installs it from the registry. Settings › Devices gains **Scan again** and
  **Run setup again**.
- Keymap: a back button (also Esc, Alt+← and the mouse's back button), a
  card for the selected key, and a roomier key picker. Restoring a backup
  first shows which keys would change.
- Start with Windows: the switch in setup takes effect (also when setup is
  closed with the window's X), and turning it on in OpenPeriph clears an
  earlier "Disabled" in Windows' Startup apps.

### Not yet

- Code signing: the Windows builds are unsigned until the SignPath
  application is approved, so SmartScreen warns on first run (README ›
  Install says how to get past it and check the download).
- macOS packages.
- Linux: tray, hotplug and the start-at-login toggle (the service runs
  headless there; start it at login with its systemd user unit).
