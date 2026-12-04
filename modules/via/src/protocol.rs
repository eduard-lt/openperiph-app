//! The VIA raw-HID protocol: 32-byte reports on usage page 0xFF60, usage
//! 0x61, each answered by an echo of the command (or 0xFF: unknown).
//!
//! **Only the commands in [`ALLOWED`] are ever sent.** Reset, EEPROM reset,
//! bootloader jump, macro reset and bulk keymap writes are refused at this
//! one choke point, so no code path in OpenPeriph can send them.

use anyhow::{bail, Result};
use openperiph_core::HidTransport;

pub const REPORT_LEN: usize = 32;
const TIMEOUT_MS: i32 = 500;

pub const GET_PROTOCOL_VERSION: u8 = 0x01;
pub const GET_KEYBOARD_VALUE: u8 = 0x02;
pub const KEYMAP_SET_KEYCODE: u8 = 0x05;
pub const CUSTOM_SET_VALUE: u8 = 0x07;
pub const CUSTOM_GET_VALUE: u8 = 0x08;
pub const CUSTOM_SAVE: u8 = 0x09;
pub const MACRO_GET_COUNT: u8 = 0x0C;
pub const MACRO_GET_BUFFER_SIZE: u8 = 0x0D;
pub const MACRO_GET_BUFFER: u8 = 0x0E;
pub const MACRO_SET_BUFFER: u8 = 0x0F;
pub const KEYMAP_GET_LAYER_COUNT: u8 = 0x11;
pub const KEYMAP_GET_BUFFER: u8 = 0x12;
pub const UNHANDLED: u8 = 0xFF;

/// `GET_KEYBOARD_VALUE` ids.
pub const VALUE_LAYOUT_OPTIONS: u8 = 0x02;

/// Every command OpenPeriph may send. Not 0x04 (get one key): some vendor
/// firmwares answer it wrongly, so keys are read from the buffer. Never: 0x03 set keyboard value,
/// 0x06 keymap reset, 0x0A EEPROM reset, 0x0B bootloader jump, 0x10 macro
/// reset, 0x13 keymap buffer write.
pub const ALLOWED: &[u8] = &[
    GET_PROTOCOL_VERSION,
    GET_KEYBOARD_VALUE,
    KEYMAP_SET_KEYCODE,
    CUSTOM_SET_VALUE,
    CUSTOM_GET_VALUE,
    CUSTOM_SAVE,
    MACRO_GET_COUNT,
    MACRO_GET_BUFFER_SIZE,
    MACRO_GET_BUFFER,
    MACRO_SET_BUFFER,
    KEYMAP_GET_LAYER_COUNT,
    KEYMAP_GET_BUFFER,
];

/// Clears the macro buffer. Never sent on its own: only as the first step
/// of [`Link::write_macros`], the VIA app's save sequence, which some
/// firmwares (the QwertyKey75's) need to keep macros at all.
pub const MACRO_RESET: u8 = 0x10;

/// Most reports skipped while waiting for one reply.
const MAX_SKIPPED: usize = 8;

/// Bytes of data in one buffer read or write (32 minus the 4-byte header).
pub const CHUNK: usize = REPORT_LEN - 4;

pub struct Link {
    hid: Box<dyn HidTransport>,
}

impl Link {
    pub fn new(hid: Box<dyn HidTransport>) -> Self {
        Self { hid }
    }

    /// Send one command and read its reply. The reply is either an echo of
    /// the command id or [`UNHANDLED`]. Reports that are neither (some
    /// keyboards send extra reports after a write) are skipped, and any
    /// left over from before are thrown away before sending.
    pub fn command(&mut self, data: &[u8]) -> Result<[u8; REPORT_LEN]> {
        self.command_matching(data, |_| true)
    }

