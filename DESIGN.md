---
name: OpenPeriph
description: Calm, utility-first peripheral app at home on Windows 11, Apple-inspired, every device drawn from one generic settings schema.
colors:
  # Light
  mica: "#EEF0F5"
  layer: "#F7F8FB"
  group: "#FFFFFF"
  flyout: "#FBFBFD"
  selected: "#E3E6F7"
  stroke-layer: "#E1E4EC"
  stroke-divider: "#ECEEF3"
  control: "#FFFFFF"
  control-hover: "#F3F4F8"
  control-pressed: "#EAECF1"
  control-stroke: "#D3D6DF"
  stroke-control: "#7E8496"
  track: "#D5D9E3"
  text-1: "#1A1C22"
  text-2: "#5A5F6E"
  text-3: "#656A7A"
  text-disabled: "#A3A8B5"
  accent: "#4F5BD5"
  accent-hover: "#4450C6"
  accent-pressed: "#3A45B1"
  on-accent: "#FFFFFF"
  accent-subtle: "#E8EAFB"
  accent-text: "#3F4BC4"
  ok: "#278A4F"
  ok-text: "#1F7A45"
  ok-subtle: "#E3F3E9"
  warn: "#C07800"
  warn-text: "#9A5B00"
  warn-subtle: "#FBF0DC"
  crit: "#D93A3A"
  crit-text: "#C0262D"
  crit-subtle: "#FBE5E5"
  ring-track: "#DADDE6"
  # Dark
  dark-mica: "#1B1D23"
  dark-layer: "#202329"
  dark-group: "#2A2D35"
  dark-flyout: "#2A2D35"
  dark-selected: "#30344A"
  dark-stroke-layer: "#31343D"
  dark-stroke-divider: "#353843"
  dark-control: "#343843"
  dark-control-hover: "#3C404C"
  dark-control-pressed: "#2F323B"
  dark-control-stroke: "#4A4E5A"
  dark-stroke-control: "#7A7F8F"
  dark-track: "#454956"
  dark-text-1: "#F2F3F7"
  dark-text-2: "#B4B8C5"
  dark-text-3: "#9499A8"
  dark-text-disabled: "#5E6270"
  dark-accent: "#8B95FF"
  dark-accent-hover: "#9CA5FF"
  dark-accent-pressed: "#7A84EE"
  dark-on-accent: "#10133A"
  dark-accent-subtle: "#30344A"
  dark-accent-text: "#A3ABFF"
  dark-ok: "#5BD08A"
  dark-ok-text: "#6FD898"
  dark-ok-subtle: "#213A2D"
  dark-warn: "#F0B44C"
  dark-warn-text: "#F3BE62"
  dark-warn-subtle: "#3D3221"
  dark-crit: "#FF7A7A"
  dark-crit-text: "#FF8A8A"
  dark-crit-subtle: "#42272A"
  dark-ring-track: "#3B3F4A"
  # Mockup desktop only (not part of the app)
  stage-wallpaper: "#C9D1E2"
  dark-stage-wallpaper: "#12141A"
typography:
  display:
    fontFamily: "Inter, Segoe UI Variable Text, sans-serif"
    fontSize: "28px"
    fontWeight: 650
    lineHeight: "34px"
    letterSpacing: "-0.02em"
  title:
    fontFamily: "Inter, Segoe UI Variable Text, sans-serif"
    fontSize: "20px"
    fontWeight: 600
    lineHeight: "26px"
    letterSpacing: "-0.01em"
  subtitle:
    fontFamily: "Inter, Segoe UI Variable Text, sans-serif"
    fontSize: "16px"
    fontWeight: 600
    lineHeight: "22px"
  body:
    fontFamily: "Inter, Segoe UI Variable Text, sans-serif"
    fontSize: "14px"
    fontWeight: 400
    lineHeight: "20px"
  body-strong:
    fontFamily: "Inter, Segoe UI Variable Text, sans-serif"
    fontSize: "14px"
    fontWeight: 600
    lineHeight: "20px"
  caption:
    fontFamily: "Inter, Segoe UI Variable Text, sans-serif"
    fontSize: "12px"
    fontWeight: 400
    lineHeight: "16px"
  code:
    fontFamily: "Cascadia Mono, Consolas, monospace"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: "20px"
rounded:
  segment: "4px"
  control: "6px"
  window: "8px"
  group: "10px"
  pill: "999px"
spacing:
  "1": "4px"
  "2": "8px"
  "3": "12px"
  "4": "16px"
  "5": "20px"
  "6": "24px"
  "8": "32px"
  "10": "40px"
  "12": "48px"
components:
  button-standard:
    backgroundColor: "{colors.group}"
    textColor: "{colors.text-1}"
    typography: "{typography.body-strong}"
    rounded: "{rounded.control}"
    padding: "0 14px"
    height: "32px"
  button-primary:
    backgroundColor: "{colors.accent}"
    textColor: "{colors.on-accent}"
    typography: "{typography.body-strong}"
    rounded: "{rounded.control}"
    padding: "0 14px"
    height: "32px"
  button-primary-hover:
    backgroundColor: "{colors.accent-hover}"
  button-primary-pressed:
    backgroundColor: "{colors.accent-pressed}"
  setting-row:
    backgroundColor: "{colors.group}"
    textColor: "{colors.text-1}"
    typography: "{typography.body}"
    padding: "10px 16px"
    height: "56px"
  setting-group:
    backgroundColor: "{colors.group}"
    rounded: "{rounded.group}"
  sidebar-item-selected:
    backgroundColor: "{colors.selected}"
    textColor: "{colors.text-1}"
    rounded: "{rounded.control}"
    height: "40px"
  chip-ok:
    backgroundColor: "{colors.ok-subtle}"
    textColor: "{colors.ok-text}"
    typography: "{typography.caption}"
    rounded: "{rounded.pill}"
    height: "22px"
  chip-crit:
    backgroundColor: "{colors.crit-subtle}"
    textColor: "{colors.crit-text}"
    typography: "{typography.caption}"
    rounded: "{rounded.pill}"
    height: "22px"
  segmented-track:
    backgroundColor: "{colors.mica}"
    rounded: "{rounded.control}"
  segmented-selected:
    backgroundColor: "{colors.group}"
    textColor: "{colors.text-1}"
    rounded: "4px"
    height: "26px"
  flyout:
    backgroundColor: "{colors.flyout}"
    rounded: "{rounded.window}"
    width: "360px"
