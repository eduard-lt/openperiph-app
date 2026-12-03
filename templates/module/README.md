# OpenPeriph module template

A module adds support for a brand's devices. It is a WebAssembly component
that OpenPeriph runs in a sandbox: it can only open the HID interfaces listed
in its `module.toml`, has a memory cap, and each call has a CPU budget. The
interface is [`wit/openperiph.wit`](../../wit/openperiph.wit).

The code is ordinary Rust against `openperiph-core` (`Module` and `Device`),
so it also runs natively in your tests.

## Start

1. Copy this folder. Outside the OpenPeriph repo, switch the `path`
   dependencies in `Cargo.toml` to the `git` ones in the comments.
2. Edit `module.toml`: `id`, `name`, and `[[hid]]` filters as narrow as your
   device allows (`vendor_id` is required).
3. Replace the protocol in `src/lib.rs`. Keep the manifest in code in step
   with `module.toml`; device ids start with `<id>:`.
4. Record your device: `openperiph capture <vid:pid> fixtures/` and write tests
   that replay the capture (see `tests` in `src/lib.rs`).

```powershell
rustup target add wasm32-wasip2
```

## Test

```powershell
cargo test
```

The same tests against the WASM build, in the real sandbox host:

```powershell
cargo test --features wasm-tests
```

## Build

```powershell
cargo build --release --target wasm32-wasip2
```

The module is `target/wasm32-wasip2/release/openperiph_module_example.wasm`.
To try it, copy `module.toml` next to it, then in OpenPeriph choose
Settings › Modules › **Install from file** and pick the `.wasm`. The app
shows what the module may talk to and installs it once you approve; it's
loaded only while one of its devices is plugged in. Rebuilt it? Install it
again: a changed file isn't run until you approve it.

To publish it, open a pull request on the
[module registry](https://github.com/eduard-lt/openperiph-modules) (see its
README); its CI builds and signs it.

## Rules of the sandbox

- HID handles are opened only in `discover`, and only for the interfaces it
  was given. Keep the handles your devices need.
- Use `openperiph_core::clock::{now, sleep}` for time. std's clocks, files,
  environment and network are not available. `sleep` is capped at 1 s.
- A read waits at most 5 s; reports are at most 4096 bytes.
- Memory is capped at 16 MB per plugged-in device, and one call may use
  500 ms of CPU. A module that goes past either is stopped until the device
  is plugged in again.
- `openperiph_module_sdk::kv` keeps up to 64 KB across restarts;
  `openperiph_module_sdk::log` writes to the service log.
