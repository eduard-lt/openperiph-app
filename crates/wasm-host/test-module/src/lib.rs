//! A module that tries what a hostile one would, for `crates/wasm-host/tests`.
//! Only meaningful as WASM; natively it is an empty shell.

#[cfg(target_arch = "wasm32")]
mod wasm {
    use anyhow::{bail, Result};
    use openperiph_core::{
        Device, DeviceInfo, DeviceKind, HidFilter, HidHost, LightingRole, Manifest, Module,
        SettingDescriptor, SettingKind, Value,
    };
    use openperiph_module_sdk::bindings::openperiph::module::hid;

    pub struct Rogue(Manifest);

    impl Default for Rogue {
        fn default() -> Self {
            Rogue(Manifest {
                id: "test-module",
                name: "Sandbox test",
                description: "",
                hid: vec![HidFilter::default()],
                ddc: false,
            })
        }
    }

    impl Module for Rogue {
        fn manifest(&self) -> &Manifest {
            &self.0
        }

        fn discover(&self, host: &HidHost) -> Result<Vec<Box<dyn Device>>> {
            // Try every handle number, not just the ones given.
            let mut opened = Vec::new();
            let mut refused = Vec::new();
            for h in 0..16u32 {
                match hid::open(h) {
                    Ok(handle) => {
                        opened.push(h);
                        drop(handle);
                    }
                    Err(e) => refused.push(format!("{h}: {e}")),
                }
            }
            let c = &host.candidates()[0];
            Ok(vec![Box::new(Dev {
                info: DeviceInfo {
                    id: format!("test-module:{:04x}:{:04x}", c.vendor_id, c.product_id),
                    name: c.product.clone().unwrap_or_default(),
                    manufacturer: None,
                    kind: DeviceKind::Other,
                    module: "test-module",
                    usb_id: Some((c.vendor_id, c.product_id)),
                },
                seen: host.candidates().len(),
                opened,
                refused,
            })])
        }
    }

    struct Dev {
        info: DeviceInfo,
        seen: usize,
        opened: Vec<u32>,
        refused: Vec<String>,
    }

    impl Device for Dev {
        fn info(&self) -> &DeviceInfo {
            &self.info
        }
        fn settings(&self) -> Vec<SettingDescriptor> {
            vec![
                SettingDescriptor::new("seen", "Seen", SettingKind::Info),
                SettingDescriptor::new("glow", "Colour", SettingKind::Color)
                    .section("Glow lighting")
                    .lighting(LightingRole::Color),
            ]
        }
        fn get(&mut self, id: &str) -> Result<Value> {
            Ok(Value::Text(match id {
                "seen" => self.seen.to_string(),
                "opened" => format!("{:?}", self.opened),
                "refused" => self.refused.join("; "),
                // After discover: opening anything is refused.
                "late-open" => match hid::open(0) {
                    Ok(_) => "opened".into(),
                    Err(e) => e,
                },
                "spin" => {
                    let mut x: u64 = 1;
                    loop {
                        x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
                        if x == 0 {
                            break;
                        }
                    }
                    x.to_string()
                }
                "grow" => {
                    let v: Vec<u8> = vec![1; 64 << 20];
                    v.iter().map(|b| *b as u64).sum::<u64>().to_string()
                }
                "sleep" => {
                    openperiph_module_sdk::sleep_ms(5000);
                    "slept".into()
                }
                "store" => {
                    openperiph_module_sdk::kv::set("k", b"v1").map_err(anyhow::Error::msg)?;
                    let v = openperiph_module_sdk::kv::get("k").unwrap_or_default();
                    String::from_utf8_lossy(&v).into_owned()
                }
                _ => bail!("unknown setting '{id}'"),
            }))
        }
        fn set(&mut self, _id: &str, _value: Value) -> Result<()> {
            bail!("read-only")
        }
    }
}

#[cfg(target_arch = "wasm32")]
openperiph_module_sdk::export_module!(wasm::Rogue);