    /// Like [`Link::command`], with `matches` also checking the reply's
    /// bytes after the id (key position, buffer offset).
    fn command_matching(
        &mut self,
        data: &[u8],
        matches: impl Fn(&[u8; REPORT_LEN]) -> bool,
    ) -> Result<[u8; REPORT_LEN]> {
        let Some(&cmd) = data.first() else {
            bail!("VIA: empty command");
        };
        if !ALLOWED.contains(&cmd) {
            bail!("VIA: command {cmd:#04x} is never sent by OpenPeriph");
        }
        self.send(data, matches)
    }

    /// [`Link::command_matching`] without the allow-list check.
    fn send(
        &mut self,
        data: &[u8],
        matches: impl Fn(&[u8; REPORT_LEN]) -> bool,
    ) -> Result<[u8; REPORT_LEN]> {
        let cmd = data[0];
        if data.len() > REPORT_LEN {
            bail!("VIA: command too long");
        }
        // Throw away reports nobody read (a late or extra answer).
        let mut resp = [0u8; REPORT_LEN];
        for _ in 0..MAX_SKIPPED {
            if self.hid.read_timeout(&mut resp, 0)? == 0 {
                break;
            }
        }
        let mut buf = [0u8; REPORT_LEN + 1]; // byte 0 = report id
        buf[1..=data.len()].copy_from_slice(data);
        self.hid.write(&buf)?;
        let mut skipped = Vec::new();
        loop {
            let mut resp = [0u8; REPORT_LEN];
            let n = self.hid.read_timeout(&mut resp, TIMEOUT_MS)?;
            if n == 0 {
                if skipped.is_empty() {
                    bail!("VIA: no response");
                }
                bail!(
                    "VIA: no reply to command {cmd:#04x}, only other reports: {}",
                    skipped.join(", ")
                );
            }
            if resp[0] == UNHANDLED || (resp[0] == cmd && matches(&resp)) {
                return Ok(resp);
            }
            skipped.push(
                resp[..8]
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<Vec<_>>()
                    .join(" "),
            );
            if skipped.len() >= MAX_SKIPPED {
                bail!(
                    "VIA: no reply to command {cmd:#04x}, only other reports: {}",
                    skipped.join(", ")
                );
            }
        }
    }

    /// Like [`Link::command`], but an unknown-command answer is an error.
    fn handled(&mut self, data: &[u8], what: &str) -> Result<[u8; REPORT_LEN]> {
        let r = self.command(data)?;
        if r[0] == UNHANDLED {
            bail!("the keyboard doesn't support {what}");
        }
        Ok(r)
    }

    pub fn protocol(&mut self) -> Result<u16> {
        let r = self.handled(&[GET_PROTOCOL_VERSION], "VIA")?;
        Ok(u16::from_be_bytes([r[1], r[2]]))
    }

    pub fn layer_count(&mut self) -> Result<u8> {
        Ok(self.handled(&[KEYMAP_GET_LAYER_COUNT], "keymap layers")?[1])
    }

    /// The packed layout options, if the keyboard has the value.
    pub fn layout_options(&mut self) -> Result<Option<u32>> {
        let r = self.command(&[GET_KEYBOARD_VALUE, VALUE_LAYOUT_OPTIONS])?;
        if r[0] == UNHANDLED {
            return Ok(None);
        }
        Ok(Some(u32::from_be_bytes([r[2], r[3], r[4], r[5]])))
    }

