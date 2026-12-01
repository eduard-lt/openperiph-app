//! Built-in module: monitors over DDC/CI (MCCS VCP codes).
//! One generic module covers Samsung, Dell, LG, ASUS... no vendor app needed.

use anyhow::{bail, Result};
use ddc_hi::{Ddc, Display};
use openperiph_core::{
    Device, DeviceInfo, DeviceKind, HidHost, Manifest, Module, SettingDescriptor, SettingKind,
    Value,
};

const VCP_BRIGHTNESS: u8 = 0x10;
const VCP_CONTRAST: u8 = 0x12;

pub struct DdcModule {
    manifest: Manifest,
}

impl Default for DdcModule {
    fn default() -> Self {
        Self {
            manifest: Manifest {
                id: "ddc",
                name: "Monitors (DDC/CI)",
                description: "Brightness and contrast for external monitors, any brand",
                hid: vec![],
                ddc: true,
            },
        }
    }
}

impl Module for DdcModule {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn discover(&self, _host: &HidHost) -> Result<Vec<Box<dyn Device>>> {
        let mut out: Vec<Box<dyn Device>> = Vec::new();
        for (i, mut display) in Display::enumerate().into_iter().enumerate() {
            // Internal laptop panels and monitors with DDC/CI disabled fail here.
            let Ok(b) = display.handle.get_vcp_feature(VCP_BRIGHTNESS) else {
                continue;
            };
            let contrast_max = display
                .handle
                .get_vcp_feature(VCP_CONTRAST)
                .map(|v| v.maximum())
                .ok();
            let name = display
                .info
                .model_name
                .clone()
                .unwrap_or_else(|| format!("Monitor {}", i + 1));
            out.push(Box::new(Monitor {
                info: DeviceInfo {
                    // Windows often reports "Generic PnP Monitor" for every display,
                    // so include the serial (or index) to keep ids unique.
                    id: format!(
                        "ddc:{}:{}",
                        display.info.id,
                        display
                            .info
                            .serial_number
                            .clone()
                            .unwrap_or_else(|| i.to_string())
                    ),
                    name,
                    manufacturer: display.info.manufacturer_id.clone(),
                    kind: DeviceKind::Monitor,
                    module: "ddc",
                    usb_id: None,
                },
                display: SendDisplay(display),
                brightness_max: b.maximum(),
                contrast_max,
            }));
        }
        Ok(out)
    }
}

/// `Display` holds raw OS handles (a physical monitor `HANDLE` on Windows,
/// an IOKit service on macOS, a file on Linux), so it is not `Send` by type.
struct SendDisplay(Display);

// SAFETY: with the NVAPI backend disabled, each `Display` owns its handle
// exclusively (no shared `Rc`), and these OS handles may be used from any
// thread. A `Monitor` is only used by one worker thread at a time.
unsafe impl Send for SendDisplay {}

struct Monitor {
    info: DeviceInfo,
    display: SendDisplay,
    brightness_max: u16,
    contrast_max: Option<u16>,
}

impl Monitor {
    fn vcp(id: &str) -> Result<u8> {
        Ok(match id {
            "brightness" => VCP_BRIGHTNESS,
            "contrast" => VCP_CONTRAST,
            _ => bail!("unknown setting '{id}'"),
        })
    }
}

impl Device for Monitor {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn settings(&self) -> Vec<SettingDescriptor> {
        // DDC/CI writes take ~50 ms and monitors dislike floods: apply on release.
        let mut s = vec![SettingDescriptor::new(
            "brightness",
            "Brightness",
            SettingKind::Range {
                min: 0,
                max: self.brightness_max as i64,
                step: 1,
            },
        )
        .section("Display")
        .icon("sun")
        .quick()];
        if let Some(max) = self.contrast_max {
            s.push(
                SettingDescriptor::new(
                    "contrast",
                    "Contrast",
                    SettingKind::Range {
                        min: 0,
                        max: max as i64,
                        step: 1,
                    },
                )
                .section("Display")
                .icon("contrast"),
            );
        }
        // Most monitors count 0–100, which reads as a percentage; others
        // (one dev-machine monitor stops at 50) get a bare number.
        for d in &mut s {
            if matches!(
                d.kind,
                SettingKind::Range {
                    min: 0,
                    max: 100,
                    ..
                }
            ) {
                d.unit = Some("%");
            }
        }
        s
    }

    fn get(&mut self, id: &str) -> Result<Value> {
        let v = self.display.0.handle.get_vcp_feature(Self::vcp(id)?)?;
        Ok(Value::Int(v.value() as i64))
    }

    fn set(&mut self, id: &str, value: Value) -> Result<()> {
        let Value::Int(v) = value else {
            bail!("expected a number")
        };
        self.display
            .0
            .handle
            .set_vcp_feature(Self::vcp(id)?, v as u16)?;
        Ok(())
    }
}
