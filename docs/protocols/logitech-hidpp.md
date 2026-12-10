# Logitech HID++ 2.0

Module: `modules/logitech-hidpp`. Written from the protocol; Solaar's effect
tables were used as documentation. Checked on a wired G502 HERO (c08b) and a
G610 keyboard (c333). **Wireless receivers are only fixture-tested**: there is
no wireless Logitech device on the dev machine.

## Transport

- Mice and receivers: vendor collection, usage page `0xFF00`, usage `0x0002`.
- Gaming keyboards: usage page `0xFF43`, usage `0x0602` (`0x0604` is the
  64-byte variant, unused).
- 20-byte "long" reports, report id `0x11`, written as output reports;
  answers and notifications arrive as input reports.

## Report layout

| Byte | Meaning |
|---|---|
| 0 | Report id `0x11` |
| 1 | Device index: `0xFF` for a device plugged in directly, 1–6 for a receiver slot |
| 2 | Feature index |
| 3 | `function << 4 \| software id`. Software id 0 = a notification the device pushed |
| 4–19 | Parameters |

Errors come back with feature index `0xFF` (HID++ 2.0) or `0x8F` (HID++ 1.0,
for example an empty receiver slot).

## Features

Every feature has a 16-bit id. Ask the root feature (index 0) for its index
on this device, then call it by index.

| Call | Parameters → reply | What |
|---|---|---|
| Root (index 0), fn 1 | `00 00 5A` → echoes `5A` at byte 2 | Ping; answers only on HID++ 2.0 |
| Root (index 0), fn 0 | `id_hi id_lo` → `index` (0 = absent) | Feature lookup |
| `0x0005` Device name | fn 0 → length; fn 1 `offset` → chunk; fn 2 → type | Name and kind |
| `0x1004` Unified battery | fn 1 → `percent flags charging ext` | Charging: 1 or 2 |
| `0x1000` Battery status | fn 0 → `percent next status` | Status 1, 2, 4 charging; 3 full |
| `0x1001` Battery voltage | fn 0 → `mV_hi mV_lo flags` | Bit 7 of flags = charging; percent from a Li-ion curve |
| `0x2201` Adjustable DPI | fn 2 `00` → `00 dpi_hi dpi_lo`; fn 3 `00 dpi_hi dpi_lo` | Read and set DPI (sensor 0); fn 1 lists the allowed values |
| `0x8070` Colour LED effects | fn 0 → zone count; fn 1 `zone FF 00` → zone info; fn 2 `zone n 00` → effect n; fn 3 sets; fn 14 `zone` → current effect | Lighting |

Battery changes are also pushed as notifications with the same payload as
the "get" function.

## Quirks

- **Set-effect takes the effect's position** in the zone's list (from fn 2),
  not its effect id. That's why `0x8070` alone covers both the G502 HERO and
  the G610.
- The G502 HERO has no lighting brightness control. The G610 is white-only and
  can't report its lighting, so OpenPeriph shows the last value set.
- A receiver probes slots 1–6. An empty slot answers with a HID++ 1.0 error.

## Wanted

Captures from any wireless Logitech mouse or keyboard on a Lightspeed,
Unifying or Bolt receiver: `openperiph capture 046d:<receiver pid>` with the
device on and charging. Open a
[Support my device](https://github.com/eduard-lt/openperiph-app/issues/new?template=support-my-device.yml)
issue with the files.
