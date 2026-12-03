# Phase 8 — VIA keymap editor + macros: design proposal

Status: **proposal, waiting for approval.** Nothing is built yet.

## What I found first

1. **The QwertyKey75 (320f:5055) is not in `the-via/keyboards`.** 0x320F is the Evision chip vendor id; the only matches there are GMMK boards. Download alone can't cover it. For this keyboard the definition will come from a **local file** (the vendor's VIA JSON). A third-party v3 JSON for it exists on GitHub (no licence, so we don't ship or copy it). That file shows:
   - `matrix` 8 × 16, a KLE layout with `"row,col"` labels;
   - one custom menu, **Lighting › Backlight**, all on **channel 3** (`id_qmk_rgb_matrix_*`): Brightness 0–9 (value 1), Effect dropdown with 19 vendor effects (value 2), Effect speed 0–4 (value 3), Color (value 4, hue/sat), with `showIf` conditions;
   - 11 `customKeycodes` (2.4G / BT 1–3 / USB mode, Win lock, Win/Mac mode, battery, scan delay, "VIA V2 V3").
2. **Protocol 11 uses v3 definitions and channel commands.** The VIA app treats protocol ≥ 11 as v3 (definition, custom menus with `[cmd, channel, value]`), and only protocol < 11 as v2 (`lighting` presets with the old ids). So the Phase 0 note "v2 lighting ignores the standard commands" probably tried the wrong ids. The custom menu above should work with `0x07/0x08/0x09` on channel 3. **This needs a read-only check on the real keyboard first** (below).
3. **Keycode numbers depend on the protocol.** VIA keeps separate tables for protocol 10, 11, 12 and 13 (QMK renumbered layer, macro, lighting and custom keycodes in 0.19). Basic keys (`0x0000–0x00FF`) and mod combos (`0x0100–0x1FFF`) are the same everywhere; the rest is not. Writing a v12 `MO(1)` to a v11 board would assign a different key, so the keycode table is chosen by protocol and anything we don't know is shown as raw hex and never rewritten.
4. Download source: the VIA app fetches `https://www.usevia.app/definitions/v3/<vid*65536+pid>.json` (built from `the-via/keyboards`, GPL-3). We download it at runtime into the user's own folder and never bundle it.

## 1. Keyboard definitions

**Store (service side, no network).** `%APPDATA%\OpenPeriph\keyboards\<vvvv>-<pppp>.json` (the "data pack" tier in ARCHITECTURE.md), plus `<vvvv>-<pppp>.source` (one line: `usevia.app 2026-12-03`, or `file <name> 2026-12-03`). One definition per VID:PID; a new one replaces the old.

**Where it comes from (UI side).**

| Source | How | Notes |
|---|---|---|
| Download | UI fetches `usevia.app/definitions/v3/<id>.json` with the registry's fetch code (HTTPS only, 1 MB cap) when the user presses **Download definition** | Only when asked, like the registry. 404 → "This keyboard isn't in the VIA library. Load its definition from a file (the maker usually provides one)." |
| File | **Load from file…** (the vendor's JSON) | The realistic path for the QwertyKey75 |
| The keyboard itself | Vial boards can return their definition (LZMA-compressed) over raw HID | **Proposed as out of scope** (no Vial board here to test, and plain VIA has no such command). Open question 1 |

The UI parses and checks the file (valid v3 JSON, VID:PID matches the device, matrix ≤ 32 × 32, ≤ 16 layers, layout keys inside the matrix), then sends the **text** to the service: `SetDefinition { device, json }`. The service checks it again (size ≤ 512 KB, same checks), writes it atomically, and restarts only that keyboard's worker so its settings list updates (`DeviceAdded`). `RemoveDefinition { device }` forgets it.

**Parsing (`modules/via/src/definition.rs`).** Only the parts we use: `name`, `vendorId`/`productId`, `matrix`, `layouts.keymap` (KLE: x/y/w/h, `"row,col"` labels, layout-option labels `"row,col\n\n\n<group>,<choice>"` — we show the default choice of each option group in this phase), `layouts.labels`, `menus` (custom objects, and the built-in strings `qmk_backlight`, `qmk_rgblight`, `qmk_backlight_rgblight`, `qmk_rgb_matrix`, `qmk_led_matrix`), `keycodes`, `customKeycodes`. Unknown fields are ignored. v2-format files (with `lighting`) are accepted for protocol < 11 only.

**Strings.** `SettingDescriptor` uses `&'static str`. Definition labels are interned through a small bounded interner (moved from `crates/wasm-host/src/intern.rs` into `openperiph_core`, same 256 KB cap), so a definition loaded twice costs nothing extra.

## 2. Lighting (channels 1/2/3/5)

- **With a definition:** each custom menu becomes a settings section ("Backlight"); items map to the existing kinds: `range` → Range, `dropdown` → Choice (option labels tidied: `WAVE_MODE` → "Wave"), `toggle` → Toggle, `color` → Color (VIA stores hue + saturation; we convert to RGB at full value and back). `showIf` maps to `shown_when` when it is a set of `==`/`!=` tests on one dropdown joined by `&&`/`||` (the QwertyKey75's are); anything else is always shown. Setting ids `ch<channel>_<value>` (e.g. `ch3_2`), so profiles remember them. A set is `0x07` then a read-back `0x08`, then `0x09` save for the channel. `button` and `keycode` menu items are skipped this phase.
- **Without a definition, protocol ≥ 11:** probe channels 3, 2, 5, 1 as today, and offer the standard QMK menu for the channel found (brightness, effect, speed, colour), with QMK's own effect names in their enum order (written from QMK's headers as facts, not copied).
- **Protocol < 11 (v2):** the old ids (`0x80–0x83` rgblight, `0x09/0x0A` backlight) only when the definition's `lighting` says so. No guessing.
- No new UI: these are ordinary rows (DESIGN.md › Lighting).

## 3. Schema additions (`crates/core`)

Two new setting kinds, so mice can use the same editor later (D6: extend the schema, not the UI):

```rust
SettingKind::Keymap(KeymapSpec)   // a grid of remappable keys or buttons
SettingKind::Macro(MacroSpec)     // N macro slots in a byte budget

struct KeymapSpec {
    layers: u8,
    keys: Vec<KeySpec>,           // x, y, w, h (key units), matrix row/col, label
    keycodes: KeycodeSet,         // Qmk { protocol } | List(Vec<(u16, String)>) for mice
    custom: Vec<(String, String)> // definition customKeycodes: name, title
}
struct MacroSpec { count: u8, bytes: u16, keycodes: KeycodeSet }

Value::Keymap(Vec<Vec<u16>>)      // [layer][key index into KeymapSpec.keys]
Value::Macros(Vec<Vec<MacroStep>>)
enum MacroStep { Text(String), Tap(u16), Down(u16), Up(u16), Delay(u16 /* ms */) }
```

- `check_for` checks shape (layers × keys, ≤ `count` macros, encoded size ≤ `bytes`, codes allowed by the keycode set; a key's current unknown code may stay as it is).
- **Keymap and Macro settings are not part of profiles** this phase (they are stored on the keyboard; re-applying a keymap on every reconnect is EEPROM wear for no gain). The profile code skips them; backups (section 5) cover restore.
- `openperiph_core::keycodes`: QMK keycode tables for protocol 10/11 and 12/13 (name, label, category, code), `parse`/`format` (`KC_A`, `LCTL(KC_C)`, `MO(1)`, `LT(2,KC_SPC)`, `M3`, `0x7E05`).
- **WIT is unchanged this phase** (open question 2): adding variant cases to `setting-kind` is a breaking change for the three published WASM modules, and none of them has a known, safe button-remap protocol yet.

## 4. IPC additions (`PROTOCOL_VERSION` 1 → 2)

New kinds and values would make a version-1 UI fail to decode `GetSettings`, so the version goes to 2 (the UI and service ship together).

| Request | Reply | What |
|---|---|---|
| `GetSettings`, `Get`, `Set` | as now | Keymap and Macro travel as normal values. `Set` with a whole keymap: the module diffs it against what it last read and writes only changed keys |
| `GetDefinition { device }` | `Definition { info: Option<DefinitionInfo> }` | name, source, date; `None` = no definition |
| `SetDefinition { device, json }` | `Done` | checked, stored, worker restarted |
| `RemoveDefinition { device }` | `Done` | |
| `ListBackups { device }` | `Backups { backups: Vec<BackupInfo> }` | name, date, kind (original / before-edit / manual) |
| `Backup { device }` | `Backups` | a manual backup now |
| `RestoreBackup { device, name }` | `Done` | writes back differing keys and macros, with read-back |

Event: `SettingChanged` as now (source Client), so a second window or the CLI sees keymap edits.

CLI: `openperiph keymap <dev> [show [layer] | set <layer> <row,col> <code> | backup | backups | restore <name> | export <file> | import <file>]`, `openperiph macro <dev> [show | set <n> "<text>"]`, `openperiph definition <dev> [show | load <file> | remove]` (`load` sends the text over IPC; the CLI downloads nothing).

## 5. Writing safely ("can't brick it")

- **Allow-list of commands.** The VIA module only ever sends: `0x01, 0x02` (get keyboard value: layout options, firmware), `0x04/0x05` (get/set one key), `0x07/0x08/0x09` (custom value), `0x0C–0x0F` (macro count, size, get/set buffer), `0x11/0x12` (layer count, read keymap buffer). **Never** `0x06` keymap reset, `0x0A` EEPROM reset, `0x0B` bootloader jump, `0x10` macro reset, `0x13` buffer write. One `send()` choke point refuses anything else, and a test drives every write path and asserts the ids sent.
- **Bounds from the definition and the board.** A key is written only if it appears in the definition's layout, with `layer < layer count` (asked from the board) and row/col inside the matrix. Macros only inside `0x0D` buffer size, with exactly `count` terminators.
- **Read back after every write.** Key: `0x05` then `0x04`, compare. Macro: write chunks of 28 bytes, then read the whole buffer and compare. Lighting: `0x07`, `0x08` compare, then `0x09`. On a mismatch: stop, put the old value back (also read back), re-read the whole keymap so the UI shows the truth, and return an error ("The keyboard didn't keep the change to Esc on layer 1").
- **Backups before anything is written.** `%APPDATA%\OpenPeriph\backups\<device-id>\`:
  - `original.json`: the full keymap + macro buffer + layout options read the first time OpenPeriph sees the keyboard with a definition. **Never overwritten**; this is the "what was there before" restore.
  - `before-<date>.json`: taken automatically before the first write of each service session (keep the last 10).
  - Manual backups (button / CLI). Backup files are plain JSON (`{device, protocol, layers, matrix, keymap: [[u16]], macros: base64}`), so `export`/`import` use the same format.
  - Restore writes only differing keys, with read-back, and refuses a backup whose protocol, matrix or layer count doesn't match.
- Unknown codes on the board (vendor custom keycodes) are shown as hex and kept as they are unless the user assigns something else.
- All writes run on the device's worker thread as now; nothing writes during discovery.

## 6. UI

Mockups first (D4): new screens in `design/mockups/app.html` and a DESIGN.md section, for your OK before any Slint.

- **Device page (QwertyKey75).** New component for the new kinds, per DESIGN.md's kind → component table:
  - `Keymap` → **KeymapRow**: "Keymap · 4 layers" + **Edit keymap** (chevron) → opens the Keymap page.
  - `Macro` → **MacroRow**: "Macros · 3 of 16 used · 142 / 1024 bytes" + **Edit macros** → Macros page.
  - Lighting: ordinary rows from the definition (section "Backlight").
  - **No definition:** an info banner "OpenPeriph needs this keyboard's VIA definition to show its keys and lighting." with **Load from file…** (primary) and **Download** (tries usevia.app). About gains "Keyboard definition: QwertyKey75 · from file, 3 Dec" with **Change** / **Remove**.
- **Keymap page** (breadcrumb "QwertyKey75 › Keymap", same page width rules; the keyboard scales to fit, about 44 px per key unit at 720 px):
  - Layer tabs (segmented "Layer 0 … 3").
  - The keyboard drawn from the layout: rounded keys (radius 4) on `group`, the keycode's short label, selected key with the accent ring. Keys whose code differs from `original.json` get a small dot, so changes are visible.
  - Under it, the **keycode picker**: search field + category tabs (Basic, Modifiers, Media & system, Layers, Lighting, Macros, Keyboard (the definition's custom keycodes), Special (QMK: Reset/bootloader keys are **hidden**, so nobody assigns a key that jumps to the bootloader by accident), Any (type `LT(1,KC_SPC)` or hex)). Layer keys ask for the layer (MO, TG, TO, OSL, LT with a key). Picking a keycode writes it at once (no Save button) and moves selection to the next key; status line "Saved to the keyboard" or the error.
  - Toolbar: **Undo** (Ctrl+Z, last 50 changes, written back like any change), **Backups…** (list, **Restore original keymap**, **Back up now**). Restore is destructive → a confirmation dialog (DESIGN.md › Dialogs).
  - Keyboard: arrow keys move between keys by position, Enter jumps to the picker, Esc back; every key is a button named "Layer 1, Caps Lock key, assigned Control".
- **Macros page:** one row per macro slot `M0…M15`, each a text field in VIA's own syntax (`Hello{KC_LCTL,KC_C}{100}` = text, chord, 100 ms delay), validated as you type, applied on Enter/blur, with a bytes-used meter for the whole buffer.
- Budget: the keycode list is ~700 short rows in one Slint model, the keyboard ~90 rectangles; well under the 60 MB UI budget. The service only keeps the parsed definition subset (tens of KB) for keyboards that are plugged in.

## 7. Mouse button remap (generic kinds)

The kinds and the editor are generic (`KeycodeSet::List` for a mouse's actions, keys without a grid laid out as a list), and a native module test proves a fake mouse with `Keymap { layers: 1, keys: 5 }` renders and writes. **No vendor module gets remap this phase** (open question 2).

## 8. Tests

**With fixtures (CI):**
- Definition parsing: a hand-written fixture shaped like the QwertyKey75's (8 × 16 matrix, custom channel-3 menu, custom keycodes, a layout option), plus a small v3 definition with built-in menus, plus malformed ones (bad VID:PID, keys outside the matrix, huge files, wrong types).
- Menu → settings mapping, `showIf` → `shown_when`, hue/sat ↔ RGB round trip.
- Keycode tables: parse/format round trips for every named code in both numberings; `MO(1)` differs between protocol 11 and 12; unknown codes survive.
- Scripted HID (existing `ScriptedHid`): keymap read via `0x12`, per-key write + read-back, read-back mismatch → old value restored + error, macro buffer encode/decode/write/read-back, buffer overflow refused, lighting set + read-back + save, **forbidden command ids never sent** on any path, out-of-bounds keys refused before any HID traffic.
- Backups: `original.json` written once and never overwritten, `before-…` rotation, restore writes only differences, mismatched backup refused.
- IPC golden lines for the new requests and values; service test that `SetDefinition` restarts only that worker; profiles skip Keymap/Macro.
- UI model tests (`crates/ui/src/model.rs` style): layout scaling, labels, picker categories, Bootloader keys hidden.
- The `capture` tool records the new reads (keymap buffer, macros, custom values), so a real QwertyKey75 capture becomes a fixture.

**Needs you at the keyboard (in this order):**
1. **Read-only first:** `openperiph capture 320f:5055` (extended) — layer count, keymap buffer, macro count/size, channel 3 values 1–4. This tells us whether the channel commands answer at protocol 11 and that the keycodes decode sensibly, before anything is written.
2. Load the vendor definition file in the UI; lighting rows appear; change brightness, effect, colour; they stick after replug.
3. Remap one key on layer 1 (harmless, e.g. an F-key), type it, undo it; then a key on layer 0; check after replug.
4. Write a macro, assign it to a key, run it.
5. **Restore original keymap** and confirm the board types as before.
6. Budget script with the editor open.

## Build order (after OK)

1. Read-only: keycode tables, definition parser, VIA reads, extended `capture` → **ask you for check 1**.
2. Schema + IPC v2 + backups + safe writes (fixture-tested).
3. Lighting from definitions.
4. Mockups + DESIGN.md → **ask for your OK on the mockups**.
5. Slint: definition banner, Keymap page, picker, Macros page, backups.
6. CLI commands, docs (ARCHITECTURE.md, PLAN.md), fmt/clippy/test/budget → **hardware checks 2–6** → PR to `main`, stacked on #8 and #9.

## Open questions

1. **Vial "definition from the keyboard":** skip this phase (my recommendation; nothing here to test it on), or build it fixture-only?
2. **Mouse remap:** keep WIT at 0.1.0 and give no vendor module remap now (recommended), or bump WIT to 0.2.0 now (rebuild and re-sign the three modules, registry r2)?
3. **Keymaps in profiles:** leave them out (recommended, backups instead), or per-profile keymaps written on profile switch?
