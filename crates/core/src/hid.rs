//! HID access for modules.
//!
//! Modules never touch hidapi directly. They get a [`HidTransport`] from the
//! [`HidHost`], which checks the module's manifest before opening anything.
//! The backend is swappable so modules can be tested against scripted
//! exchanges instead of real hardware (see [`crate::testing`]).

use std::ffi::{CStr, CString};

use anyhow::{bail, Result};

use crate::capture::CaptureLog;
use crate::Manifest;

/// An open HID interface. Implemented by hidapi devices and by test doubles.
///
/// `Send` because the service moves each open device to its own worker thread.
pub trait HidTransport: Send {
    /// Write an output report. Byte 0 is the report id (0 if unused).
    fn write(&mut self, data: &[u8]) -> Result<usize>;
    /// Read an input report. Returns 0 on timeout.
    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize>;
    /// Send a feature report. Byte 0 is the report id.
    fn send_feature_report(&mut self, data: &[u8]) -> Result<()>;
    /// Get a feature report. Set `buf[0]` to the report id before calling.
    fn get_feature_report(&mut self, buf: &mut [u8]) -> Result<usize>;
    /// Ask the device for an input report. Set `buf[0]` to the report id.
    /// Not every device supports this; many only push input reports.
    fn get_input_report(&mut self, buf: &mut [u8]) -> Result<usize>;
    /// The interface's report descriptor (reconstructed by the OS on Windows).
    fn get_report_descriptor(&mut self, buf: &mut [u8]) -> Result<usize>;
}

#[cfg(feature = "hidapi")]
impl HidTransport for hidapi::HidDevice {
    fn write(&mut self, data: &[u8]) -> Result<usize> {
        Ok(hidapi::HidDevice::write(self, data)?)
    }
    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize> {
        Ok(hidapi::HidDevice::read_timeout(self, buf, timeout_ms)?)
    }
    fn send_feature_report(&mut self, data: &[u8]) -> Result<()> {
        Ok(hidapi::HidDevice::send_feature_report(self, data)?)
    }
    fn get_feature_report(&mut self, buf: &mut [u8]) -> Result<usize> {
        Ok(hidapi::HidDevice::get_feature_report(self, buf)?)
    }
    fn get_input_report(&mut self, buf: &mut [u8]) -> Result<usize> {
        Ok(hidapi::HidDevice::get_input_report(self, buf)?)
    }
    fn get_report_descriptor(&mut self, buf: &mut [u8]) -> Result<usize> {
        Ok(hidapi::HidDevice::get_report_descriptor(self, buf)?)
    }
}

/// Enumerates and opens HID interfaces. Real hidapi in production, scripted in tests.
pub trait HidBackend {
    fn open(&self, path: &CStr) -> Result<Box<dyn HidTransport>>;
    /// Re-enumerate the interfaces currently present.
    fn enumerate(&mut self) -> Result<Vec<HidCandidate>>;
}

#[cfg(feature = "hidapi")]
struct HidApiBackend(hidapi::HidApi);

#[cfg(feature = "hidapi")]
impl HidBackend for HidApiBackend {
    fn open(&self, path: &CStr) -> Result<Box<dyn HidTransport>> {
        Ok(Box::new(self.0.open_path(path)?))
    }

    fn enumerate(&mut self) -> Result<Vec<HidCandidate>> {
        self.0.refresh_devices()?;
        Ok(candidates_from(&self.0))
    }
}

#[cfg(feature = "hidapi")]
fn candidates_from(api: &hidapi::HidApi) -> Vec<HidCandidate> {
    api.device_list()
        .map(|d| HidCandidate {
            vendor_id: d.vendor_id(),
            product_id: d.product_id(),
            usage_page: d.usage_page(),
            usage: d.usage(),
            interface_number: d.interface_number(),
            manufacturer: d.manufacturer_string().map(str::to_owned),
            product: d.product_string().map(str::to_owned),
            serial: d
                .serial_number()
                .map(str::to_owned)
                .filter(|s| !s.is_empty()),
            path: d.path().to_owned(),
        })
        .collect()
}

/// One HID interface found during enumeration.
#[derive(Debug, Clone)]
pub struct HidCandidate {
    pub vendor_id: u16,
    pub product_id: u16,
    pub usage_page: u16,
    pub usage: u16,
    pub interface_number: i32,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial: Option<String>,
    pub path: CString,
}

/// Enumerates once and opens handles on behalf of modules.
pub struct HidHost {
    backend: Box<dyn HidBackend>,
    candidates: Vec<HidCandidate>,
    recorder: Option<CaptureLog>,
}

impl HidHost {
    /// Enumerate real HID devices through hidapi.
    #[cfg(feature = "hidapi")]
    pub fn new() -> Result<Self> {
        let api = hidapi::HidApi::new()?;
        let candidates = candidates_from(&api);
        Ok(Self::with_backend(candidates, Box::new(HidApiBackend(api))))
    }

    /// Build a host from an explicit device list and backend (used by tests).
    pub fn with_backend(candidates: Vec<HidCandidate>, backend: Box<dyn HidBackend>) -> Self {
        Self {
            backend,
            candidates,
            recorder: None,
        }
    }

    /// Log every exchange on handles opened from now on (`openperiph capture`).
    pub fn record(&mut self) -> CaptureLog {
        self.recorder
            .get_or_insert_with(CaptureLog::default)
            .clone()
    }

    /// Re-enumerate after a hotplug event. Open handles stay valid.
    pub fn refresh(&mut self) -> Result<()> {
        self.candidates = self.backend.enumerate()?;
        Ok(())
    }

    pub fn candidates(&self) -> &[HidCandidate] {
        &self.candidates
    }

    /// Candidates visible to a module, according to its manifest.
    pub fn candidates_for<'a>(&'a self, m: &'a Manifest) -> impl Iterator<Item = &'a HidCandidate> {
        self.candidates
            .iter()
            .filter(move |c| m.hid.iter().any(|f| f.matches(c)))
    }

    /// Open a device for a module. Enforces the module's HID permission.
    pub fn open_for(&self, m: &Manifest, c: &HidCandidate) -> Result<Box<dyn HidTransport>> {
        if !m.hid.iter().any(|f| f.matches(c)) {
            bail!(
                "module '{}' has no permission for {:04x}:{:04x}",
                m.id,
                c.vendor_id,
                c.product_id
            );
        }
        let t = self.backend.open(&c.path)?;
        Ok(match &self.recorder {
            Some(log) => log.wrap(m.id, c, t),
            None => t,
        })
    }
}
