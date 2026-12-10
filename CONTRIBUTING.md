# Contributing to OpenPeriph

Thanks for helping. OpenPeriph is a small project, so a short, focused
contribution goes a long way.

## Ways to help

- **Ask for your device.** Run `openperiph scan` and open a
  [Support my device](https://github.com/eduard-lt/openperiph-app/issues/new?template=support-my-device.yml)
  issue. The app's *Unknown device* page has a button for it.
- **Send a capture.** If your device is a model of a brand we support
  (Razer, SteelSeries, Logitech HID++), `openperiph capture <vid:pid>` records
  what it answers. Wireless Logitech devices and unchecked Arctis Nova 7
  models are especially wanted; see [docs/protocols/](docs/protocols/).
- **Report a bug** with the
  [bug report](https://github.com/eduard-lt/openperiph-app/issues/new?template=bug-report.yml)
  form.
- **Write a module** for a new device or brand: follow
  [Write a module](docs/writing-a-module.md).
- **Fix something** in the app: issues and [PLAN.md](PLAN.md) list open work.

## Before you start

- For anything bigger than a small fix, open an issue first and say what you
  plan. [PLAN.md](PLAN.md) and [ARCHITECTURE.md](ARCHITECTURE.md) explain
  where things are going and why; [DESIGN.md](DESIGN.md) covers the UI.
- Security problems (a way out of the module sandbox, a signature check that
  can be skipped): don't open a public issue. Use GitHub's
  [private vulnerability report](https://github.com/eduard-lt/openperiph-app/security/advisories/new).

## Set up

```sh
git clone https://github.com/eduard-lt/openperiph-app
cd openperiph-app
rustup target add wasm32-wasip2
cargo test --workspace     # no hardware needed
```

Linux needs `libudev-dev`, `libxkbcommon-dev`, `libfontconfig1-dev` and
`libwayland-dev` (the same list as CI). The [README](README.md) shows how to
run the service, the CLI and the vendor modules locally.

## Making a change

1. Branch from `main`.
2. Keep the change to one thing. Add or update tests: module behaviour is
   tested with fixtures (`openperiph capture`), everything else with ordinary
   unit tests. Tests must run without hardware.
3. Run what CI runs:

   ```sh
   cargo fmt --all --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   # if you touched a vendor module or the WASM host:
   cargo test -p openperiph-module-razer -p openperiph-module-steelseries -p openperiph-module-logitech-hidpp --features wasm-tests
   ```

4. If you checked something on real hardware, say which device, what you did
   and what happened. If you couldn't, say that too; a maintainer will.
5. Update `PLAN.md`, `ARCHITECTURE.md` or `CHANGELOG.md` when your change
   affects them.
6. Open a pull request and fill in the template.

## Rules the project holds to

- **No vendor code in the UI.** Devices describe their settings with the
  generic schema; the UI draws them. If a device needs a new kind of control,
  propose a new `SettingKind` instead.
- **Stay small.** The service's idle memory, CPU and binary size are checked
  in CI (`scripts/budget.ps1`). No busy polling, no async runtime in the
  service, and a new dependency needs a reason.
- **No telemetry, no accounts, nothing on the network by default.**
- **Never copy GPL code.** OpenPeriph is MIT OR Apache-2.0. Projects like
  openrazer, HeadsetControl and Solaar are protocol documentation only:
  learn from them, then write your own code and notes.
- **Never send a command you haven't seen the vendor app send**, and never
  firmware, bootloader or reset commands.
- **Plain writing.** Docs, comments and UI text use short sentences and say
  what is true now. UI copy follows [DESIGN.md](DESIGN.md).

## Licence

By contributing you agree that your work is dual-licensed under
[MIT](LICENSE-MIT) and [Apache-2.0](LICENSE-APACHE), like the rest of the
project, with no additional terms or conditions.

## Conduct

Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md).