    /// One keycode, at `index` in the keymap buffer
    /// (`(layer × rows + row) × cols + col`). Read from the buffer rather
    /// than with the single-key command, which some vendor firmwares
    /// answer wrongly (the QwertyKey75's replies `01 …`).
    pub fn keymap_key(&mut self, index: usize) -> Result<u16> {
        let b = self.read_buffer(KEYMAP_GET_BUFFER, index * 2, 2, "reading the keymap")?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    pub fn set_key(&mut self, layer: u8, row: u8, col: u8, code: u16) -> Result<()> {
        let [hi, lo] = code.to_be_bytes();
        self.handled(
            &[KEYMAP_SET_KEYCODE, layer, row, col, hi, lo],
            "changing keys",
        )?;
        Ok(())
    }

    /// `len` bytes of a buffer, read `CHUNK` at a time with `cmd`
    /// (keymap or macro buffer).
    fn read_buffer(&mut self, cmd: u8, start: usize, len: usize, what: &str) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            let Ok(off) = u16::try_from(start + out.len()) else {
                bail!("VIA: buffer offset out of range");
            };
            let n = CHUNK.min(len - out.len());
            let [hi, lo] = off.to_be_bytes();
            // A reply for another offset is an old answer: skip it.
            let r = self.command_matching(&[cmd, hi, lo, n as u8], |r| r[1..3] == [hi, lo])?;
            if r[0] == UNHANDLED {
                bail!("the keyboard doesn't support {what}");
            }
            out.extend_from_slice(&r[4..4 + n]);
        }
        Ok(out)
    }

    /// The whole keymap: `layers × rows × cols` big-endian keycodes.
    pub fn keymap_buffer(&mut self, len: usize) -> Result<Vec<u8>> {
        self.read_buffer(KEYMAP_GET_BUFFER, 0, len, "reading the keymap")
    }

    pub fn macro_count(&mut self) -> Result<Option<u8>> {
        let r = self.command(&[MACRO_GET_COUNT])?;
        Ok((r[0] != UNHANDLED).then_some(r[1]))
    }

    pub fn macro_buffer_size(&mut self) -> Result<u16> {
        let r = self.handled(&[MACRO_GET_BUFFER_SIZE], "macros")?;
        Ok(u16::from_be_bytes([r[1], r[2]]))
    }

    pub fn macro_buffer(&mut self, len: usize) -> Result<Vec<u8>> {
        self.read_buffer(MACRO_GET_BUFFER, 0, len, "reading macros")
    }

    /// Replace the macros the way the VIA app does (keyboard-api.ts
    /// `setMacroBytes`), since firmwares are tested against it: clear the
    /// buffer, mark the last byte `FF` (write in progress), write `data`
    /// in chunks, then mark the last byte `00` (done), even if a chunk
    /// failed. `size` is the keyboard's buffer size.
    pub fn write_macros(&mut self, size: usize, data: &[u8]) -> Result<()> {
        if size == 0 || data.len() > size {
            bail!("VIA: macros don't fit the buffer");
        }
        let last = (size - 1) as u16;
        let r = self.send(&[MACRO_RESET], |_| true)?;
        if r[0] == UNHANDLED {
            bail!("the keyboard doesn't support changing macros");
        }
        let written = (|| {
            self.write_macro_chunk(last, &[0xFF])?;
            for start in (0..data.len()).step_by(CHUNK) {
                let end = (start + CHUNK).min(data.len());
                self.write_macro_chunk(start as u16, &data[start..end])?;
            }
            Ok(())
        })();
        let done = self.write_macro_chunk(last, &[0x00]);
        written.and(done)
    }

    /// Write up to `CHUNK` bytes of the macro buffer at `offset`.
    fn write_macro_chunk(&mut self, offset: u16, data: &[u8]) -> Result<()> {
        if data.is_empty() || data.len() > CHUNK {
            bail!("VIA: bad macro chunk");
        }
        let [hi, lo] = offset.to_be_bytes();
        let mut cmd = vec![MACRO_SET_BUFFER, hi, lo, data.len() as u8];
        cmd.extend_from_slice(data);
        self.handled(&cmd, "changing macros")?;
        Ok(())
    }

    /// The bytes after `address` (channel, value id, …); `None` if the
    /// keyboard doesn't know the value.
    pub fn custom_get(&mut self, address: &[u8], width: usize) -> Result<Option<Vec<u8>>> {
        let mut cmd = vec![CUSTOM_GET_VALUE];
        cmd.extend_from_slice(address);
        let r = self.command(&cmd)?;
        if r[0] == UNHANDLED {
            return Ok(None);
        }
        let at = 1 + address.len();
        Ok(Some(r[at..at + width].to_vec()))
    }

    pub fn custom_set(&mut self, address: &[u8], data: &[u8]) -> Result<()> {
        let mut cmd = vec![CUSTOM_SET_VALUE];
        cmd.extend_from_slice(address);
        cmd.extend_from_slice(data);
        self.handled(&cmd, "this setting")?;
        Ok(())
    }

    pub fn custom_save(&mut self, channel: u8) -> Result<()> {
        self.handled(&[CUSTOM_SAVE, channel], "saving settings")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Refuses;
    impl HidTransport for Refuses {
        fn write(&mut self, _: &[u8]) -> Result<usize> {
            panic!("nothing may reach the device")
        }
        fn read_timeout(&mut self, _: &mut [u8], _: i32) -> Result<usize> {
            panic!("nothing may reach the device")
        }
        fn send_feature_report(&mut self, _: &[u8]) -> Result<()> {
            panic!("nothing may reach the device")
        }
        fn get_feature_report(&mut self, _: &mut [u8]) -> Result<usize> {
            panic!("nothing may reach the device")
        }
        fn get_input_report(&mut self, _: &mut [u8]) -> Result<usize> {
            panic!("nothing may reach the device")
        }
        fn get_report_descriptor(&mut self, _: &mut [u8]) -> Result<usize> {
            panic!("nothing may reach the device")
        }
    }

    /// Answers each command after `extra` unrelated reports, and starts
    /// with one stale report waiting.
    struct Chatty {
        queue: std::collections::VecDeque<[u8; REPORT_LEN]>,
        extra: usize,
    }
    impl HidTransport for Chatty {
        fn write(&mut self, data: &[u8]) -> Result<usize> {
            for _ in 0..self.extra {
                let mut r = [0u8; REPORT_LEN];
                r[0] = 0x01;
                self.queue.push_back(r);
            }
            let mut r = [0u8; REPORT_LEN];
            r[..REPORT_LEN].copy_from_slice(&data[1..=REPORT_LEN]);
            r[4] = 0x00;
            r[5] = 0x05; // keycode KC_B for a buffer read
            self.queue.push_back(r);
            Ok(data.len())
        }
        fn read_timeout(&mut self, buf: &mut [u8], _: i32) -> Result<usize> {
            match self.queue.pop_front() {
                Some(r) => {
                    buf[..REPORT_LEN].copy_from_slice(&r);
                    Ok(REPORT_LEN)
                }
                None => Ok(0),
            }
        }
        fn send_feature_report(&mut self, _: &[u8]) -> Result<()> {
            unreachable!()
        }
        fn get_feature_report(&mut self, _: &mut [u8]) -> Result<usize> {
            unreachable!()
        }
        fn get_input_report(&mut self, _: &mut [u8]) -> Result<usize> {
            unreachable!()
        }
        fn get_report_descriptor(&mut self, _: &mut [u8]) -> Result<usize> {
            unreachable!()
        }
    }

    fn chatty(extra: usize) -> Link {
        let mut stale = [0u8; REPORT_LEN];
        stale[0] = KEYMAP_GET_BUFFER; // an old answer for another offset
        stale[1..6].copy_from_slice(&[0, 0, 2, 0, 0x29]);
        Link::new(Box::new(Chatty {
            queue: [stale].into(),
            extra,
        }))
    }

    #[test]
    fn extra_and_stale_reports_are_skipped() {
        let mut l = chatty(2);
        l.set_key(1, 2, 1, 0x05).unwrap();
        assert_eq!(l.keymap_key(161).unwrap(), 0x05);
        // Too many: an error naming what came instead.
        let e = chatty(MAX_SKIPPED + 1)
            .keymap_key(161)
            .unwrap_err()
            .to_string();
        assert!(e.contains("only other reports: 01 00"), "{e}");
    }

    #[test]
    fn dangerous_commands_never_leave() {
        let mut l = Link::new(Box::new(Refuses));
        for cmd in [0x03, 0x06, 0x0A, 0x0B, MACRO_RESET, 0x13, 0x00, 0xFE] {
            let e = l.command(&[cmd]).unwrap_err().to_string();
            assert!(e.contains("never sent"), "{cmd:#04x}: {e}");
        }
        assert!(l.command(&[]).is_err());
    }
}
