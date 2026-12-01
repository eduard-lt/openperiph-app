# Design review: OpenPeriph Phase 3 mockups (apple-design / HIG)

Reviewed: every screen in `design/mockups/` in light and dark, at 1180 × 800, plus a 760 px window, Windows text size 150 % (tray) and 200 % (window). Contrast computed from the token hex values, not sampled from screenshots. Platform: native Slint app on Windows 11, Apple-inspired; Inter and Lucide are fixed constraints. HIG pages used: `accessibility.md`, `typography.md`, `color.md`, `layout.md`, `designing-for-macos.md`, `sidebars.md`, `toggles.md`, `segmented-controls.md`, `sliders.md`, `dark-mode.md`, plus the skill's cross-platform notes.

## Summary

First pass rating: **Critical issues** (2 Critical, 5 High). After fixes: **Good**: no Critical or High findings left; a few Medium/Low items are recorded below as accepted or deferred to Phase 4.

Thesis: one calm, generic device page that renders any brand from its schema. It will be remembered by the **battery ring**: the device glyph and its charge in one thin arc, repeated from sidebar to tray to header, and left open as the app mark.

## Critical (fixed)

1. **Text didn't scale with the system text size.** All type was fixed px; at Windows text size 200 % nothing changed, and when forced larger, labels wrapped one word per line next to wide controls.
   *Why:* `accessibility.md › Vision`: "Support larger text sizes… give people the option to enlarge text by at least 200 percent."
   *Fix:* every type token, control height and row height multiplies by `--text-scale` (Windows `UISettings.TextScaleFactor`); rows wrap so the control moves under its label; a segmented Choice that no longer fits becomes a menu; sidebar widens up to 1.4×; the tray popup scrolls inside a max height with a sticky footer. Checked at 150 % and 200 %.
2. **The mockup window was exposed as `role="application"`**, which turns off screen-reader browse mode for the whole window and hides the structure of the grouped rows.
   *Why:* `accessibility.md › Mobility` (assistive technologies must be able to reach everything) and the WAI-ARIA authoring practices.
   *Fix:* role removed; the page uses landmarks (`nav`, `main`), headings per section and labelled groups.

## Improvements

- **High (fixed): no answer for increased contrast.** *Why:* `accessibility.md › Vision`: "ensure it at least provides a higher contrast color scheme when the system setting Increase Contrast is turned on." *Fix:* Windows contrast themes hand all colours to the system palette (`forced-colors` block in `ui.css`, rule in DESIGN.md › Colors).
- **High (fixed): fixed-size window.** *Why:* `designing-for-macos.md › Best practices`: "Let people resize, hide, show, and move your windows." *Fix:* window is resizable (min 600 × 460); below 860 px the sidebar collapses to a 64 px rail of rings with tooltips and accessible names.
- **High (fixed): "last set" honesty covered only one section.** The Arctis Nova 7 can't report any setting, but only Audio carried the note; "Turn off when idle" looked live. *Fix:* the note appears under every section of a write-only device.
- **High (fixed): disabled settings were removed from the accessibility tree** (`inert`), so a screen-reader user on a busy device heard nothing. *Fix:* controls are disabled, not hidden; values are still read.
- **High (fixed): destructive action without confirmation.** Removing a module was a single click. *Why:* HIG Interaction lens (destructive actions get a warning and Cancel). *Fix:* confirmation dialog, Cancel focused by default, consequence in one sentence.
- **Medium (fixed): sidebar was ten tab stops** before the content. *Fix:* one tab stop with Up/Down/Home/End (Windows NavigationView), F6 between sidebar and page.
- **Medium (fixed): segments had unequal widths.** *Why:* `segmented-controls.md › Best practices`: "In general, keep segment size consistent." *Fix:* equal-width grid.
- **Medium (fixed): Unknown devices (with its count) sat at the bottom of the sidebar.** *Why:* `sidebars.md › Desktop`: "Avoid putting critical information or actions at the bottom of a sidebar." *Fix:* moved directly under the device list. Modules and Settings stay at the bottom, the Windows NavigationView convention; neither is critical.
- **Medium (accepted): app-level Appearance setting (System / Light / Dark).** `dark-mode.md › Best practices` says to avoid it. Windows 11 first-party apps (Notepad, Terminal, Photos) offer exactly this, and the default is System, so it stays; Windows convention wins on Windows.
- **Medium (deferred to Phase 4): slider track** `#D5D9E3` on white is 1.4:1. The track itself isn't needed to identify the control: the thumb outline (3.7:1) and accent fill (5.5:1) are. Revisit if Slint's slider draws no thumb border.
- **Low (accepted): module permissions mention HID usage pages** ("page ffc0"). Jargon for most people, but the audience is enthusiasts and the detail is what makes the permission checkable.
- **Low (deferred): number fields have no stepper buttons.** `sliders.md › Best practices` suggests a text field *and* stepper; Up/Down already step. Consider in Phase 4 if testing shows people miss it.

## Craft notes

- Point of view: present and quiet. The ring is the one signature; everything else is plain grouped rows, which is the right call for a utility opened for seconds at a time.
- Not a template: none of the three generated-UI defaults; the palette comes from Windows' cool neutrals with an indigo that is deliberately not Windows blue.
- Remove one accessory: nothing obvious; the "Changes apply right away" note in the tray footer is the most removable, kept because there are no Save buttons anywhere.

## What works

- Battery state is never colour-only: ring + number + words ("14 %", "Low battery", "Charging" with a bolt).
- Honest states: busy names the vendor app and how to stop it; loading explains that DDC/CI is slow; the unknown-device page gives the exact capture command.
- One component per SettingKind, demonstrated on real devices; Choice adapts between segmented and menu by content and space, not by vendor.
- Contrast: all text pairs ≥ 4.5:1 in both themes (table in DESIGN.md).

## Platform notes

- Windows, not macOS: the menu-bar rule from `designing-for-macos.md` doesn't apply; Windows apps put commands in the window. Keyboard shortcuts follow Windows (F6, Ctrl+,, Esc).
- Slint: every effect used is drawable natively (flat fills, 1 px strokes, one drop shadow, arcs via `Path`). Real Mica is optional; the tinted base colour is the fallback.