---

# OpenPeriph design system

Mockups: [`design/mockups/`](design/mockups/index.html) (open `index.html` through any local web server; every screen has light and dark). The CSS there (`tokens.css`, `ui.css`) is the reference implementation of this file. Product context: [PRODUCT.md](PRODUCT.md).

**Design rules for contributors:** [`design/rules/index.html`](design/rules/index.html) is the short rulebook every UI change must follow: the window skeleton, spacing, the Clear and Glass looks, which control to use for what, how controls read and write settings, wording, accessibility, and a PR checklist. Read it before touching the UI.

**Looks:** Settings › Look picks **Clear** (default, solid surfaces) or **Glass** (`Theme.look-glass`: see-through sidebar and groups over a glow in the shown device's light colour, `Theme.glow`). Layout, controls and words are the same in both. `OPENPERIPH_LOOK=clear|glass` overrides it for screenshots.

**Approved look (2026-12, "Clear and Glass themes" canvas):** where this file and the canvas differ, the canvas wins. Controls are Apple-style pills: buttons and pop-up buttons 36 px pills; segmented controls a pill track (3 px inset) with content-sized pill segments, the choice lifted and semibold; sliders a 6 px track with a 38 × 24 white capsule thumb (in Glass it lifts into a clear lens while dragged); switches 52 × 30, green when on. Groups are 12 px radius (20 in Glass) with hairlines inset 20 px; section headings 16 px semibold with an optional 13 px line under them. The page column is 600 px with 40 px sides; page titles 28 px. The sidebar shows each device on two lines (name, then battery and state, or its kind). Lighting colour rows are a line of eight swatches plus a custom colour; lighting with several zones has Basic (one colour, effect and brightness for the whole device) and Advanced (one line per zone: effect menu, colour, brightness, and a chevron that opens its swatches and slider). The keymap puts the selected key and the keycode picker (search, category chips, keys) side by side under the keyboard. Settings starts with Appearance: Clear and Glass as two preview cards. Onboarding uses the same stepper track, switches and right-aligned badges. `openperiph-ui --onboarding --demo --state 2` shows a setup step with sample data.

**Home (2026-12, chosen from the canvas's Home cards):** the window opens on Home, the first sidebar entry. It shows every device as a card in two columns (one when narrow or with large text): a 40 px battery ring, name, maker and kind, the battery and its state on the right (a green bolt when charging, red "Low" at the low-battery threshold, "Off"), and a chevron; the card's top opens the device page. Under a hairline sits one quick control: the module's first `quick` setting, else the device's first main setting it can read back (slider with its value, segmented control or menu, switch), else an Edit button for the keymap, beside the device's light colour. The line under the title counts the devices and names any that need charging. When the shown device drops out (a mouse moving from its dongle to its cable), the window goes to Home, and back to that device's page if it returns within a minute while Home is still shown.

## Overview

A peripheral utility that feels like part of Windows 11, not a gamer dashboard. No RGB-lit panels, no product renders, no per-vendor screens: one generic device page renders every device from the settings schema its module provides.

- **Calm.** Neutral Mica surfaces, one indigo accent, colour only where it means something (value, selection, primary action, battery state).
- **Apple-inspired structure.** Inset grouped rows like Apple's Settings, a sidebar of devices, values changed in place with no Save buttons.
- **At home on Windows 11.** Windows title bar and caption buttons, 8 px window corners, Mica-style base layer with a content layer on top, two-tone focus ring, standard Windows keyboard behaviour.
- **Signature: the battery ring.** Every device glyph sits inside a thin ring that is also its battery gauge. It appears in the sidebar (28 px), the tray (40 px) and the device header (72 px), and the app mark is the same ring left open. Nothing else in the UI is decorative.

Everything must be drawable in **Slint** without web-only effects: flat colours, 1 px strokes, one drop shadow per element, no backdrop blur. "Mica-like" means a flat tinted base colour; Phase 4 may switch the window backdrop to real Mica (DWM `DWMSBT_MAINWINDOW`) where the toolkit allows, with these colours as the fallback.

## Colors

Strategy: **restrained**. Cool-tinted neutrals (hue ≈ 230°) plus one accent. Light and dark are both first-class; the app follows the Windows app mode by default.

### Primary

- **Accent** `#4F5BD5` light / `#8B95FF` dark: slider fill, switch on, selected sidebar bar, primary buttons, links, focus of fields. Distinct from Windows' default blue so OpenPeriph is recognisable; **Settings › Accent colour › Windows** swaps it for the system accent (then derive hover/pressed by ±8 % lightness and re-check 4.5:1 for text on it).
- Accent text on surfaces uses `accent-text` (`#3F4BC4` / `#A3ABFF`), not `accent`.

### Neutral

| Role | Light | Dark | Used for |
|---|---|---|---|
| `mica` | `#EEF0F5` | `#1B1D23` | Window base, sidebar, footers |
| `layer` | `#F7F8FB` | `#202329` | Content layer (rounded top-left corner, 1 px stroke) |
| `group` | `#FFFFFF` | `#2A2D35` | Grouped rows, cards, field and button fills |
| `flyout` | `#FBFBFD` | `#2A2D35` | Tray popup, menus, popovers, dialogs |
| `selected` | `#E3E6F7` | `#30344A` | Selected sidebar item |
| `stroke-layer` | `#E1E4EC` | `#31343D` | Outline of layers, groups, flyouts |
| `stroke-divider` | `#ECEEF3` | `#353843` | Between rows |
| `control` | `#FFFFFF` | `#343843` | Standard button fill, neutral counts; a step above `group` in dark so a button reads as a button |
| `control-hover` / `control-pressed` | `#F3F4F8` / `#EAECF1` | `#3C404C` / `#2F323B` | Standard button hover and press |
| `control-stroke` | `#D3D6DF` | `#4A4E5A` | Standard button and count edge (decorative: the label identifies the button) |
| `stroke-control` | `#7E8496` | `#7A7F8F` | Boundaries that identify a control (switch off, slider thumb, field underline): ≥ 3:1 |
| `text-1` | `#1A1C22` | `#F2F3F7` | Primary text |
| `text-2` | `#5A5F6E` | `#B4B8C5` | Secondary text, descriptions |
| `text-3` | `#656A7A` | `#9499A8` | Tertiary text, section labels, slider bounds |

### Status (battery only, plus banners)

| State | Rule | Ring / icon | Text | Subtle fill |
|---|---|---|---|---|
| ok | > 30 % | `#278A4F` / `#5BD08A` | `#1F7A45` / `#6FD898` | `#E3F3E9` / `#213A2D` |
| warn | 16–30 % | `#C07800` / `#F0B44C` | `#9A5B00` / `#F3BE62` | `#FBF0DC` / `#3D3221` |
| crit | ≤ 15 % | `#D93A3A` / `#FF7A7A` | `#C0262D` / `#FF8A8A` | `#FBE5E5` / `#42272A` |

### Named rules

- **One colour, one meaning.** Green/amber/red only ever mean battery state or the matching banner (error = crit, busy/community = warn). Never decoration.
- **Never colour alone.** Every battery state also has a number (“14 %”) and, when low or charging, a text chip or label (“Low battery”, “Charging”); charging adds a bolt badge.

### Contrast (WCAG 2.2, computed from the hex values)

| Pair | Light | Dark |
|---|---|---|
| text-1 on mica | 14.9:1 | 15.2:1 |
| text-2 on group | 6.4:1 | 7.0:1 |
| text-3 on mica / group | 4.7:1 / 5.4:1 | 5.9:1 / 4.8:1 |
| accent on group (fill vs surface) | 5.5:1 | 5.1:1 |
| on-accent on accent (button text) | 5.5:1 | 6.7:1 |
| accent-text on accent-subtle | 5.8:1 | — |
| ok-text / warn-text / crit-text on group | 5.4 / 5.4 / 5.9:1 | 7.1 / 7.4 / 5.5:1 |
| stroke-control on group (UI boundary) | 3.7:1 | 3.5:1 |
| text-1 on control (button label) | 17.0:1 | 10.6:1 |
| text-2 on control (neutral count) | 6.4:1 | 5.9:1 |
| warn ring / crit ring on group | 3.8:1 / 4.6:1 | 7.4:1 / 5.5:1 |

Disabled content (busy, off) is exempt but stays readable at 50 % opacity and is still announced by screen readers.

**Windows contrast themes:** when high contrast is on, drop the palette and use system colours (Slint: read the contrast theme and map `Canvas`, `CanvasText`, `Highlight`, `HighlightText`, `ButtonText`, `GrayText`). Rings use `Highlight` on a `GrayText` track. See the `forced-colors` block in `ui.css`.

## Typography

**Inter** (variable, bundled under OFL, `design/mockups/fonts/`), with Segoe UI Variable as the Windows fallback. Never SF Pro. Two weights carry hierarchy (400, 600; 650 for the device name). Tabular numerals (`tnum`) on every value, percentage and ID so numbers don't jump while a slider moves. Monospace (Cascadia Mono → Consolas) is only for identifiers and commands: device IDs, USB IDs, module ids, `openperiph capture`.

### Hierarchy

| Token | Size / line | Weight | Use |
|---|---|---|---|
| display | 28 / 34, −0.02 em | 650 | Device name in the page header, onboarding titles |
| title | 20 / 26, −0.01 em | 600 | Page title (Modules, Settings), empty-state title |
| subtitle | 16 / 22 | 600 | Battery percentage, dialog title, onboarding lead (400) |
| body | 14 / 20 | 400 | Everything else; setting labels |
| body-strong | 14 / 20 | 600 | Section headings, buttons (500), module names |
| caption | 12 / 16 | 400–500 | Descriptions, sidebar group label, units, bounds, chips |

Minimum size is 12 px (≥ Windows' 9 pt minimum; Apple desktop minimum 10 pt).

### Text size

All type tokens multiply by `text-scale` = Windows **Settings › Accessibility › Text size** (100–225 %, `UISettings.TextScaleFactor`). Control and row heights scale with it; the sidebar widens up to 1.4×. Rows wrap: when a label and its control no longer fit side by side the control moves under the label, and a segmented Choice becomes a menu. Checked at 150 % (tray) and 200 % (window) in the mockups.

## Layout

- **4 px grid.** Spacing tokens 4, 8, 12, 16, 20, 24, 32, 40, 48.
- **Main window:** default 1040 × 680, minimum 600 × 460, resizable. Title bar 40 px (Windows caption buttons 46 × 40, close hover `#C42B1C`). Sidebar 248 px on `mica`; content layer on `layer` with an 8 px top-left radius. Page content max 720 px wide, centred, padding 28/32.
- **Narrow window (< 860 px):** the sidebar collapses to a 64 px rail of battery rings and icons; names move to tooltips and accessible names. The Windows "hide/show navigation" convention: no separate toggle needed.
- **Sidebar order:** Devices (in discovery order, battery devices first is not enforced; names without the maker, "Basilisk V3 Pro", the full name in the tooltip and accessible name), then **Other devices** (devices with no module yet, with a neutral count) directly under the list, then a spacer, then Modules and Settings at the bottom (Windows NavigationView convention; nothing critical lives there).
- **Device page:** header (72 px ring, name, maker · kind, battery %, state chip; the module is in About) → banner if any → **Profile** (devices with settings; see Profiles) → one section per schema `section`, in module order → "About this device" (module, device ID, USB ID, all copyable). 28 px between sections, 8 px between a section heading and its group.
- **Setting row:** min 56 px, padding 10 × 16, label + optional description on the left, control right-aligned. Range rows stack: label and number field on the first line, slider full width below.
- **Tray popup:** 360 px wide, anchored 12 px above the taskbar's right end, max height = screen − 72 px with internal scrolling and a sticky footer. Order: Battery (rings 40 px) → Profiles (only devices with two or more) → Quick settings → Also connected → footer (Open OpenPeriph).
- **Onboarding:** its own 760 × 600 window, stepper (Scan · Devices · Modules · Permissions · Done), content column padding 24/64, footer with Back / primary on the right.

## Elevation & Depth

Three levels, never more:

| Level | Surface | Depth cue |
|---|---|---|
| 0 Base | `mica` | none |
| 1 Layer | `layer`, `group` | 1 px `stroke-layer`, no shadow |
| 2 Flyout | tray popup, menus, popovers | 1 px stroke + `0 8px 24px` shadow at 14 % (dark 45 %) |
| 3 Dialog / window | confirm dialogs, the window itself | 1 px stroke + `0 24px 48px` at 22 % (dark 55 %) |

Slider thumbs carry a small `0 1px 3px` shadow. One shadow per element (Slint `drop-shadow-*`).

## Shapes

Radii: 4 px (segments, swatches, presets), **6 px controls** (buttons, fields, menus, segmented track), **8 px windows and flyouts** (Windows 11), **10 px grouped rows**, pill for chips, switches and counts. Circles for rings, slider thumbs and empty-state marks.

### Icons

**Lucide** (ISC licence, lucide.dev), 24-unit grid, **1.75 stroke**, round caps and joins, drawn at 16 px (rows, buttons), 20 px (sidebar), 24 px (empty states), 30 px inside the 72 px ring. Icons inherit text colour. Device kinds: Mouse → `mouse`, Keyboard → `keyboard`, Headset → `headphones`, Monitor → `monitor`, Receiver/Other/unknown → `cpu`. Modules → `package`, Settings → `settings-2`, Unknown → `circle-help`, Charging → `zap`, Busy → `lock`, Error → `circle-alert`, Off → `power`, Verified → `shield-check`, Community → `users`. The mockups inline hand-copied paths; Phase 4 imports the official SVGs into Slint (`@image-url`) with the licence file.

### App mark

The battery ring left open: a 300° arc (stroke 3 on a 24 grid, round caps) with a dot in the gap, in the accent colour. Used in the title bar (16 px), tray icon (16/20 px), onboarding (56–72 px) and About.

**Low battery:** while any device is at or below the alert threshold and not charging, the whole mark turns `crit` red in the tray icon, the tray popup header and the window title bar, and the tray tooltip names the device and its level ("OpenPeriph: Arctis Nova 7 battery low (14 %)"). It returns to the accent as soon as the device charges or is removed. Red replaces Phase 1's amber tray icon. The tooltip carries the meaning, so the colour is never the only signal.

## Components

### SettingKind → component (the contract that keeps the UI generic)

Each `SettingKind` maps to exactly **one** component. Modules choose the kind and the optional schema fields; the UI chooses the presentation. No component knows a vendor.

| SettingKind | Component | Presentation rules | Accessibility |
|---|---|---|---|
| `Range { min, max, step }` | **RangeRow**: slider + number field | Stacked row. Field shows the value with `unit`; slider full width with min/max bounds below (thousands separated). Tick marks when (max − min) / step ≤ 10. Field accepts typing; Up/Down step, Shift ×10; out-of-range input clamps to the nearest step. Changes apply on release / Enter, live while dragging only if the module marks it cheap | Slider: role slider, name = label, value text "1600 DPI". Field: "DPI value in DPI" |
| `Toggle` | **ToggleRow**: switch | Switch 40 × 20 on the right with an "On"/"Off" text beside it, so state never relies on fill colour alone | role switch, checked state, name = label |
| `Choice(options)` | **ChoiceRow**: segmented *or* menu | Segmented control (equal-width segments) when ≤ 4 options, each ≤ 10 characters, **and** it fits the row at the current text size; otherwise a menu button (ComboBox). Same component, same value | Segmented: radio group, one tab stop, arrows move and select. Menu: combobox |
| `Info` | **InfoRow**: read-only value | Value right-aligned in `text-2`, selectable. Identifiers (`mono`) in code type with a Copy button that confirms with a check for 1.5 s | Text with its label; Copy button named "Copy <label>" |
| `Keymap` | **KeymapRow**: summary + **Edit keymap** | Description "4 layers · changes are saved on the keyboard"; the button (chevron) opens the Keymap page (§ Keymaps and macros) | Button named "Edit keymap", described by the label |
| `Macro` | **MacroRow**: summary + **Edit macros** | Description "3 of 16 used · 142 of 1024 bytes"; the button opens the Macros page | Button named "Edit macros" |
| `Color` | **ColorRow**: swatch button + popover | 24 px swatch + hex. Popover (264 px, level 2): saturation/value area, hue strip, hex field, 8 presets. Applies on release; Esc restores the previous colour | Button "Logo colour, current #00FF6A"; area and hue are sliders with value text; presets a radio group |

Planned schema fields (Phase 4) and how the UI uses them: `section` → groups rows under a heading, module order kept; `order` → order within a section; `unit` → number field suffix and value text; `description` → caption under the label; `advanced` → hidden under a "More settings" disclosure at the end of the section; `icon` → unused on rows for now (kept for the tray). Proposed addition: **`quick: bool`** — the shell shows quick settings in the tray popup (at most 4 across all devices).

Example, a mouse's **Sensor** section (Razer module, `design/mockups/data.js`): DPI (Range); **DPI stages** (Choice 1–5, "The DPI button steps through these"); **Stage 1…5** (Range, each with `shown_when` on the count, so only the stages in use show); **Current stage** (Choice); Polling rate (Choice). No vendor-specific screen: stages are ordinary rows, and profiles keep them like any setting.

Row states:

- **Live** (default): value read from the device.
- **Last set:** when the device can't report a setting (the Arctis Nova 7's auto-off), its section gets the footnote "This headset can't report this setting, so it shows the value OpenPeriph last set. It's set again whenever the headset connects." Values are never presented as read. The value comes from the device's profile, so it survives restarts.
- **Disabled:** device busy or off. Rows stay visible at 50 % opacity and are disabled (not removed), so screen readers still read the values; the banner above explains why.
- **Write failed:** the control returns to its previous value and an inline caption in `crit-text` says what happened ("The mouse didn't accept the change. Try again.").
- **Saving:** right after the label, while a change is on its way: a 12 px spinner and "Applying…" (`text-3`); when the device has it, a check and "Saved to Game" (`ok-text`, the active profile; "Saved" without profiles) for 1.5 s, then nothing. It sits on the label's line so the row doesn't move. Screen readers get it in the row's name ("Polling rate: Saved to Game").
- **Updating:** a device page opened before shows its last values at once and reads the device again in the background; the header's chip row says "Updating…" with a spinner until the new values arrive. Only a first visit shows skeleton rows.

### Battery ring

Stroke 2.25 / 3 / 4 px at 28 / 40 / 72 px; the 28 and 40 px rings scale with text size up to 1.5× so the mark never shrinks below its label. Track `ring-track`; level arc from 12 o'clock clockwise, round caps, colour by state. Charging adds a bolt badge (bottom-right, `group` fill, 1 px stroke). No battery (wired, monitors) → track only in `stroke-layer`. Device off → track only, glyph in `text-3`. Last known (read failed) → level arc in `text-3`, no charging badge, chip "Last read 2 min ago". When a new level arrives the arc sweeps to it (400 ms, ease-out); reduced motion jumps.

### Buttons

Standard (`control` fill, 1 px `control-stroke`, `control-hover` / `control-pressed`), primary (accent fill with a 1 px darker edge; one per view, the action that moves forward), subtle (transparent, hover fill), icon-only (32 × 32, always with an accessible name and tooltip), danger (subtle with `crit-text`; always followed by a confirmation). Height 32 (× text scale), padding 0 14, 8 px icon gap, label in sentence case. Disabled: 40 % opacity; when there's a reason ("A device always keeps one profile") it's the tooltip and the accessible description, and the button still shows it on hover.

### Tooltips

One bubble per window, drawn last: `text-1` fill, `group`-coloured caption text, 6 px radius, centred under its control and kept inside the window. It appears after 500 ms of hover, or at once on keyboard focus, and goes with the pointer, the focus or the page. Used for icon-only buttons (their name), disabled buttons with a reason, and the sidebar when it's a rail or a name is shortened (the full name and battery in words). Never the only place something is said.

### Banners

Full-width inside the page, 10 px radius, icon + bold title + one or two sentences + up to two actions. Kinds: neutral (loading, device off), info (`accent-subtle`), warn (busy, community module), crit (error). Copy says what happened and what to do; it never apologises.

### States

| State | Where | Pattern |
|---|---|---|
| Setup (first run, or Settings › Devices › **Run setup again**) | Own window | "We found 3 devices" counts only devices OpenPeriph can work with (ready, or a module fits); "2 other devices have no module yet" is a closed disclosure under them |
| Empty (no devices) | Main window | Centred mark, "No devices found", one sentence, **Scan again** (primary) + Browse modules |
| No settings | Device page | Inline empty card: "No settings yet" + why (module knows the device, no settings described) |
| Loading | Device page | Header shows at once; banner with spinner "Reading settings…" + reason (DDC/CI is slow); skeleton rows matching the expected count, pulsing gently (opacity 1 → 0.55, 1.6 s; static with reduced motion) |
| Error | Device page | Crit banner "Couldn't read settings from <device>" + Try again (primary) + Open log folder; About section still shown |
| Device busy | Device page | Warn banner "<Vendor app> is using this mouse" + how to stop it (tray icon, Task Manager › Startup apps) + Try again; settings disabled. "Another app is using this mouse" when no known vendor app runs. Try again asks the service to look for it again (it never retries by itself) |
| Vendor app running | Device page | Info banner "Razer Synapse is running" + "It may change this mouse's settings too, so yours may not stick." + that app's way to stop it; after the state banners, and the page works as usual. Only for apps that drive this device's brand (USB vendor id, or the monitor's maker) |
| Device off | Device page | Neutral banner "The headset is off"; settings disabled; ring shows track only |
| Device without a module | Own page, under **Other devices** in the sidebar (a neutral count, not an alert) | Header "MSI · No module yet". An info banner **Look for a module** reads the module registry when pressed (D9); then either "“Razer” supports this device" + "Verified module. It will be able to talk to Razer devices (USB 1532), and nothing else." + **Install Razer** (primary; "Installing…", errors in the banner), or "No module supports it yet" (neutral). Installed, the device's own page opens. Below: USB ID with copy, usage page, capture command with copy, "Open on GitHub" for a Support my device issue |

### Profiles

Every device with a setting that can change has profiles (PLAN.md Phase 5): named sets of values, one of them active. Changing a setting anywhere (window, tray, CLI, or on the device itself) saves it to the active profile, and the active profile is put back whenever the device appears: service start, replug, rescan, waking the PC, a headset turning back on. There is no Save button and no "apply profile" step; a profile is simply what the device returns to. Every device starts with one profile, **Default**.

**Device page › Profile** (mockup: `app.html#device/basilisk`, states `…/profile-new`, `profile-rename`, `profile-error`, `profile-delete`). A normal section, first after the banners, because it decides every value below it:

1. **Active profile**: a ChoiceRow (segmented for ≤ 4 short names, otherwise a menu, same rule as any Choice), description "Changes are saved to it and put back when the mouse reconnects". Picking one applies it at once; the rows below update as the device takes each value.
2. **Actions row** (48 px, padding 8 × 12): subtle buttons **New profile** (`plus`), **Rename** (`pencil`), **Delete** (`trash-2`, `crit-text`; disabled with one profile, tooltip "A device always keeps one profile"). The row changes in place, nothing else on the page moves:
   - *New / Rename*: a text field (accessible name "Name of the new profile" / "New name for Game", 32 characters max) + **Create** / **Rename** (primary) + **Cancel** (subtle). Enter confirms, Esc cancels. A new profile starts as a copy of the active one and becomes active. Errors appear under the field in `crit-text` with `circle-alert` ("There's already a profile called “Work”."); names are unique ignoring case.
   - *Delete*: "Delete “Game”?" (body-strong) + "Its saved settings are removed and the mouse switches to “Default”." (caption) + **Cancel** (standard, focused) + **Delete** (`crit-text`). Esc cancels. This is the one destructive confirmation done in place rather than as a dialog: what's deleted is small, visible right there, and recreated in two clicks.

With only one profile the group is a single row: "Profile: Default" + the same description, with **New profile** (subtle, `plus`) and an icon-only **Rename** (`pencil`) on the right; there's nothing to choose between and nothing to delete yet, so neither the segmented control nor Delete shows. The second profile brings the full group back.

**Import…** (subtle, `download`) asks for another app's profile export and adds its profiles beside the existing ones; the active profile stays. Each starts as a copy of the active one with the file's values on top, so whatever the file doesn't mention keeps today's value; a name in use gets " (2)". A line under the actions says what was added and what came across ("League: DPI 1800, Sensitivity clutch: Middle click"), naming what couldn't be read instead of dropping it silently. The reader is the shared `openperiph-import` crate (Razer Synapse `.synapse4` today); the CLI has `openperiph profile <dev> import <file>`.

**Profiles that follow the mouse.** A mouse with on-board profiles (Razer) has a setting `onboard_profile`. When the mouse's own profile button changes it, the service switches to the OpenPeriph profile that names that on-board profile (if several do, the one with the same name, as an import names them), and applies it: lighting, colour and all. That's how a profile's colour shows under the mouse as it does with Synapse. Profiles imported without an on-board slot use the factory profile 1, as Synapse does, so their buttons never overwrite another on-board profile.

While the device is busy or off the whole group is disabled like the rows (50 %).

**Tray popup › Profiles**: one compact ChoiceRow per device with two or more profiles, labelled with the device name. Devices with only Default don't appear, so the group is absent until someone makes a second profile. Picking applies at once, like every popup control.

### Lighting

Lighting has no row components of its own (PLAN.md Phase 5b): every lighting control is an ordinary SettingKind row. Modules mark each lighting setting with a **lighting role** (`SettingDescriptor::lighting` in crates/core: effect, colour or brightness); the zone is the setting's section ("Logo lighting", "Scroll wheel lighting", "Underglow lighting", "Backlight"). The window groups by role, never by vendor or by guessing from names. A module without roles (built before them) shows its zones as ordinary sections. A zone has up to three rows, only those the device supports:

1. **Effect**: a ChoiceRow, normally segmented: Off · Static · Breathing · Spectrum (a device may offer fewer, or its own names).
2. **Colour**: a ColorRow, shown only while the effect uses it (Static, Breathing); under Off and Spectrum the row is hidden, since a control that does nothing reads as broken. Hidden, the colour is kept (and saved in the profile) and comes back with Static or Breathing. The row appears and disappears in place, without moving focus off the Effect row. It never switches the effect by itself. In the schema this is `SettingDescriptor::shown_when` (crates/core): any setting can be shown only for some values of another.
3. **Brightness**: a RangeRow (0–100 %, or the device's own range).

**One device, several zones.** A device with two or more zones gets one **Lighting** section where its first zone was, after its other sections and before About. Mockup: `app.html#device/basilisk`.

- On top, one group of **All zones** rows: Effect, Colour, Brightness, each writing the same value to every zone that has it. The description under the label says "All zones".
  - Effect offers the effects every zone has. Brightness appears only when every zone has the same range. Colour appears while some zone shows its colour.
  - When the zones differ, the row's description says "Mixed: the zones differ"; Effect then has no option selected and Colour shows an empty swatch and "Mixed". Choosing a value makes them the same. Hidden colours (a zone on Spectrum) don't count.
- Below, a subtle disclosure button **Customise each zone** (chevron right/down) with the zones' names after it in caption text ("Logo, scroll wheel, underglow"). Open, it shows each zone as a small caption heading ("Logo") over its own group of today's rows, indented 12 px. It **starts open when the zones differ**, so nothing is hidden or overwritten without the user seeing it; otherwise it starts closed. A change in a zone updates the All zones rows in place.
- A device with **one zone** keeps it as an ordinary section, named after the zone (QwertyKey75: "Backlight").

**One lighting for every device.** When at least one device has lighting roles, the sidebar shows **Lighting** (lightbulb icon) after the devices, before Unknown devices. Mockup: `app.html#lighting`. The page has:

- Title "Lighting" and one sentence: "One effect and colour for every device that follows it. Each change is saved to the device’s active profile."
- **All devices**: Effect (the common effects Off · Static · Breathing · Spectrum that some device has) and Colour (hidden under Off and Spectrum, like a zone's; until a colour is chosen it shows an empty swatch and "Not set", and choosing an effect writes no colour).
- **Devices**: one ToggleRow per device with lighting, named after the device, described "Follows all-device lighting" when on and "Own lighting" when off. Turning it on applies the current choice to that device at once.

A change writes the effect and colour to every zone of every device that follows, as ordinary changes, so each lands in that device's active profile; brightness is left to each device. Effects are matched by their common names (Static ↔ Solid, Breathing ↔ Breathe, Spectrum ↔ Cycle all or Rainbow; crates/core `lighting::common_effect`). A following device without the chosen effect keeps its own, and a caption under All devices names it ("QwertyKey75 has no Spectrum effect, so it keeps its own."). **Changing a device's own lighting on its page turns its switch off**, so the two never fight. The choice and the switches live in `config.toml` (`[lighting]`: `effect`, `color`, `follow`); a device not listed follows.

**Accessibility.** The Lighting section and each zone are groups named after their heading. The disclosure is one button whose name includes its state and the zones ("Customise each zone, collapsed: Logo, scroll wheel, underglow"); Enter or Space toggles it, and the zone rows follow it in tab order. All zones rows are read like any row, description included ("Effect, Mixed: the zones differ"). No new colours: headings use `text-2` caption text and rows the usual tokens, so the contrast table above covers them.

A white-only device (G610) gets Effect and Brightness, no Colour. A device that can't report its lighting (G610) shows the usual "last set" footnote, under the Lighting section. A device with no brightness control (G502 HERO) gets Effect and Colour only. Mockups: `app.html#device/g610`, `#device/g502`.

Lighting rows are never quick settings, and the tray popup doesn't show them. Profiles remember them like any setting, so a zone switched off in the "Work" profile comes back off.

### Buttons

A mouse's remappable buttons are ordinary `Choice` settings whose options all name a category: `"Keyboard › Ctrl"`, `"Multimedia › Mute"`. When a section has three or more such choices with the same options, the UI shows them as a **button map** instead of rows (`crates/ui/src/buttons.rs`, `ui/buttons.slint`): the buttons listed on both sides of a plain mouse, each with its name and what it does now; click one, and the panel under it shows the categories on the left (in the order the options first name them) and that category's actions as tiles, the current one filled with the accent. Picking a tile sets the choice. It opens on the category of the button's current action. Other rows of the section (a layer switch) stay rows above the map. The CLI and profiles see plain choices, so nothing else changes; modules order categories the way the vendor's own app does (Razer: Mouse, Sensitivity, Keyboard, Switch profile, Multimedia, Windows shortcuts, Other).

### Keymaps and macros

A keyboard that speaks VIA (PLAN.md Phase 8) can be remapped without the VIA web app. Mockups: `app.html#device/qk75`, `#device/qk75/nodef`, `#device/qk75/nodef-404`, `#keymap/qk75` (states `layer1`, `layers`, `any`, `error`, `backups`), `#macros/qk75` (state `error`).

**The definition.** VIA keyboards describe their layout and lighting menus in a JSON *definition*. OpenPeriph keeps one per USB ID. Until it has one, the device page shows an info banner, first after the header: "OpenPeriph needs this keyboard’s VIA definition" + one sentence + **Load from file…** (primary) and **Download** (subtle; fetches it from the VIA library, only when pressed). If the library doesn’t have it, the banner says so and keeps only **Load from file…**. Without a definition the keyboard still shows what the protocol alone gives (standard lighting rows, if any). About gains a row "Keyboard definition: QwertyKey75 · from file qk75.json, 3 Dec" with **Change…** and **Remove**. A definition for another USB ID, or one that isn’t a VIA v3 definition, is refused with the reason under the banner.

**Device page.** The keymap and macros are one section, **Keys**, of two rows (KeymapRow, MacroRow), followed by the lighting the definition describes, as ordinary rows (§ Lighting; a lighting control appears only for the effects that use it, like Colour). Keymaps and macros are stored on the keyboard itself, so profiles don’t include them; lighting rows are in profiles as usual.

**Keymap page** (a back button "← QwertyKey75" above the title "Keymap"; Esc, Alt+← and the mouse's back button do the same; same page width as every page):

1. Header actions: **Undo** (subtle, Ctrl+Z, the last 50 changes of this visit, each written back like any change) and **Backups…**.
2. **Layer** segmented control (Layer 0 … n−1).
3. The keyboard, drawn from the definition’s layout and scaled to fit the page: keys are 4 px-radius buttons on `bg-mica` with the keycode’s short label in caption size (two words go on two lines, "Page / Down"; long labels shrink to 8 px); a transparent key (falls through to the layer below) shows ▽ in `text-3`; the selected key gets the accent ring and `accent-subtle` fill; a key changed since the page opened carries a 5 px accent dot, so changes are visible at a glance. Only the layout options the keyboard reports are drawn.
4. The **selected key** card: "Selected key · Layer 0" (caption), the key's name (subtitle), "Now: Esc (KC_ESC)", and what to do: "Choose what it should do below, or click another key." On the right "Saved on the keyboard" (`ok-text`, check icon) after a write, or the error in `crit-text`.
5. The **keycode picker**: a search field, then a fixed-height panel (280 px × text size) with the categories down its left (Basic, Modifiers, Media, Mouse, Layers, Lighting, Macros, Keyboard, Special, Any; Lighting, Macros and Keyboard only when the keyboard has them; selected = `hover` fill and a 3 px accent bar) and the keycode buttons (76 × 40, labels on up to two lines) scrolling on their own beside them, so the keyboard and the card stay in view. *Keyboard* lists the definition’s own keycodes. *Layers* asks for the kind (MO, TG, TO, OSL, TT, DF, described under it) and the layer (segmented controls), then **Assign**; LT (layer while held, a key when tapped) is typed in *Any*. *Any* takes a QMK name (`LCTL(KC_C)`, `LT(1,KC_SPC)`) or a hex code, explained as it’s typed ("Space when tapped, layer 1 while held"). Keys that restart the keyboard into its bootloader, or reset its memory, are never offered and are refused when typed.

Picking a keycode writes it at once, as everywhere in OpenPeriph (no Save button), then moves the selection to the next key. Every write is read back: if the keyboard didn’t keep it, the old keycode is put back and the status line says so ("The keyboard didn’t keep the change to Del on layer 1, so it was put back.").

**Backups** (a panel that opens under the header, so the keyboard stays in view): OpenPeriph keeps the keymap and macros it first found (**Original**, never overwritten), a copy before each editing session (the last 10) and copies made with **Back up now**. Times are local and read as days: "Today, 14:05", "Yesterday, 09:12", "3 Dec, 14:05". Only the three newest "Before editing" copies show; the rest fold behind **Show 7 older copies from before editing**. Each has **Restore…**; restoring is destructive, so it asks first, in the backup’s own row: the title as a question ("Restore “As first found” from Today, 14:05?"), then what would change, read from the backup before anything is written ("3 keys go back: 1 on Layer 0, 2 on Layer 1"), with those keys outlined on the keyboard above (2 px `text-1`), and **Show as code** for a line per key ("Layer 0  Esc: KC_B -> KC_ESC"). Then **Restore** writes only what differs; the current keymap is backed up first.

**Macros page** (the same back button, title "Macros", one sentence): a meter of the keyboard’s macro memory ("142 of 1,024 bytes", 4 px bar) and one row per slot, M0 … M15, each a monospaced text field in VIA’s own macro syntax, explained in a footnote: text types as is, `{KC_F5}` taps a key, `{KC_LCTL,KC_C}` presses keys together, `{+KC_LSFT}` / `{-KC_LSFT}` hold and release, `{100}` waits 100 ms. A change is checked as it’s typed and saved on Enter or when the field loses focus; a mistake is shown under the field (`crit-text`, "A { isn’t closed. Write `\{` for a literal brace.") and nothing is written. A macro that wouldn’t fit in memory is refused the same way.

**Keyboard and screen readers.** The keyboard is one tab stop; arrow keys move between keys by position, Enter moves to the picker, Esc back to the key. Each key is a button named "Layer 1, Caps Lock key, assigned Control" (plus ", changed"). Picker categories are tabs (one tab stop, arrows move); the grid is a listbox. The status line is a live region.

### Tray popup

Opens on tray left-click, closes on Esc, focus loss or a second click. Battery devices as 52 px rows (40 px ring, name, status text, large percentage). Profiles and Quick settings use the normal row components in groups, each under a caption heading; a write-only setting's row says "· last set" after the device name. At large text sizes the footer note wraps above the button. Other devices as compact 36 px rows. Every row opens the device in the main window.

### On-screen overlay (OSD)

Mockup: `design/mockups/osd.html`. A small borderless panel (340 px, level 2 flyout surface) centred 24 px above the taskbar, where Windows 11 shows volume and brightness. Two triggers only:

1. **A device changed a setting itself** (the mouse's DPI button, a headset's own sidetone button) and the module reports it as a `SettingChanged` event. Changes made from OpenPeriph's own UI never show it. Rendered by `SettingKind`, like the rows: Range → big tabular value + unit, "was …", a fill bar with min/max; Choice → value + one segment per option; Toggle → On/Off. Hides 1.6 s after the last change; each new change updates the same panel in place and restarts the timer (rapid DPI presses don't stack). It always shows the newest value; while it stays up, "was …" keeps the value from before the first press, and another setting that moved with it (the DPI stage with the DPI) updates the device page without replacing what the panel shows.

   Devices that can't tell the host (the Razer's DPI button reaches Windows only on collections it keeps to itself) list those settings as *watched*, and the service reads them: every 150 ms while there was keyboard or mouse input in the last 3 s (or a watched setting just changed), every 2 s until 30 s without input, never when the PC is idle. A press shows within about 0.2 s; there is no driver.
2. **Low battery**, once per discharge with the existing rules (threshold from Settings, re-armed by charging or +5 %). `crit` variant: red-tinted border, percentage in `crit-text`, one sentence. Stays 5 s.

Header: the device's 40 px battery ring, the setting name (caption) and the device name. Hovering keeps it open; clicking opens that device in the main window. It never takes focus or steals keyboard input, and is announced to screen readers (UIA notification event, "Basilisk V3 Pro DPI 2200"). Reduced motion: no rise, just appears. Settings › Notifications: **Show alerts as** On screen / Windows (notification centre), **Show changes made on the device** (on by default).

Implementation note: the service (`openperiphd`) shows it, because the UI process isn't running most of the time. Draw it with a plain Win32 layered, topmost, no-activate window (`WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW`) and GDI/Direct2D, created on demand and destroyed after hiding, so the idle budget is untouched; do not load Slint into the service.

### Dialogs

Only for destructive confirmations (remove module). Restoring a keymap backup asks in its row instead (§ Keymaps and macros). Title as a question, one sentence of consequence, **Cancel** focused by default, destructive action on the right. Esc cancels.

### Motion

| Token | Value | Use |
|---|---|---|
| fast | 120 ms, `cubic-bezier(0.2, 0, 0, 1)` | Hover, press, switch fill |
| standard | 200 ms, `cubic-bezier(0.16, 1, 0.3, 1)` | Page change (fade + 4 px rise), flyout open (fade + 8 px rise), switch knob |
| slow | 400 ms, ease-out | Battery ring sweep |

One moment of character: the ring sweep. Reduced motion (Windows **Animation effects** off) sets every duration to 0 and stops spinners and shimmer.

### Keyboard

- Tab order: sidebar (one tab stop; Up/Down/Home/End move, Enter opens) → page content top to bottom → footer actions. **F6** jumps between sidebar and page.
- Segmented controls and tabs: one tab stop, arrows move. Sliders: arrows step, Page Up/Down ×10, Home/End min/max. Number fields: Up/Down step.
- Two-tone focus ring on everything: 2 px `text-1` outside + 1 px `group` inside (inverted in dark), offset 1 px.
- Ctrl+, opens Settings; Esc closes popovers, dialogs and the tray popup, and goes back from the Keymap and Macros pages (so do Alt+← and the mouse's back button).

## Do's and Don'ts

**Do**

- Render every device through the five row components. If a device needs something they can't show, extend the schema, not the UI.
- Show the battery as ring + number + words.
- Say where a value came from ("last set") and why something is unavailable (busy, off, slow).
- Keep one primary button per view.
- Use real device and module names; brand names only to describe compatibility, never logos.

**Don't**

- No vendor-specific screens, colours, logos or product renders.
- No RGB/neon decoration, gradients, glass or blur in content.
- No Save buttons: settings apply when changed.
- No telemetry prompts, accounts, ratings prompts or "what's new" on launch.
- No colour-only meaning, no state hidden in a tooltip only.
- No SF Pro, SF Symbols or Apple artwork.
