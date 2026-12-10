# Protocol notes

One file per vendor protocol, describing what OpenPeriph's modules send and
what the devices answer. Written **in our own words** from captures and
testing. Where a GPL project taught us something (openrazer, HeadsetControl,
Solaar), we say so and describe the facts, never copy its code or text.

| File | Module | Devices checked on hardware |
|---|---|---|
| [razer.md](razer.md) | `razer` | Basilisk V3 Pro (00aa wired, 00ab receiver) |
| [steelseries.md](steelseries.md) | `steelseries` | Arctis Nova 7 (22a1) |
| [logitech-hidpp.md](logitech-hidpp.md) | `logitech-hidpp` | G502 HERO (c08b), G610 (c333) |

VIA keyboards and DDC/CI monitors follow public specifications (the VIA
protocol and VESA MCCS); see `modules/via/src/protocol.rs` and `modules/ddc`.

## Writing a note

Keep the shape of the existing ones:

1. **Transport:** interface, usage page/usage, report type and length.
2. **Report layout:** a byte table.
3. **Commands:** one row per command: bytes sent, what comes back, which
   models it was checked on.
4. **Quirks:** anything that surprised you, with the date and model you
   checked it on.

Say what is *checked on hardware* and what is only *taken from another
source*. A later contributor with a different model needs to know which is
which. See [Write a module](../writing-a-module.md) for how to capture and
decode a protocol.
