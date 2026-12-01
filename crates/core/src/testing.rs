//! Test doubles for modules: scripted HID devices that replay known exchanges.
//!
//! ```
//! use openperiph_core::testing::{candidate, Exchange, ScriptedBackend, ScriptedHid};
//!
//! let hid = ScriptedHid::new(vec![Exchange::new(&[0x00, 0x01], &[0x01, 0x00, 0x0b])]);
//! let backend = ScriptedBackend::new().with_device("kb0", hid);
//! let host = backend.into_host(vec![candidate("kb0", 0x320f, 0x5055, 0xff60, 0x61)]);
//! assert_eq!(host.candidates().len(), 1);
//! # // The script is not consumed here; skip the strict check on drop.
//! # std::mem::forget(host);
//! ```
//!
//! Phase 2 adds `openperiph capture`, which records real exchanges into fixtures
//! in this same shape.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::{CStr, CString};

use anyhow::{anyhow, bail, Result};

use crate::{HidBackend, HidCandidate, HidHost, HidTransport};

/// One request the module is expected to send, and the device's reply.
#[derive(Debug, Clone)]
pub struct Exchange {
    /// Bytes the written report must start with (byte 0 = report id).
    pub expect: Vec<u8>,
    /// Report the device answers with. Empty = no answer (read times out).
    pub reply: Vec<u8>,
}

impl Exchange {
    pub fn new(expect: &[u8], reply: &[u8]) -> Self {
        Self {
            expect: expect.to_vec(),
            reply: reply.to_vec(),
        }
    }
}

/// A fake HID device that follows a script, in order.
///
/// Writing anything other than the next expected request is an error, and
/// dropping the device with unused exchanges panics, so tests fail if a
/// module sends too much or too little.
#[derive(Debug, Default)]
pub struct ScriptedHid {
    script: VecDeque<Exchange>,
    replies: VecDeque<Vec<u8>>,
}

impl ScriptedHid {
    pub fn new(script: Vec<Exchange>) -> Self {
        Self {
            script: script.into(),
            replies: VecDeque::new(),
        }
    }

    fn take_write(&mut self, data: &[u8]) -> Result<()> {
        let next = self
            .script
            .pop_front()
            .ok_or_else(|| anyhow!("unexpected write {data:02x?}: script finished"))?;
        if !data.starts_with(&next.expect) {
            bail!(
                "unexpected write {data:02x?}, expected {:02x?}",
                next.expect
            );
        }
        if !next.reply.is_empty() {
            self.replies.push_back(next.reply);
        }
        Ok(())
    }

    fn take_reply(&mut self, buf: &mut [u8]) -> usize {
        match self.replies.pop_front() {
            Some(r) => {
                let n = r.len().min(buf.len());
                buf[..n].copy_from_slice(&r[..n]);
                n
            }
            None => 0,
        }
    }
}

impl Drop for ScriptedHid {
    fn drop(&mut self) {
        if !std::thread::panicking() && !self.script.is_empty() {
            panic!(
                "ScriptedHid dropped with {} unused exchange(s), next: {:02x?}",
                self.script.len(),
                self.script.front().map(|e| &e.expect)
            );
        }
    }
}

impl HidTransport for ScriptedHid {
    fn write(&mut self, data: &[u8]) -> Result<usize> {
        self.take_write(data)?;
        Ok(data.len())
    }
    fn read_timeout(&mut self, buf: &mut [u8], _timeout_ms: i32) -> Result<usize> {
        Ok(self.take_reply(buf))
    }
    fn send_feature_report(&mut self, data: &[u8]) -> Result<()> {
        self.take_write(data)
    }
    fn get_feature_report(&mut self, buf: &mut [u8]) -> Result<usize> {
        Ok(self.take_reply(buf))
    }
}

/// Backend that hands out [`ScriptedHid`] devices by path. Each opens once.
#[derive(Default)]
pub struct ScriptedBackend {
    devices: RefCell<HashMap<CString, ScriptedHid>>,
}

impl ScriptedBackend {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_device(self, path: &str, hid: ScriptedHid) -> Self {
        self.devices
            .borrow_mut()
            .insert(CString::new(path).expect("path without NUL"), hid);
        self
    }

    pub fn into_host(self, candidates: Vec<HidCandidate>) -> HidHost {
        HidHost::with_backend(candidates, Box::new(self))
    }
}

impl HidBackend for ScriptedBackend {
    fn open(&self, path: &CStr) -> Result<Box<dyn HidTransport>> {
        let hid = self
            .devices
            .borrow_mut()
            .remove(path)
            .ok_or_else(|| anyhow!("no scripted device at {path:?} (or already opened)"))?;
        Ok(Box::new(hid))
    }
}

/// Shorthand for a candidate in tests.
pub fn candidate(
    path: &str,
    vendor_id: u16,
    product_id: u16,
    usage_page: u16,
    usage: u16,
) -> HidCandidate {
    HidCandidate {
        vendor_id,
        product_id,
        usage_page,
        usage,
        interface_number: 0,
        manufacturer: Some("Test".into()),
        product: Some(format!("Test {vendor_id:04x}:{product_id:04x}")),
        serial: None,
        path: CString::new(path).expect("path without NUL"),
    }
}
