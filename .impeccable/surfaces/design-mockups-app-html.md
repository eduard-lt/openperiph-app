---
version: 1
slug: "design-mockups-app-html"
primary_target: "design/mockups/app.html"
related_targets: ["design/mockups/tray.html","design/mockups/onboarding.html"]
---

# Surface: OpenPeriph app (tray popup, main window, onboarding)

Mode: Operate. Users check battery, change a setting once, or set up a new device; most visits are seconds long.

## Direction contract

THESIS: A peripheral utility that feels like part of Windows 11, not a gamer dashboard. Refuses the category default: dark RGB-lit panels, per-vendor screens, product renders and neon. One generic page renders every device from its schema.

OWN-WORLD: Cool-tinted Mica neutrals (flat tint, Slint-drawable), indigo accent #4F5BD5 / #8B95FF used only for value, selection and primary action; green/amber/red only for battery state. Inter, tabular numerals for every value. Inset grouped rows (Apple Settings) on a Windows 11 layer surface, 8–10 px radii, 1 px strokes, one soft shadow for flyouts. Lucide line icons at 1.75 stroke.

STORY: The user sees every device and its charge at once, understands which values are live and which are "last set", changes a value in place, and closes the window.

FIRST VIEWPORT: Main window 1040×680: 248 px Mica sidebar (device list with battery rings, then Unknown devices, Modules, Settings), content layer with device header (64 px battery ring around the device glyph, name, maker · kind · module, charge) then schema sections as grouped rows, controls right-aligned. Tray popup 360 px: device rings first, then quick controls, then Open.

FORM: Pinned by the brief, not rolled. seed: none (pinned) — "calm, utility-first, Apple-inspired but at home on Windows 11 (light and dark, Mica-like surfaces)"; PLAN.md: "Tray popup: device list with battery rings, quick toggles" and "Main window: device sidebar + device page rendered from the settings schema". Signature move: the battery ring, one thin arc per device that is also its identity glyph, sweeping to the new level when a report arrives.

FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
