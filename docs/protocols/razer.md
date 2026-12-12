# Razer mice

Module: `modules/razer`. Facts first learned from openrazer (GPL-2.0, used as
documentation only), then checked on a Basilisk V3 Pro.

## Transport

- Interface 0, the mouse collection (usage page `0x0001`, usage `0x0002`).
  Other collections of the same receiver don't declare the report.
- 90-byte feature reports, report id 0. The host sends a request with
  `SET_REPORT`, waits a few milliseconds, and reads the answer back with
  `GET_REPORT` on the same report.

## Report layout

| Byte | Meaning |
|---|---|
| 0 | Status (in replies): `01` busy, `02` ok, `03` failed, `04` timeout (mouse asleep or off), `05` not supported |
| 1 | Transaction id (`0x1F` on the Basilisk V3 Pro; varies by model) |
| 2–3 | Remaining packets (0) |
| 4 | Protocol type (0) |
| 5 | Data size: number of argument bytes |
| 6 | Command class |
| 7 | Command id. Bit 7 set = read (`0x85`), clear = write (`0x05`) |
| 8–87 | Arguments |
| 88 | Checksum: XOR of bytes 2 to 87 |
| 89 | Reserved |

A reply echoes class and id. While the status is busy, read again.

## Commands

`VARSTORE` (`0x01`) keeps a value in working memory until power off.
For the DPI commands (`04/…`) that first byte is really the **on-board
profile id**: DPI and the stages live in one table per profile, 1 is the
factory profile and Synapse adds more (up to 5). Writing profile 1 while
another is active changes nothing you can feel, so OpenPeriph names the
active profile (`05/84`). Lighting is device-wide and keeps `0x01`.
Profile numbering from the
[rz3 protocol notes](https://github.com/cemozkeser/rz3/blob/main/docs/PROTOCOL.md)
(Basilisk V3 Pro 35K); still to be checked on the `00ab`.

| Class/id | Size | Arguments → reply | What |
|---|---|---|---|
| `07/80` | 2 | → `_ level` (0–255) | Battery level (shown as level × 100 / 255) |
| `07/84` | 2 | → `_ charging` (0/1) | Charging |
| `05/84` | 1 | → `profile` | Active on-board profile (1–5) |
| `04/85` | 7 | `profile` → `_ x_hi x_lo y_hi y_lo` | DPI (big-endian, X and Y) |
| `04/05` | 7 | `profile x_hi x_lo y_hi y_lo 00 00` | Set DPI |
| `04/86` | 38 | `profile` → `_ current count` + 7 bytes per stage `n x_hi x_lo y_hi y_lo 00 00` | DPI stages |
| `04/06` | 38 | `profile current count` + the stages as above | Set DPI stages (DPI jumps to the current stage's) |
| `00/85` | 1 | → `rate` | Polling rate: `08` 125 Hz, `02` 500 Hz, `01` 1000 Hz |
| `00/05` | 1 | `rate` | Set polling rate |
| `0F/82` | 12 | `VARSTORE led` → `_ led effect a b colours r g b` | Read a zone's effect |
| `0F/02` | 12 / 6 | `VARSTORE led effect a b colours r g b` | Set effect: `00` off, `01` static, `02` breathing (a=1), `03` spectrum |
| `0F/84` | 3 | `VARSTORE led` → `_ led level` | Zone brightness (0–255) |
| `0F/04` | 3 | `VARSTORE led level` | Set zone brightness |
| `05/04` | 1 | `profile` | Switch on-board profile (fails for one that doesn't exist) |
| `05/81` | 80 | → `max id…` (ends at `00`) | On-board profiles the mouse has (factory: `1`; Synapse adds up to 5) |
| `05/88` | 80 | `profile 00 00 00 FA` → `profile off off size_hi size_lo` + area | Profile name area: 16-byte GUID, then the name Synapse gave it (ASCII). Profile 1 has none |
| `02/94` | 2 | `01` → `_ mode` | Scroll mode: `00` tactile, `01` free-spin |
| `02/14` | 2 | `01 mode` | Set scroll mode |
| `02/97` / `02/17` | 2 | `01` → `_ on` / `01 on` | Smart-Reel (free-spin while flicked, in tactile mode) |
| `02/96` / `02/16` | 2 | `01` → `_ on` / `01 on` | Scroll acceleration |
| `07/83` / `07/03` | 2 | → `s_hi s_lo` / `s_hi s_lo` | Sleep after this many seconds idle (OpenPeriph offers 1–15 min, like Synapse) |
| `07/81` / `07/01` | 1 | → `level` / `level` | Low power mode below this battery level (× 100 / 255; 5–100 %) |
| `02/8E` | 80 | `profile layer offset` → the same, then records | Button mapping, one page (≤ 9 records, each `button function size data…`, at least 8 bytes apart) |
| `02/0C` | n | `profile button layer function size data…` | Map a button; `profile button layer` alone disables it |

Scroll and power settings are device-wide; button mappings belong to an
on-board profile and have two layers: `0` Standard, `1` Hypershift (while
the Hypershift button is held). From the rz3 notes, checked against what
Synapse stored on the `00ab` (its log lists every record it read).

Buttons on the Basilisk V3 Pro: `01` left, `02` right, `03` wheel click,
`04`/`05` side buttons, `09`/`0A` wheel up/down, `34`/`35` wheel tilt,
`0F` sensitivity clutch, `6A` scroll mode button, `60` DPI button, `0E`
profile button (bottom).

Functions: `01` mouse button (`n`), `02` key (`modifiers usage`), `06` DPI
(`05 x_hi x_lo y_hi y_lo` clutch, `06` cycle stages), `07` profile (`04`
next, `03` previous), `0A` media (`00 usage`), `0E` repeat (`68 00 14`
scroll left, `69 00 14` right), `12` scroll mode switch (`01`).

Each on-board profile slot has a fixed colour the mouse flashes when you
switch to it (Synapse shows it as a dot): 1 white, 2 red, 3 green, 4 blue,
5 cyan. The firmware has no command to change it (`05/8C` is refused).
`05/81`, `05/88` and the colours checked against Synapse on the `00ab`
(2026-12-12: profiles 1, 2 "EDUARD-PC-Default", 3 "POE2"); layout from the rz3 notes.

## Quirks

- **LED ids differ per model.** On the Basilisk V3 Pro the zones answer as
  `04` logo, `01` scroll wheel, `0A` underglow. `00` (the whole mouse) fails
  there. Checked 2026-12-03.
- **Breathing works** on the Basilisk V3 Pro (effect `02`), though openrazer
  doesn't offer it.
- **The DPI button sends nothing** an app can read: the mouse changes DPI
  itself and reports it only to the OS's mouse collection. OpenPeriph
  re-reads DPI while the PC is in use (`watched`). Checked with
  `openperiph listen 1532:00ab`, 2026-12-02.
- Switched off and on, the mouse comes back with its stored DPI, not the one
  last set in `VARSTORE`.
- Razer Synapse repaints the lighting while it runs.

## Adding a model

Add a `Model` to `MODELS` in `modules/razer/src/lib.rs`: product id, name,
transaction id (try `0x1F`, then `0x3F`, `0xFF`), DPI maximum and its LED
ids. Find the LED ids by reading `0F/82` for ids `00`–`0F` and keeping the
ones that answer ok.
