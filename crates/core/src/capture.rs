//! Recording real HID exchanges into fixture files, and reading them back.
//!
//! `openperiph capture` turns recording on in [`HidHost`](crate::HidHost):
//! every handle a module opens is wrapped so that each write, read and
//! report request is logged. The log is written as a small text format that
//! tests replay with [`crate::testing::ScriptedHid::from_fixture`]:
//!
//! ```text
//! # comment
//! D 05 01 09 02            report descriptor
//! W 00 b0 -> b0 00 03 ..64  write, then the input report read back
//! W 00 09                  write with no reply
//! GF 05 -> 05 00 50        get_feature_report(id 5) and its answer
//! GI 07 ->                 get_input_report(id 7) that failed
//! P 07 80 01               input report pushed by the device
//! ```
//!
//! `..N` pads with zeros up to N bytes and `00*N` is N zero bytes, so long
//! reports stay readable.

use std::sync::{Arc, Mutex};

use anyhow::{anyhow, bail, Context, Result};

use crate::testing::{Exchange, Op};
use crate::{HidCandidate, HidTransport};

/// One line of a fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Descriptor(Vec<u8>),
    Exchange(Exchange),
    Pushed(Vec<u8>),
}

/// Everything one module did with one opened handle.
#[derive(Debug, Clone)]
pub struct Session {
    pub module: String,
    pub candidate: HidCandidate,
    pub entries: Vec<Entry>,
}

impl Session {
    /// The session as fixture text, with a header describing the device.
    pub fn to_fixture(&self) -> String {
        let c = &self.candidate;
        let mut s = format!(
            "# openperiph capture: {:04x}:{:04x} if{} {:04x}/{:04x} {}\n# module: {}\n",
            c.vendor_id,
            c.product_id,
            c.interface_number,
            c.usage_page,
            c.usage,
            c.product.as_deref().unwrap_or(""),
            self.module
        );
        for e in &self.entries {
            s.push_str(&format_entry(e));
            s.push('\n');
        }
        s
    }
}

/// Shared log that every recording transport appends to.
#[derive(Debug, Clone, Default)]
pub struct CaptureLog(Arc<Mutex<Vec<Session>>>);

impl CaptureLog {
    pub fn sessions(&self) -> Vec<Session> {
        self.0.lock().expect("capture log").clone()
    }

    pub(crate) fn wrap(
        &self,
        module: &str,
        candidate: &HidCandidate,
        inner: Box<dyn HidTransport>,
    ) -> Box<dyn HidTransport> {
        let mut sessions = self.0.lock().expect("capture log");
        sessions.push(Session {
            module: module.to_owned(),
            candidate: candidate.clone(),
            entries: Vec::new(),
        });
        Box::new(Recording {
            inner,
            log: self.clone(),
            index: sessions.len() - 1,
        })
    }

    fn push(&self, index: usize, entry: Entry) {
        self.0.lock().expect("capture log")[index]
            .entries
            .push(entry);
    }

    /// Attach a read to the latest write that has no reply yet, otherwise
    /// record it as pushed by the device.
    fn push_read(&self, index: usize, data: &[u8]) {
        let mut sessions = self.0.lock().expect("capture log");
        let entries = &mut sessions[index].entries;
        if let Some(Entry::Exchange(x)) = entries.last_mut() {
            if x.op == Op::Write && x.reply.is_empty() {
                x.reply = data.to_vec();
                return;
            }
        }
        entries.push(Entry::Pushed(data.to_vec()));
    }
}

struct Recording {
    inner: Box<dyn HidTransport>,
    log: CaptureLog,
    index: usize,
}

impl HidTransport for Recording {
    fn write(&mut self, data: &[u8]) -> Result<usize> {
        let n = self.inner.write(data)?;
        self.log
            .push(self.index, Entry::Exchange(Exchange::new(data, &[])));
        Ok(n)
    }

    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize> {
        let n = self.inner.read_timeout(buf, timeout_ms)?;
        if n > 0 {
            self.log.push_read(self.index, &buf[..n]);
        }
        Ok(n)
    }

