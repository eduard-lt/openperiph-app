# Lighting page in rust-glass (prototype)

A try-out of [rust-glass](https://crates.io/crates/rust-glass) for the OpenPeriph window: the Lighting page only, in two looks you switch at the bottom of the sidebar.

- **Clear**: direction A with the glass toned down. Solid surfaces, tinted lenses.
- **Glass**: direction A with rust-glass panels and lenses over a glow in the colour of the device's light.

Lighting works as in the Slint UI (DESIGN.md › Lighting): **Basic** sets one colour, effect and brightness on every zone; **Advanced** sets each zone on its own. A device starts in Advanced when its zones differ.

It is its own Cargo workspace, so the main build and CI don't pull in wgpu. It isn't shipped.

## Run

Needs Rust 1.90 or newer and a GPU with Vulkan, DirectX 12 or Metal.

```powershell
cd prototypes\glass-lighting
cargo run --release            # talks to the running service, like openperiph-ui
cargo run --release -- --demo  # demo devices, writes nothing
cargo run --release -- --clear # start in the Clear look
```

With the service running it lists the devices that have lighting and writes changes to them like the normal window does (brightness drags are sent at most every 80 ms). Without the service it falls back to demo devices and says so at the top of the page.

`cargo run --release -- --shot DIR` renders Basic and Advanced in both looks to `.ppm` files without a window.
