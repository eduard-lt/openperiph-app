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

use crate::capture::Entry;
use crate::{HidBackend, HidCandidate, HidHost, HidTransport};

/// How the module talks to the device in one [`Exchange`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// `write` or `send_feature_report`; the reply is queued for `read_timeout`.
    Write,
    /// `get_feature_report`; the reply is returned directly.
    GetFeature,
    /// `get_input_report`; the reply is returned directly.
    GetInput,
}

/// One request the module is expected to send, and the device's reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exchange {
    pub op: Op,
    /// Bytes the request must start with (byte 0 = report id).
    pub expect: Vec<u8>,
    /// Report the device answers with. Empty = no answer (read times out).
    pub reply: Vec<u8>,
    /// Reports the device pushes on its own after this exchange (fixture `P` lines).
    pub pushed_after: Vec<Vec<u8>>,
}

impl Exchange {
    /// A written report and the input report the device answers with.
    pub fn new(expect: &[u8], reply: &[u8]) -> Self {
        Self {
            op: Op::Write,
            expect: expect.to_vec(),
            reply: reply.to_vec(),
            pushed_after: Vec::new(),
        }
    }

    /// A `get_feature_report` for `report_id`. Empty reply = request fails.
    pub fn get_feature(report_id: u8, reply: &[u8]) -> Self {
        Self {
            op: Op::GetFeature,
            expect: vec![report_id],
            reply: reply.to_vec(),
            pushed_after: Vec::new(),
        }
    }

    /// A `get_input_report` for `report_id`. Empty reply = request fails.
    pub fn get_input(report_id: u8, reply: &[u8]) -> Self {
        Self {
            op: Op::GetInput,
            expect: vec![report_id],
            reply: reply.to_vec(),
            pushed_after: Vec::new(),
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
    descriptor: Vec<u8>,
}

impl ScriptedHid {
    pub fn new(script: Vec<Exchange>) -> Self {
        Self {
            script: script.into(),
            replies: VecDeque::new(),
            descriptor: Vec::new(),
        }
    }

    /// Replay a fixture recorded by `openperiph capture` (see [`crate::capture`]).
    pub fn from_fixture(text: &str) -> Result<Self> {
        let mut hid = ScriptedHid::default();
        for entry in crate::capture::parse_fixture(text)? {
            match entry {
                Entry::Descriptor(d) => hid.descriptor = d,
                Entry::Exchange(x) => hid.script.push_back(x),
                // Pushed after the previous exchange, or before everything.
                Entry::Pushed(p) => match hid.script.back_mut() {
                    Some(x) => x.pushed_after.push(p),
                    None => hid.replies.push_back(p),
                },
            }
        }
        Ok(hid)
    }

    /// Report descriptor returned by `get_report_descriptor`.
    pub fn with_descriptor(mut self, descriptor: &[u8]) -> Self {
        self.descriptor = descriptor.to_vec();
        self
    }

    /// Input reports the device pushes on its own, returned by `read_timeout`
    /// before any replies to writes.
    pub fn with_pushed(mut self, reports: &[&[u8]]) -> Self {
        self.replies.extend(reports.iter().map(|r| r.to_vec()));
        self
    }

    /// Check the next exchange, queue what it pushes afterwards, return its reply.
    fn take(&mut self, op: Op, data: &[u8]) -> Result<Vec<u8>> {
        let next = self
            .script
            .pop_front()
            .ok_or_else(|| anyhow!("unexpected {op:?} {data:02x?}: script finished"))?;
        if next.op != op || !data.starts_with(&next.expect) {
            bail!(
                "unexpected {op:?} {data:02x?}, expected {:?} {:02x?}",
                next.op,
                next.expect
            );
        }
        let Exchange {
            reply,
            pushed_after,
            ..
        } = next;
        // A write's reply is read before what the device pushes later.
        if op == Op::Write && !reply.is_empty() {
            self.replies.push_back(reply.clone());
        }
        self.replies.extend(pushed_after);
        Ok(reply)
    }

    fn take_write(&mut self, data: &[u8]) -> Result<()> {
        self.take(Op::Write, data).map(|_| ())
    }

    fn take_get(&mut self, op: Op, buf: &mut [u8]) -> Result<usize> {
        let id = buf.first().copied().unwrap_or(0);
        let reply = self.take(op, &[id])?;
        if reply.is_empty() {
            bail!("{op:?} {id:#04x} failed (scripted)");
        }
        Ok(copy_into(&reply, buf))
    }

    fn take_reply(&mut self, buf: &mut [u8]) -> usize {
        match self.replies.pop_front() {
            Some(r) => copy_into(&r, buf),
            None => 0,
        }
    }
}

fn copy_into(src: &[u8], buf: &mut [u8]) -> usize {
    let n = src.len().min(buf.len());
    buf[..n].copy_from_slice(&src[..n]);
    n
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
        self.take_get(Op::GetFeature, buf)
    }
    fn get_input_report(&mut self, buf: &mut [u8]) -> Result<usize> {
        self.take_get(Op::GetInput, buf)
    }
    fn get_report_descriptor(&mut self, buf: &mut [u8]) -> Result<usize> {
        if self.descriptor.is_empty() {
            bail!("no report descriptor (scripted)");
        }
        Ok(copy_into(&self.descriptor, buf))
    }
}

/// A device another program holds exclusively: it opens (as hidapi does
/// on Windows, with no read or write access), then every request fails the
/// way Windows fails it.
#[derive(Debug, Default)]
pub struct BusyHid;

impl BusyHid {
    fn fail<T>() -> Result<T> {
        Err(crate::Busy("hid_write/WriteFile: (0x00000005) Access is denied.".into()).into())
    }
}

impl HidTransport for BusyHid {
    fn write(&mut self, _data: &[u8]) -> Result<usize> {
        Self::fail()
    }
    fn read_timeout(&mut self, _buf: &mut [u8], _timeout_ms: i32) -> Result<usize> {
        Self::fail()
    }
    fn send_feature_report(&mut self, _data: &[u8]) -> Result<()> {
        Self::fail()
    }
    fn get_feature_report(&mut self, _buf: &mut [u8]) -> Result<usize> {
        Self::fail()
    }
    fn get_input_report(&mut self, _buf: &mut [u8]) -> Result<usize> {
        Self::fail()
    }
    fn get_report_descriptor(&mut self, _buf: &mut [u8]) -> Result<usize> {
        Self::fail()
    }
}

/// Backend that hands out [`ScriptedHid`] devices (or any other test
/// transport) by path. Each opens once.
#[derive(Default)]
pub struct ScriptedBackend {
    devices: RefCell<HashMap<CString, Box<dyn HidTransport>>>,
    candidates: Vec<HidCandidate>,
}

impl ScriptedBackend {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_device(self, path: &str, hid: ScriptedHid) -> Self {
        self.with_transport(path, Box::new(hid))
    }

    /// A device simulated by any transport (e.g. a fake keyboard firmware).
    pub fn with_transport(self, path: &str, hid: Box<dyn HidTransport>) -> Self {
        self.devices
            .borrow_mut()
            .insert(CString::new(path).expect("path without NUL"), hid);
        self
    }

    /// `candidates` is also what [`HidHost::refresh`] returns later.
    pub fn into_host(mut self, candidates: Vec<HidCandidate>) -> HidHost {
        self.candidates = candidates.clone();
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
        Ok(hid)
    }

    fn enumerate(&mut self) -> Result<Vec<HidCandidate>> {
        Ok(self.candidates.clone())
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