    fn send_feature_report(&mut self, data: &[u8]) -> Result<()> {
        self.inner.send_feature_report(data)?;
        self.log
            .push(self.index, Entry::Exchange(Exchange::new(data, &[])));
        Ok(())
    }

    fn get_feature_report(&mut self, buf: &mut [u8]) -> Result<usize> {
        let id = buf.first().copied().unwrap_or(0);
        let r = self.inner.get_feature_report(buf);
        let reply = r.as_ref().map(|&n| buf[..n].to_vec()).unwrap_or_default();
        self.log.push(
            self.index,
            Entry::Exchange(Exchange::get_feature(id, &reply)),
        );
        r
    }

    fn get_input_report(&mut self, buf: &mut [u8]) -> Result<usize> {
        let id = buf.first().copied().unwrap_or(0);
        let r = self.inner.get_input_report(buf);
        let reply = r.as_ref().map(|&n| buf[..n].to_vec()).unwrap_or_default();
        self.log
            .push(self.index, Entry::Exchange(Exchange::get_input(id, &reply)));
        r
    }

    fn get_report_descriptor(&mut self, buf: &mut [u8]) -> Result<usize> {
        let n = self.inner.get_report_descriptor(buf)?;
        self.log
            .push(self.index, Entry::Descriptor(buf[..n].to_vec()));
        Ok(n)
    }
}

// ---------------------------------------------------------------------------
// Text format
// ---------------------------------------------------------------------------

/// Hex bytes. Trailing zeros of a long report become `..len`, and runs of
/// four or more zeros inside it become `00*count`.
pub fn format_bytes(b: &[u8]) -> String {
    let end = b.iter().rposition(|&x| x != 0).map_or(0, |i| i + 1);
    let mut toks: Vec<String> = Vec::new();
    let mut i = 0;
    while i < end {
        let run = b[i..end].iter().take_while(|&&x| x == 0).count();
        if run >= 4 {
            toks.push(format!("00*{run}"));
            i += run;
        } else {
            toks.push(format!("{:02x}", b[i]));
            i += 1;
        }
    }
    match b.len() - end {
        0 => {}
        // Short zero tails are clearer written out.
        n @ 1..=2 => toks.extend(std::iter::repeat_n("00".to_owned(), n)),
        _ => toks.push(format!("..{}", b.len())),
    }
    toks.join(" ")
}

pub fn parse_bytes(s: &str) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for tok in s.split_whitespace() {
        if let Some(len) = tok.strip_prefix("..") {
            let len: usize = len.parse().with_context(|| format!("bad length '{tok}'"))?;
            if len < out.len() {
                bail!("'..{len}' is shorter than the bytes before it");
            }
            out.resize(len, 0);
        } else if let Some((byte, count)) = tok.split_once('*') {
            let byte = u8::from_str_radix(byte, 16).with_context(|| format!("bad byte '{tok}'"))?;
            let count: usize = count
                .parse()
                .with_context(|| format!("bad count '{tok}'"))?;
            out.extend(std::iter::repeat_n(byte, count));
        } else {
            out.push(u8::from_str_radix(tok, 16).with_context(|| format!("bad byte '{tok}'"))?);
        }
    }
    Ok(out)
}

fn format_entry(e: &Entry) -> String {
    match e {
        Entry::Descriptor(d) => format!("D {}", format_bytes(d)),
        Entry::Pushed(p) => format!("P {}", format_bytes(p)),
        Entry::Exchange(x) => {
            let req = format_bytes(&x.expect);
            match x.op {
                Op::Write if x.reply.is_empty() => format!("W {req}"),
                Op::Write => format!("W {req} -> {}", format_bytes(&x.reply)),
                Op::GetFeature => format!("GF {req} -> {}", format_bytes(&x.reply)),
                Op::GetInput => format!("GI {req} -> {}", format_bytes(&x.reply)),
            }
            .trim_end()
            .to_owned()
        }
    }
}

