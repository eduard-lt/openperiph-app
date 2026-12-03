//! An example OpenPeriph module: a USB lamp with a battery and a brightness
//! setting. Copy this folder, rename things, and replace the protocol.
//!
//! The device speaks one 8-byte feature report (id 0x01):
//! - `01 b0` → the lamp answers `01 b0 <percent> <charging 0/1>`
//! - `01 b1 <0–100>` sets the brightness; `01 b2` reads it back as `01 b2 <level>`
//!
//! The module is ordinary Rust: it runs natively in `cargo test` and, built to
//! `wasm32-wasip2`, in OpenPeriph's sandbox. Use `openperiph_core::clock` for
//! time (std's clocks are not available in the sandbox).

use anyhow::{bail, Result};
use openperiph_core::{
    Battery, Device, DeviceInfo, DeviceKind, HidFilter, HidHost, HidTransport, Manifest, Module,
    SettingDescriptor, SettingKind, Value,
};

const VENDOR: u16 = 0x1209;
const PRODUCT: u16 = 0x0001;
const REPORT: u8 = 0x01;

pub struct ExampleModule {
    manifest: Manifest,
}

impl Default for ExampleModule {
    fn default() -> Self {
        Self {
            // Must match module.toml (the host checks the id and enforces
            // module.toml's filters; these only narrow what discover looks at).
            manifest: Manifest {
                id: "example",
                name: "Example",
                description: "Example lamp: battery and brightness",
                hid: vec![HidFilter {
                    vendor_id: Some(VENDOR),
                    product_id: Some(PRODUCT),
                    usage_page: Some(0xFF00),
                    ..Default::default()
                }],
                ddc: false,
            },
        }
    }
}

impl Module for ExampleModule {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn discover(&self, host: &HidHost) -> Result<Vec<Box<dyn Device>>> {
        let mut out: Vec<Box<dyn Device>> = Vec::new();
        for c in host.candidates_for(&self.manifest) {
            let Ok(hid) = host.open_for(&self.manifest, c) else {
                continue;
            };
            out.push(Box::new(Lamp {
                info: DeviceInfo {
                    // Ids start with the module id; profiles are saved under them.
                    id: format!(
                        "example:{:04x}:{:04x}:{}",
                        c.vendor_id,
                        c.product_id,
                        c.serial.as_deref().unwrap_or("0")
                    ),
                    name: c.product.clone().unwrap_or_else(|| "Example lamp".into()),
                    manufacturer: c.manufacturer.clone(),
                    kind: DeviceKind::Other,
                    module: "example",
                    usb_id: Some((c.vendor_id, c.product_id)),
                },
                hid,
            }));
        }
        Ok(out)
    }
}

struct Lamp {
    info: DeviceInfo,
    hid: Box<dyn HidTransport>,
}

impl Lamp {
    fn command(&mut self, args: &[u8]) -> Result<[u8; 8]> {
        let mut req = [0u8; 8];
        req[0] = REPORT;
        req[1..=args.len()].copy_from_slice(args);
        self.hid.send_feature_report(&req)?;
        let mut rep = [0u8; 8];
        rep[0] = REPORT;
        self.hid.get_feature_report(&mut rep)?;
        if rep[1] != args[0] {
            bail!("unexpected reply {:02x?}", &rep[..4]);
        }
        Ok(rep)
    }
}

impl Device for Lamp {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn battery(&mut self) -> Result<Option<Battery>> {
        let r = self.command(&[0xB0])?;
        Ok(Some(Battery {
            percent: r[2].min(100),
            charging: r[3] == 1,
        }))
    }

    fn settings(&self) -> Vec<SettingDescriptor> {
        vec![SettingDescriptor::new(
            "brightness",
            "Brightness",
            SettingKind::Range {
                min: 0,
                max: 100,
                step: 1,
            },
        )
        .section("Light")
        .unit("%")
        .icon("sun")
        .quick()]
    }

    fn get(&mut self, id: &str) -> Result<Value> {
        match id {
            "brightness" => Ok(Value::Int(self.command(&[0xB2])?[2] as i64)),
            _ => bail!("unknown setting '{id}'"),
        }
    }

    fn set(&mut self, id: &str, value: Value) -> Result<()> {
        match (id, value) {
            ("brightness", Value::Int(v)) => {
                self.command(&[0xB1, v.clamp(0, 100) as u8])?;
                Ok(())
            }
            _ => bail!("unknown setting '{id}' or wrong value"),
        }
    }
}

#[cfg(target_arch = "wasm32")]
openperiph_module_sdk::export_module!(ExampleModule);

#[cfg(test)]
mod tests {
    use super::*;
    use openperiph_core::testing::{candidate, ScriptedBackend, ScriptedHid};

    /// Natively, or the WASM build in the sandbox with `--features wasm-tests`.
    fn module() -> Box<dyn Module> {
        #[cfg(feature = "wasm-tests")]
        return Box::new(openperiph_wasm_host::testing::module(
            env!("CARGO_MANIFEST_DIR"),
            env!("CARGO_PKG_NAME"),
        ));
        #[cfg(not(feature = "wasm-tests"))]
        Box::new(ExampleModule::default())
    }

    /// Replay a fixture (`openperiph capture 1209:0001` records real ones).
    fn lamp(fixture: &str) -> Box<dyn Device> {
        let host = ScriptedBackend::new()
            .with_device("l", ScriptedHid::from_fixture(fixture).unwrap())
            .into_host(vec![candidate("l", VENDOR, PRODUCT, 0xFF00, 0x01)]);
        let mut devs = module().discover(&host).unwrap();
        assert_eq!(devs.len(), 1);
        devs.remove(0)
    }

    #[test]
    fn battery_and_brightness() {
        let mut l = lamp(include_str!("../fixtures/lamp.txt"));
        assert_eq!(
            l.battery().unwrap(),
            Some(Battery {
                percent: 80,
                charging: true
            })
        );
        l.set("brightness", Value::Int(40)).unwrap();
        assert_eq!(l.get("brightness").unwrap(), Value::Int(40));
    }
}
