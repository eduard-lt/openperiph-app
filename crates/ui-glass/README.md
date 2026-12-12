# OpenPeriph window, redesigned (rust-glass)

The new window, drawn with [rust-glass](https://crates.io/crates/rust-glass). It replaces `crates/ui` (Slint) page by page. This first step is the mouse page:

- a rail of devices and a Home page with a card per device
- the device header with battery, DPI and the **profile menu** (switch, new, duplicate, delete, import)
- tabs that each device fills with what it supports: Buttons, Performance, Lighting, Power, Device
- **Buttons**: the mouse picture with a label on every button. Click a label and pick an action from 14 categories, or search. Standard and second layer.
- **Import from Synapse**: reads a `.synapse4` export (DPI stages, colour, brightness, button mappings, on-board slots)
- **Device**: the mouse's 4 on-board memory slots, each holding one of your profiles

It runs on demo data and doesn't talk to the service yet, so nothing is written to devices.

It is its own Cargo workspace for now, so the main build and CI don't pull in wgpu.

## Run

Needs Rust 1.90 or newer and a GPU with Vulkan, DirectX 12 or Metal.

```powershell
cd crates\ui-glass
cargo run --release
cargo run --release -- --import "C:\path\to\profiles.synapse4"
```

In the window, the profile menu's **Import from Synapse…** opens a file picker (Windows). Dropping a `.synapse4` file on the window works everywhere.

`cargo run --release -- --shot DIR [--import FILE]` renders the main states to PNG without a window. It also clicks through the button picker and fails if the pick doesn't stick.

## Not done yet

- Talking to the service: device list, battery, writing DPI, lighting and slots
- Button remapping on the mouse itself (the Razer module has no remap support yet)
- Synapse ids for buttons other than the sensitivity clutch, and quick-effect ids other than 1 (static)
- Export, rename, linked apps, macros, Power settings
- The other devices' pages, Settings, the merged title bar