/// Parse fixture text. Blank lines and `#` comments are skipped.
pub fn parse_fixture(text: &str) -> Result<Vec<Entry>> {
    let mut out = Vec::new();
    for (n, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let entry = parse_line(line).with_context(|| format!("fixture line {}: '{raw}'", n + 1));
        out.push(entry?);
    }
    Ok(out)
}

fn parse_line(line: &str) -> Result<Entry> {
    let (tag, rest) = line.split_once(' ').unwrap_or((line, ""));
    let (req, reply) = match rest.split_once("->") {
        Some((a, b)) => (parse_bytes(a)?, parse_bytes(b)?),
        None => (parse_bytes(rest)?, Vec::new()),
    };
    let one_id = |req: &[u8]| -> Result<u8> {
        match req {
            [id] => Ok(*id),
            _ => Err(anyhow!("expected one report id byte")),
        }
    };
    Ok(match tag {
        "D" => Entry::Descriptor(req),
        "P" => Entry::Pushed(req),
        "W" => Entry::Exchange(Exchange::new(&req, &reply)),
        "GF" => Entry::Exchange(Exchange::get_feature(one_id(&req)?, &reply)),
        "GI" => Entry::Exchange(Exchange::get_input(one_id(&req)?, &reply)),
        other => bail!("unknown tag '{other}'"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{candidate, ScriptedHid};

    #[test]
    fn bytes_round_trip() {
        for b in [
            vec![],
            vec![0],
            vec![0x00, 0xb0],
            vec![0xb0, 0, 3, 3, 0, 0, 0, 0],
            vec![1, 0, 0],
            vec![0; 64],
            {
                let mut r = vec![0u8; 90];
                r[1] = 0x1f;
                r[88] = 0x85;
                r
            },
        ] {
            let s = format_bytes(&b);
            assert_eq!(parse_bytes(&s).unwrap(), b, "{s}");
        }
        assert_eq!(format_bytes(&[0xb0, 0, 3, 0, 0, 0]), "b0 00 03 ..6");
        assert!(parse_bytes("zz").is_err());
        assert!(parse_bytes("01 02 ..1").is_err());
        assert_eq!(format_bytes(&[1, 0, 0, 0, 0, 2]), "01 00*4 02");
        assert_eq!(parse_bytes("ff*3").unwrap(), [0xff; 3]);
    }

    #[test]
    fn fixture_round_trip() {
        let text = "\
# header
D 05 01 09 02
W 00 b0 -> b0 00 03 ..64
W 00 09
GF 05 -> 05 00 50
GI 07 ->
P 07 80 01
";
        let entries = parse_fixture(text).unwrap();
        assert_eq!(entries.len(), 6);
        let s = Session {
            module: "m".into(),
            candidate: candidate("p", 1, 2, 3, 4),
            entries,
        };
        let again = parse_fixture(&s.to_fixture()).unwrap();
        assert_eq!(again, s.entries);
        assert!(parse_fixture("X 00").is_err());
        assert!(parse_fixture("GF 01 02 -> 00").is_err());
    }

    #[test]
    fn recording_logs_what_a_module_does() {
        let fixture = "\
D 06 00 ff
W 00 b0 -> b0 00 03 03
GF 05 -> 05 00 50
";
        let inner = ScriptedHid::from_fixture(fixture).unwrap();
        let log = CaptureLog::default();
        let mut t = log.wrap("test", &candidate("p", 1, 2, 3, 4), Box::new(inner));

        let mut buf = [0u8; 8];
        t.get_report_descriptor(&mut buf).unwrap();
        t.write(&[0x00, 0xb0]).unwrap();
        assert_eq!(t.read_timeout(&mut buf, 0).unwrap(), 4);
        assert_eq!(t.read_timeout(&mut buf, 0).unwrap(), 0);
        buf[0] = 5;
        t.get_feature_report(&mut buf).unwrap();
        drop(t);

        let s = &log.sessions()[0];
        assert_eq!(s.module, "test");
        let body: Vec<_> = s.to_fixture().lines().skip(2).map(str::to_owned).collect();
        assert_eq!(
            body,
            ["D 06 00 ff", "W 00 b0 -> b0 00 03 03", "GF 05 -> 05 00 50"]
        );
    }
}
