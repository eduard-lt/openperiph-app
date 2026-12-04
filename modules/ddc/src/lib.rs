//! Built-in module: monitors over DDC/CI (MCCS VCP codes).
//! One generic module covers Samsung, Dell, LG, ASUS... no vendor app needed.
//!
//! The monitor is reached through [`Vcp`] (get and set one VCP code), so
//! the module runs against real displays (ddc-hi) or a fixture recorded
//! from them ([`fixture`], `openperiph capture ddc`).

use anyhow::{bail, Result};
use openperiph_core::{
    Device, DeviceInfo, DeviceKind, HidHost, Manifest, Module, SettingDescriptor, SettingKind,
    Value,
};

pub mod fixture;

const VCP_BRIGHTNESS: u8 = 0x10;
const VCP_CONTRAST: u8 = 0x12;

/// One monitor's DDC/CI channel.
pub trait Vcp: Send {
    /// Current value and maximum of a VCP code.
    fn get(&mut self, code: u8) -> Result<(u16, u16)>;
    fn set(&mut self, code: u8, value: u16) -> Result<()>;
}

/// What the OS says about a monitor, before any DDC/CI.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Panel {
    /// The OS's id for the display (stable across restarts).
    pub id: String,
    pub model: Option<String>,
    /// EDID manufacturer id, e.g. `SAM`.
    pub manufacturer: Option<String>,
    pub serial: Option<String>,
}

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
        Ok(real::panels()
            .into_iter()
            .enumerate()
            .filter_map(|(i, (panel, vcp))| open(i, panel, vcp))
            .map(|m| Box::new(m) as Box<dyn Device>)
            .collect())
    }
}

/// Open the `index`th monitor: `None` if it doesn't answer DDC/CI
/// (internal laptop panels, monitors with DDC/CI turned off).
pub fn open(index: usize, panel: Panel, mut vcp: Box<dyn Vcp>) -> Option<Monitor> {
    let (_, brightness_max) = vcp.get(VCP_BRIGHTNESS).ok()?;
    let contrast_max = vcp.get(VCP_CONTRAST).map(|(_, max)| max).ok();
    let name = panel
        .model
        .clone()
        .unwrap_or_else(|| format!("Monitor {}", index + 1));
    Some(Monitor {
        info: DeviceInfo {
            // Windows often reports "Generic PnP Monitor" for every display,
            // so include the serial (or index) to keep ids unique.
            id: format!(
                "ddc:{}:{}",
                panel.id,
                panel.serial.clone().unwrap_or_else(|| index.to_string())
            ),
            name,
            manufacturer: panel.manufacturer.clone(),
            kind: DeviceKind::Monitor,
            module: "ddc",
            usb_id: None,
        },
        vcp,
        brightness_max,
        contrast_max,
    })
}

/// The real displays, through ddc-hi.
pub mod real {
    use super::{Panel, Vcp};
    use anyhow::Result;
    use ddc_hi::{Ddc, Display};

    /// `Display` holds raw OS handles (a physical monitor `HANDLE` on
    /// Windows, an IOKit service on macOS, a file on Linux), so it is not
    /// `Send` by type.
    struct SendDisplay(Display);

    // SAFETY: with the NVAPI backend disabled, each `Display` owns its
    // handle exclusively (no shared `Rc`), and these OS handles may be used
    // from any thread. A `Monitor` is only used by one worker thread at a
    // time.
    unsafe impl Send for SendDisplay {}

    impl Vcp for SendDisplay {
        fn get(&mut self, code: u8) -> Result<(u16, u16)> {
            let v = self.0.handle.get_vcp_feature(code)?;
            Ok((v.value(), v.maximum()))
        }
        fn set(&mut self, code: u8, value: u16) -> Result<()> {
            self.0.handle.set_vcp_feature(code, value)
        }
    }

    /// Every display the OS lists, with its DDC/CI channel.
    pub fn panels() -> Vec<(Panel, Box<dyn Vcp>)> {
        Display::enumerate()
            .into_iter()
            .map(|d| {
                let panel = Panel {
                    id: d.info.id.clone(),
                    model: d.info.model_name.clone(),
                    manufacturer: d.info.manufacturer_id.clone(),
                    serial: d.info.serial_number.clone(),
                };
                (panel, Box::new(SendDisplay(d)) as Box<dyn Vcp>)
            })
            .collect()
    }
}

pub struct Monitor {
    info: DeviceInfo,
    vcp: Box<dyn Vcp>,
    brightness_max: u16,
    contrast_max: Option<u16>,
}

impl Monitor {
    fn code(id: &str) -> Result<u8> {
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
        let (v, _) = self.vcp.get(Self::code(id)?)?;
        Ok(Value::Int(v as i64))
    }

    fn set(&mut self, id: &str, value: Value) -> Result<()> {
        let Value::Int(v) = value else {
            bail!("expected a number")
        };
        let max = match id {
            "contrast" => self.contrast_max.unwrap_or(0),
            _ => self.brightness_max,
        };
        if v < 0 || v > max as i64 {
            bail!("{v} is outside 0..={max}");
        }
        self.vcp.set(Self::code(id)?, v as u16)
    }
}
