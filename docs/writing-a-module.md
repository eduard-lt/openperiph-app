# Write a module

This guide takes you from a device OpenPeriph doesn't know to a module in the
registry: **capture → decode → module → fixture tests → submit**. You need a
Rust toolchain, the device, and some patience with hex.

Read [ARCHITECTURE.md](../ARCHITECTURE.md) › *Module tiers* and *The WASM
runtime* first if you want the background; this guide only covers what you
need to do.

## 0. Pick your path

| Your device | What to do | Where the code goes |
|---|---|---|
| Another model of a brand that already has a module (Razer, SteelSeries, Logitech HID++) | Add it to that module's model table and record a fixture | A pull request to this repo |
| A QMK keyboard with VIA | Nothing to write: load its VIA definition (`openperiph definition <dev> load <file>`) | — |
| A monitor | DDC/CI is built in. If a setting is missing, open an issue | — |
| A brand with no module yet | Write a new WASM module from `templates/module` | Your own repo, then a pull request to the [module registry](https://github.com/eduard-lt/openperiph-modules) |

Not sure? Open a [Support my device](https://github.com/eduard-lt/openperiph-app/issues/new?template=support-my-device.yml)
issue with your `openperiph scan` output and ask.

## 1. Set up

```sh
git clone https://github.com/eduard-lt/openperiph-app
cd openperiph-app
rustup target add wasm32-wasip2
cargo test --workspace          # runs without any hardware attached
```

On Linux install `libudev-dev` first, and the udev rules from
`packaging/linux` so you can open HID devices without root.

Quit the vendor app (G HUB, Synapse, GG…) while you work. It talks to the
device at the same time and will confuse both of you.

## 2. Capture: find out what the device has

### Which interfaces?

```sh
cargo run -p openperiph-cli -- scan
```

prints one line per USB product and its HID interfaces:

```text
1532:00ab Razer Basilisk V3 Pro  -> module 'razer' (installed)
    if0 0001/0002, if1 0001/0006, if2 000c/0001, ...
```

`if0 0001/0002` is interface 0, usage page `0x0001`, usage `0x0002`. The
interesting ones are usually on a **vendor-defined usage page**
(`ff00`–`ffff`). Mice and keyboards often put vendor commands on their normal
mouse or keyboard collection instead, as feature reports (the Razer one
above). Write down the VID:PID and the candidate interfaces; they become your
`[[hid]]` filters.

### What does it send on its own?

```sh
cargo run -p openperiph-cli -- listen 1532:00ab 30
```

opens every interface the OS lets an app open and prints each input report for
30 seconds. Unplug the cable, press the DPI button, turn the headset off and
on, let the battery charge. Reports that appear at those moments are the
device's notifications (battery changes, button presses, power state).

### What does the vendor app send?

OpenPeriph can't guess commands; you learn them from the vendor app. Record
the USB traffic while the vendor app changes one setting at a time:

- **Windows:** [USBPcap](https://desowin.org/usbpcap/) with Wireshark. Start a
  capture on the root hub your device is on, then in the vendor app change
  *one* setting (say DPI 800 → 1600), wait, change it back. Stop. Filter
  with `usb.idVendor == 0x1532` or by device address, and look at
  `SET_REPORT` / `GET_REPORT` control transfers and interrupt OUT transfers.
- **Linux:** `sudo modprobe usbmon`, then Wireshark on `usbmonN`. The vendor
  app usually doesn't run on Linux; record on Windows, or in a Windows VM with
  the device passed through.

Name each capture after the one thing you changed. Small, single-change
captures are far easier to read than one long session.

### Existing work

Check whether someone has already documented the protocol:
[docs/protocols/](protocols/) for the vendors we support, and the projects in
ARCHITECTURE.md › *Protocol sources*. **GPL projects (openrazer,
HeadsetControl, Solaar) are documentation only**: read them to learn the
protocol, then write your own code. Never copy code from them; OpenPeriph is
MIT OR Apache-2.0.

## 3. Decode: turn bytes into commands

Line up your captures and look for what changes:

1. **Report shape.** Most vendor protocols use one fixed-length report:
   a report id, a command or class byte, sometimes a transaction id or
   sequence number, arguments, and maybe a checksum (often an XOR of some of
   the bytes; try that first).
2. **Request and reply.** The app sends a report, then reads one back (a
   feature `GET_REPORT`, or an input report on the same interface). The reply
   usually echoes the command and adds a status byte and the value.
3. **Values.** Compare the DPI 800 capture with the DPI 1600 one: `03 20` vs
   `06 40` is big-endian 800 and 1600. Percentages, bars (0–4) and millivolts
   are the usual battery encodings.
4. **Reads vs writes.** A write command and its read command often differ by
   one bit (Razer: `0x05` sets, `0x85` gets). Find the read for every setting
   you can; a setting that can't be read back has to be marked `write_only`.
5. **Write it down** in your own words as you go: report layout, each command,
   its arguments and its reply. That becomes `docs/protocols/<vendor>.md` (see
   [the existing notes](protocols/) for the shape).

Try a read by hand before writing a module. The quickest way is a scratch test
in your module with a real `HidHost`, or a throwaway Python script with the
`hid` package. Only **read** while exploring. Don't send writes you haven't
seen the vendor app send: some vendors put firmware update and factory reset
commands next to the ordinary ones.

## 4. Write the module

### Adding a model to an existing module

The vendor modules keep a table of known models near the top of
`src/lib.rs`:

- `modules/razer`: `MODELS` (product id, name, transaction id, DPI maximum,
  lighting zones)
- `modules/steelseries`: `NOVA_7` (product id, battery scale, save command,
  settings read-back)
- `modules/logitech-hidpp`: no table; HID++ 2.0 devices announce their
  features, so a new Logitech device often works as is. If it doesn't, the
  capture shows which feature is missing

Add your model, then go to step 5 to record a fixture and test it. Mention in
the pull request which settings you checked on the real device.

### A new module

Copy `templates/module` to a new folder (your own repo is fine) and follow its
[README](../templates/module/README.md). In short:

1. **`module.toml`.** Set `id` (lowercase, it prefixes every device id and
   can't be one of `via`, `ddc`, `hid-battery`), `name`, `authors`,
   `licence`, and one `[[hid]]` table per interface family. `vendor_id` is
   required; add `product_id`, `usage_page` and `usage` to make it as narrow
   as you can. Users see "This module can talk to: …" from these filters
   before they install, and the sandbox refuses everything else.
2. **The manifest in code** (`Manifest { .. }` in `src/lib.rs`) must have the
   same id and filters.
3. **`discover`** gets the interfaces that match your filters. Skip the ones
   you don't use, open the rest with `host.open_for`, and return one `Device`
   per physical device. Handles can only be opened here.
4. **The `Device`**: `info` (id `<module id>:<vid>:<pid>:<serial>`), `battery`,
   `settings`, `get`, `set`. Devices that push reports also implement
   `has_events` / `wait_event`; settings the device can change itself (a DPI
   button) go in `watched`.
5. **Describe settings, don't draw them.** Each setting is a
   `SettingDescriptor` with a kind: `Range` (slider), `Toggle`, `Choice`,
   `Info` (read-only) or `Color`. Add `.section("…")`, `.unit("DPI")`,
   `.quick()` for the tray popup, `.write_only()` when it can't be read back,
   `.live()` when it's cheap enough to write while a slider moves. Lighting
   has helpers in `openperiph_core::lighting`. The UI draws everything from
   these; you write no UI code.

Rules that save you a debugging session:

- Use `openperiph_core::clock::{now, sleep}`, never `std::time::Instant` or
  `std::thread::sleep`: std's clocks don't exist in the sandbox.
- No files, network or environment. Keep small state with
  `openperiph_module_sdk::kv` (64 KB), and log with
  `openperiph_module_sdk::log`.
- `sleep` is capped at 1 s, a read at 5 s, and one call at 500 ms of CPU.
  Keep each call short; the service retries.
- Write the values you can read back, and read them back: the service's
  profiles compare before writing, so a correct `get` saves the device's
  flash from needless writes.
- Return errors (`anyhow::bail!`) rather than panicking. A panic traps the
  module and stops it until the device is plugged in again.

## 5. Fixture tests

A fixture is a text file of real exchanges with the device. Tests replay it
with a scripted HID device, so they run anywhere, with no hardware, natively
and inside the sandbox.

### Record one

Build your module next to the binaries so the CLI loads it, then capture:

```sh
pwsh scripts/build-modules.ps1 -Bin target/debug     # modules in this repo
cargo run -p openperiph-cli -- capture 1532:00ab modules/razer/fixtures/
```

For a module in your own repo, install your `.wasm` in the app with
Settings › Modules › **Install from file** instead, then run
`openperiph capture <vid:pid> fixtures/`.

`capture` runs every read your module does (battery and every setting's
`get`) and never a write. It saves one file per interface your module
opened. The format (`crates/core/src/capture.rs`):

```text
# openperiph capture: 1532:00ab if0 0001/0002 Razer Basilisk V3 Pro
W 00 b0 -> b0 00 03 ..64   write, then the input report read back
GF 05 -> 05 00 50          get_feature_report(id 5) and its answer
P 07 80 01                 input report pushed by the device
```

Record the states that matter: charging and on battery, headset on and off,
wired and wireless. Rename the files to say what they are
(`nova7-charging.txt`). **Check them for serial numbers before you commit or
share them**; replace a serial with zeros if you like.

Writes aren't recorded. To test a `set`, add the write and the reply you saw
in your USB capture to the fixture by hand, or build the exchange in the test
(the Razer tests' `exchange` helper does this).

### Test with it

Copy the `tests` module from the template:

```rust
fn lamp(fixture: &str) -> Box<dyn Device> {
    let host = ScriptedBackend::new()
        .with_device("l", ScriptedHid::from_fixture(fixture).unwrap())
        .into_host(vec![candidate("l", VENDOR, PRODUCT, 0xFF00, 0x01)]);
    module().discover(&host).unwrap().remove(0)
}
```

Then assert on battery, every setting's `get`, and each `set`. A scripted
device fails the test if your module sends anything the fixture doesn't
expect, so the test also proves you don't send stray commands.

```sh
cargo test                            # native
cargo test --features wasm-tests      # the same tests in the real sandbox
cargo clippy --all-targets -- -D warnings
cargo clippy --target wasm32-wasip2 -- -D warnings
cargo fmt --check
```

All five run in CI.

### Try it for real

```sh
cargo build --release --target wasm32-wasip2
```

Install the `.wasm` (with `module.toml` next to it) through Settings ›
Modules › **Install from file**, and check each setting in the window: change
it, read it back with `openperiph get`, unplug and replug, sleep and wake. A
rebuilt module has to be installed again; the app won't run a changed file
you haven't approved.

## 6. Submit

**A model added to an existing module:** open a pull request here with the
table entry, the fixture, the tests, and a line in the module's
`docs/protocols/` note if you learned something new. Say which settings you
checked on the device.

**A new module:**

1. Publish your module's source in a public repo, licensed MIT OR Apache-2.0
   (or another OSI licence that allows redistribution of the build).
2. Add `docs/protocols/<vendor>.md` to this repo in your own words (optional
   but very welcome; a pull request here).
3. Open a pull request on the
   [module registry](https://github.com/eduard-lt/openperiph-modules) that
   adds a folder for your module pinning your source commit; its README has
   the exact layout. The registry's CI builds the `.wasm` twice, requires the
   builds to be identical, and signs it.
4. New modules join as **Community** (shown with a warning, unticked in
   onboarding). After a maintainer review of the code and the permissions
   they become **Verified**.

## Checklist

- [ ] `[[hid]]` filters as narrow as the device allows, and the same in code
- [ ] Device ids start with `<module id>:`
- [ ] Only commands seen from the vendor app; no firmware, bootloader or reset
      commands anywhere in the module
- [ ] Every readable setting is read back; the rest are `write_only`
- [ ] Fixtures recorded from the real device, serials checked
- [ ] Tests pass natively and with `--features wasm-tests`; clippy and fmt clean
- [ ] No code copied from GPL projects
- [ ] Protocol notes written in your own words
