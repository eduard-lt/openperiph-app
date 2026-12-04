//! HID access for modules.
//!
//! Modules never touch hidapi directly. They get a [`HidTransport`] from the
//! [`HidHost`], which checks the module's manifest before opening anything.
//! The backend is swappable so modules can be tested against scripted
//! exchanges instead of real hardware (see [`crate::testing`]).

use std::ffi::{CStr, CString};
use std::sync::{Arc, Mutex};

use anyhow::{bail, Result};

use crate::capture::CaptureLog;
use crate::Manifest;

/// Words every busy error carries, so the state survives being turned into
/// text (WASM modules see host errors as strings, clients over IPC too).
pub const BUSY_TEXT: &str = "in use by another app";

/// The OS refused access because another program holds the device
/// exclusively (a vendor app). Not a fault of the device: retrying soon
/// won't help, closing the other program will.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Busy(pub String);

impl std::fmt::Display for Busy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{BUSY_TEXT} ({})", self.0)
    }
}

impl std::error::Error for Busy {}

/// True if `e` (or something it wraps) says the device is busy.
pub fn is_busy(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.is::<Busy>()) || is_busy_text(&format!("{e:#}"))
}

/// True if an OS or hidapi error message means "another program has it":
/// Windows' access denied (5) and sharing violation (32), Linux `EBUSY`,
/// macOS `kIOReturnExclusiveAccess`.
pub fn is_busy_text(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    [
        BUSY_TEXT,
        "access is denied",
        "0x00000005",
        "sharing violation",
        "being used by another process",
        "0x00000020",
        "device or resource busy",
        "exclusive access",
        "e00002c5",
    ]
    .iter()
    .any(|w| m.contains(w))
}

/// Turn an OS error into [`Busy`] when it means busy.
#[cfg(feature = "hidapi")]
fn os_error(e: hidapi::HidError) -> anyhow::Error {
    let text = e.to_string();
    if is_busy_text(&text) {
        anyhow::Error::new(Busy(text))
    } else {
        anyhow::Error::new(e)
    }
}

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
        hidapi::HidDevice::write(self, data).map_err(os_error)
    }
    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize> {
        hidapi::HidDevice::read_timeout(self, buf, timeout_ms).map_err(os_error)
    }
    fn send_feature_report(&mut self, data: &[u8]) -> Result<()> {
        hidapi::HidDevice::send_feature_report(self, data).map_err(os_error)
    }
    fn get_feature_report(&mut self, buf: &mut [u8]) -> Result<usize> {
        hidapi::HidDevice::get_feature_report(self, buf).map_err(os_error)
    }
    fn get_input_report(&mut self, buf: &mut [u8]) -> Result<usize> {
        hidapi::HidDevice::get_input_report(self, buf).map_err(os_error)
    }
    fn get_report_descriptor(&mut self, buf: &mut [u8]) -> Result<usize> {
        hidapi::HidDevice::get_report_descriptor(self, buf).map_err(os_error)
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
        Ok(Box::new(self.0.open_path(path).map_err(os_error)?))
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

/// An interface a module couldn't use because another program has it.
#[derive(Debug, Clone)]
pub struct BusyInterface {
    /// The module that tried.
    pub module: String,
    pub candidate: HidCandidate,
}

/// Interfaces found busy, shared with the transports that notice it.
#[derive(Debug, Clone, Default)]
struct BusyLog(Arc<Mutex<Vec<BusyInterface>>>);

impl BusyLog {
    fn note(&self, module: &str, c: &HidCandidate) {
        let mut v = self.0.lock().expect("busy log");
        // Once per interface, however often a module retries.
        if !v.iter().any(|b| b.candidate.path == c.path) {
            v.push(BusyInterface {
                module: module.to_owned(),
                candidate: c.clone(),
            });
        }
    }
}

/// Notes busy errors on one handle; passes everything through unchanged.
struct BusyWatch {
    inner: Box<dyn HidTransport>,
    log: BusyLog,
    module: String,
    candidate: HidCandidate,
}

impl BusyWatch {
    fn check<T>(&self, r: Result<T>) -> Result<T> {
        if let Err(e) = &r {
            if is_busy(e) {
                self.log.note(&self.module, &self.candidate);
            }
        }
        r
    }
}

impl HidTransport for BusyWatch {
    fn write(&mut self, data: &[u8]) -> Result<usize> {
        let r = self.inner.write(data);
        self.check(r)
    }
    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize> {
        let r = self.inner.read_timeout(buf, timeout_ms);
        self.check(r)
    }
    fn send_feature_report(&mut self, data: &[u8]) -> Result<()> {
        let r = self.inner.send_feature_report(data);
        self.check(r)
    }
    fn get_feature_report(&mut self, buf: &mut [u8]) -> Result<usize> {
        let r = self.inner.get_feature_report(buf);
        self.check(r)
    }
    fn get_input_report(&mut self, buf: &mut [u8]) -> Result<usize> {
        let r = self.inner.get_input_report(buf);
        self.check(r)
    }
    fn get_report_descriptor(&mut self, buf: &mut [u8]) -> Result<usize> {
        let r = self.inner.get_report_descriptor(buf);
        self.check(r)
    }
}

/// Enumerates once and opens handles on behalf of modules.
pub struct HidHost {
    backend: Box<dyn HidBackend>,
    candidates: Vec<HidCandidate>,
    recorder: Option<CaptureLog>,
    busy: BusyLog,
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
            busy: BusyLog::default(),
        }
    }

    /// Vendor-defined interfaces that a module found held by another
    /// program since the last call, and forget them. Standard collections
    /// (the system's own mouse and keyboard input) are left out: Windows
    /// keeps those to itself, which isn't another app.
    pub fn take_busy(&self) -> Vec<BusyInterface> {
        std::mem::take(&mut *self.busy.0.lock().expect("busy log"))
            .into_iter()
            .filter(|b| b.candidate.usage_page >= 0xFF00)
            .collect()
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
        let t = match self.backend.open(&c.path) {
            Ok(t) => t,
            Err(e) => {
                if is_busy(&e) {
                    self.busy.note(m.id, c);
                }
                return Err(e);
            }
        };
        let t = Box::new(BusyWatch {
            inner: t,
            log: self.busy.clone(),
            module: m.id.to_owned(),
            candidate: c.clone(),
        });
        Ok(match &self.recorder {
            Some(log) => log.wrap(m.id, c, t),
            None => t,
        })
    }
}
