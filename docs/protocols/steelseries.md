# SteelSeries headsets

Module: `modules/steelseries`. Product ids, battery scales and command bytes
first learned from HeadsetControl (GPL-3.0, used as documentation only).
Checked on an Arctis Nova 7 with the 22a1 dongle.

## Transport

- The 2.4 GHz dongle's vendor interface, usage page `0xFFC0`.
- 64-byte output reports, report id 0: `00 <command> <args…>`. Answers come
  back as input reports on the same interface.
- The dongle also pushes reports on its own (headset on/off, battery). Drain
  them before each query, or the answer gets stuck behind them.

## Commands

| Command | Arguments → reply | What |
|---|---|---|
| `B0` | → `B0 _ battery status` | Status. `status`: `00` headset off (other bytes stale), `01`/`02` charging, `03` on battery. `battery` is 0–4 bars on older firmware, 0–100 % on newer |
| `20` | → `20 mic sidetone` | Settings read-back: mic level 0–7, sidetone 0–3. Only checked on 22a1 |
| `39` | `level` (0–3) | Sidetone: off, low, medium, high |
| `37` | `level` (0–7) | Microphone volume, 0 = silent |
| `A3` | `minutes` | Turn off when idle (0 = never) |
| `33` | 10 band bytes, `00` | Equalizer, 32 Hz … 16 kHz. Each byte is `0x14` + gain in dB (−10…+10) |
| `AE` | `level` (0–3) | Mute light brightness: off, low, medium, high |
| `3A` | `0`/`1` | Volume limiter |
| `B2` | `0`/`1` | Turn Bluetooth on when the headset powers on |
| `B3` | `0`/`1`/`2` | During a Bluetooth call: nothing, lower game audio by 12 dB, mute it |
| `09` | — | Save settings. **Gen 2 (227e) only** |

## Quirks

- **Don't send `09` to the 22a1:** sidetone stopped working after it.
  Checked 2026-12-02.
- **Mic volume doesn't change sidetone.** Sidetone is taken before the
  volume stage, so check mic volume with a recording, not by ear.
- **Headset off:** the dongle still accepts writes and keeps answering `20`
  with the old values. Writes made while it's off must be sent again when it
  turns on.
- **Auto-off can't be read back** on any model, so it's `write_only`. The
  same goes for the equalizer, mute light, volume limiter and both
  Bluetooth options (added in module 0.2.0, not yet checked by ear on the
  22a1).
- **Bluetooth at power-up:** HeadsetControl follows `B2` with a save written
  as report id `06`, byte `09`. The module doesn't send it (a plain `09`
  broke sidetone on the 22a1); if the option doesn't survive turning the
  headset off and on, that save is the next thing to try.
- **Equalizer presets** are GG's Flat, Bass, Focus and Smiley, rounded to
  whole dB: HeadsetControl lists them in half-dB steps but the band byte
  only takes whole ones.

## Models

| Product id | Model | Battery | Checked |
|---|---|---|---|
| 2202 | Nova 7 | bars | no |
| 22a1 | Nova 7 (newer firmware) | % | **yes**, with read-back |
| 227e | Nova 7 Wireless Gen 2 | % | no (save command) |
| 2206, 22a4 | Nova 7x, 7X | bars | no |
| 2258, 229e, 22ad, 22a5 | Nova 7x v2, 7X newer | % | no |
| 223a, 22a9 | Nova 7 Diablo IV | bars, % | no |
| 227a | Nova 7 WoW Edition | bars | no |

The Nova 7P (220a) is left out: sidetone doesn't work on it. If you own an
unchecked model, a capture of `B0` and `20` and a by-ear sidetone check is
very welcome.
