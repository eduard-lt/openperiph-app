# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Stack

The shipped UI is a native desktop app in **Slint** (Rust), Windows 11 first, then Linux and macOS (PLAN.md D3, D10). Design work happens as static HTML/CSS mockups in `design/mockups/`, which are then rebuilt in Slint from `DESIGN.md` tokens (PLAN.md D4). The mockups may only use effects Slint can draw natively: no backdrop blur beyond a flat Mica-like tint, no CSS-only filters, no web fonts other than the bundled Inter.

## Users

PC enthusiasts and gamers with three to six peripherals from different brands (a Razer mouse, a SteelSeries headset, a Logitech keyboard, a VIA keyboard, a couple of monitors) who want the vendor apps (G HUB, Synapse, SteelSeries GG) gone. They know what DPI, polling rate and sidetone are. They open the app rarely: to check a battery, change a setting once, or set up a new device. Most of the time they only see the tray icon.

## Product Purpose

One small, open app that replaces the vendor apps for battery levels and the core settings of mice, keyboards, headsets and monitors of any brand. Success: the background service stays under its idle budget (< 10 MB RAM, ~0 % CPU), every supported setting can be changed from one window, and the user never needs a vendor app again for the 90 % case.

## Positioning

Vendor-neutral and modular: the UI contains no vendor code. Each module describes its device's settings with a generic schema (Range, Toggle, Choice, Info, and later Color), and one generic device page renders them. A new device needs a module, not UI work. No telemetry, no account, auto-update off by default.

## Operating Context

- Always-on service `openperiphd` with a tray icon; the window (`openperiph-ui`) only exists while open and exits on close.
- Typical moments: glance at battery in the tray popup; open the window to change DPI or sidetone; first run (onboarding) finds devices and suggests modules; a device is busy because a vendor app still holds it.
- Dev-machine devices used as real sample data: SteelSeries Arctis Nova 7 (battery, sidetone Off/Low/Medium/High, mic volume 0–100 % in 8 steps, auto-off Never/1/5/10/15/30/60 min), Razer Basilisk V3 Pro (battery, DPI 100–30000 step 50, polling 125/500/1000 Hz), Logitech G502 HERO wired (DPI), Logitech G610 keyboard, RDR QwertyKey75 (VIA: protocol, layers), two DDC/CI monitors (brightness, contrast).

## Capabilities and Constraints

- Setting kinds today: `Range {min,max,step}`, `Toggle`, `Choice(list)`, `Info` (read-only). Planned: `Color` (Phase 4/5b). Planned schema fields: `section`, `order`, `unit`, `advanced`, `description`, `icon`.
- Some devices cannot report their settings (Nova 7): the shown value is the last one set.
- Modules: built-in (VIA, DDC, HID battery) and installable WASM modules with a HID permission filter, Verified and Community tiers (Phase 6–7).
- Font: Inter bundled (Segoe UI Variable allowed on Windows). No SF Pro / SF Symbols, no Apple assets. Icons from an open-licence set.
- Undecided: GitHub org name; who reviews Verified modules.

## Brand Commitments

- Name: **OpenPeriph**. A simple geometric app mark is in scope for Phase 3 and may be replaced later.
- Accent: a fixed OpenPeriph accent by default, with an app setting to use the Windows accent colour instead.
- Voice: plain, short, factual. Brand names appear only to describe compatibility, never as logos.

## Evidence on Hand

Real device names, VID/PIDs and setting ranges from the modules in `modules/` and PLAN.md's hardware table. No screenshots, testimonials or user numbers exist; do not invent them.

## Product Principles

1. Quiet by default: the app is a utility you forget is running.
2. Generic over special: every setting renders through the schema; no vendor-specific screens.
3. Honest about the device: show when a value is "last set" rather than read, when a device is busy, and why.
4. Nothing leaves the machine: no telemetry, no accounts, no silent updates.

## Accessibility & Inclusion

WCAG 2.2 AA contrast in both themes, complete keyboard-only operation, a screen-reader name and value on every control (Slint exposes accessible-role/label/value), and respect for reduced motion and Windows high-contrast settings.
