//! DDC/CI fixtures: what a monitor answered, recorded by
//! `openperiph capture ddc` and replayed in tests. The same idea as the HID
//! fixtures in `openperiph_core::capture`, with DDC/CI's own lines:
//!
//! ```text
//! # comment
//! M id=DISPLAY\SAM7304\5&1a2b&0&UID4352 model=LS27A70 manufacturer=SAM
//! G 10 -> 50 100     get VCP 0x10: current 50, maximum 100
//! G 12 ->            get VCP 0x12 that failed
//! S 10 40            set VCP 0x10 to 40 (decimal value)
//! ```
//!
//! Serial numbers are never written: the panel's id and model are enough.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, bail, Context, Result};

use crate::{Panel, Vcp};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A get and its answer (current, maximum); `None` = it failed.
    Get(u8, Option<(u16, u16)>),
    Set(u8, u16),
}

/// A recorded monitor: what the OS said about it and every exchange.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fixture {
    pub panel: Panel,
    pub steps: Vec<Step>,
}

impl Fixture {
    pub fn parse(text: &str) -> Result<Self> {
        let mut f = Fixture::default();
        for (n, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            f.parse_line(line)
                .with_context(|| format!("fixture line {}: '{raw}'", n + 1))?;
        }
        Ok(f)
    }

    fn parse_line(&mut self, line: &str) -> Result<()> {
        let (tag, rest) = line.split_once(' ').unwrap_or((line, ""));
        let code = |s: &str| u8::from_str_radix(s.trim(), 16).context("bad VCP code");
        match tag {
            "M" => {
                for field in rest.split_whitespace() {
                    let (k, v) = field
                        .split_once('=')
                        .ok_or_else(|| anyhow!("expected k=v"))?;
                    let id = v.to_owned();
                    let v = Some(id.clone());
                    match k {
                        "id" => self.panel.id = id,
                        "model" => self.panel.model = v,
                        "manufacturer" => self.panel.manufacturer = v,
                        other => bail!("unknown field '{other}'"),
                    }
                }
            }
            "G" => {
                let (c, answer) = rest
                    .split_once("->")
                    .ok_or_else(|| anyhow!("expected ->"))?;
                let nums: Vec<&str> = answer.split_whitespace().collect();
                let answer = match nums.as_slice() {
                    [] => None,
                    [v, max] => Some((v.parse()?, max.parse()?)),
                    _ => bail!("expected '<value> <maximum>' or nothing"),
                };
                self.steps.push(Step::Get(code(c)?, answer));
            }
            "S" => {
                let (c, v) = rest
                    .trim()
                    .split_once(' ')
                    .ok_or_else(|| anyhow!("expected '<code> <value>'"))?;
                self.steps.push(Step::Set(code(c)?, v.trim().parse()?));
            }
            other => bail!("unknown tag '{other}'"),
        }
        Ok(())
    }

    pub fn to_text(&self) -> String {
        let p = &self.panel;
        let mut s = String::from("# openperiph capture: ddc\n");
        // Spaces would split a field; the model is for people only.
        let field = |v: &str| v.replace(char::is_whitespace, "_");
        s.push_str(&format!("M id={}", field(&p.id)));
        if let Some(m) = &p.model {
            s.push_str(&format!(" model={}", field(m)));
        }
        if let Some(m) = &p.manufacturer {
            s.push_str(&format!(" manufacturer={}", field(m)));
        }
        s.push('\n');
        for step in &self.steps {
            match step {
                Step::Get(c, Some((v, max))) => s.push_str(&format!("G {c:02x} -> {v} {max}\n")),
                Step::Get(c, None) => s.push_str(&format!("G {c:02x} ->\n")),
                Step::Set(c, v) => s.push_str(&format!("S {c:02x} {v}\n")),
            }
        }
        s
    }
}

/// A monitor that follows a fixture, in order. Anything else is an error,
/// and dropping it with steps left panics, as `ScriptedHid` does.
pub struct ScriptedVcp(VecDeque<Step>);

impl ScriptedVcp {
    pub fn new(steps: Vec<Step>) -> Self {
        Self(steps.into())
    }
}

impl Drop for ScriptedVcp {
    fn drop(&mut self) {
        if !std::thread::panicking() && !self.0.is_empty() {
            panic!("ScriptedVcp dropped with steps left: {:?}", self.0);
        }
    }
}

impl Vcp for ScriptedVcp {
    fn get(&mut self, code: u8) -> Result<(u16, u16)> {
        match self.0.pop_front() {
            Some(Step::Get(c, answer)) if c == code => {
                answer.ok_or_else(|| anyhow!("VCP {code:#04x}: no answer (scripted)"))
            }
            other => bail!("unexpected get {code:#04x}, script has {other:?}"),
        }
    }
    fn set(&mut self, code: u8, value: u16) -> Result<()> {
        match self.0.pop_front() {
            Some(Step::Set(c, v)) if (c, v) == (code, value) => Ok(()),
            other => bail!("unexpected set {code:#04x}={value}, script has {other:?}"),
        }
    }
}

/// Logs every exchange of the monitor it wraps.
struct Recording {
    inner: Box<dyn Vcp>,
    log: Arc<Mutex<Vec<Step>>>,
}

impl Vcp for Recording {
    fn get(&mut self, code: u8) -> Result<(u16, u16)> {
        let r = self.inner.get(code);
        let answer = r.as_ref().ok().copied();
        self.log.lock().expect("log").push(Step::Get(code, answer));
        r
    }
    fn set(&mut self, code: u8, value: u16) -> Result<()> {
        self.inner.set(code, value)?;
        self.log.lock().expect("log").push(Step::Set(code, value));
        Ok(())
    }
}

/// Open each monitor and read every setting, never writing, recording what
/// each answered. Monitors that don't answer DDC/CI are recorded too (their
/// failed probe), so a test can check they're skipped.
pub fn capture(panels: Vec<(Panel, Box<dyn Vcp>)>) -> Vec<Fixture> {
    use openperiph_core::Device;
    let mut out = Vec::new();
    for (i, (panel, vcp)) in panels.into_iter().enumerate() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let rec = Box::new(Recording {
            inner: vcp,
            log: log.clone(),
        });
        if let Some(mut m) = crate::open(i, panel.clone(), rec) {
            for s in m.settings() {
                let _ = m.get(s.id);
            }
        }
        let steps = std::mem::take(&mut *log.lock().expect("log"));
        let panel = Panel {
            serial: None,
            ..panel
        };
        out.push(Fixture { panel, steps });
    }
    out
}

/// [`capture`] on the real monitors (`openperiph capture ddc`).
pub fn capture_real() -> Vec<Fixture> {
    capture(crate::real::panels())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::open;
    use openperiph_core::{Device, SettingKind, Value};

    fn replay(text: &str, index: usize) -> Option<crate::Monitor> {
        let f = Fixture::parse(text).unwrap();
        open(index, f.panel, Box::new(ScriptedVcp::new(f.steps)))
    }

    fn range_max(m: &crate::Monitor, id: &str) -> Option<i64> {
        m.settings()
            .into_iter()
            .find(|s| s.id == id)
            .map(|s| match s.kind {
                SettingKind::Range { max, .. } => max,
                other => panic!("{other:?}"),
            })
    }

    #[test]
    fn text_round_trips() {
        let f = Fixture {
            panel: Panel {
                id: r"DISPLAY\SAM7304\5&1a2b&0&UID4352".into(),
                model: Some("Odyssey G7".into()),
                manufacturer: Some("SAM".into()),
                serial: None,
            },
            steps: vec![
                Step::Get(0x10, Some((50, 100))),
                Step::Get(0x12, None),
                Step::Set(0x10, 40),
            ],
        };
        let again = Fixture::parse(&f.to_text()).unwrap();
        assert_eq!(again.steps, f.steps);
        assert_eq!(again.panel.model.as_deref(), Some("Odyssey_G7"));
        assert!(Fixture::parse("G zz -> 1 2").is_err());
        assert!(Fixture::parse("G 10 -> 1").is_err());
        assert!(Fixture::parse("X 10").is_err());
        assert!(Fixture::parse("M serial=123").is_err(), "never kept");
    }

    #[test]
    fn capture_reads_only_and_records_each_monitor() {
        let panels: Vec<(Panel, Box<dyn Vcp>)> = vec![
            (
                Panel {
                    id: "A".into(),
                    serial: Some("SECRET".into()),
                    ..Default::default()
                },
                Box::new(ScriptedVcp::new(vec![
                    Step::Get(0x10, Some((30, 100))),
                    Step::Get(0x12, Some((70, 100))),
                    Step::Get(0x10, Some((30, 100))),
                    Step::Get(0x12, Some((70, 100))),
                ])),
            ),
            (
                Panel {
                    id: "laptop".into(),
                    ..Default::default()
                },
                Box::new(ScriptedVcp::new(vec![Step::Get(0x10, None)])),
            ),
        ];
        let fixtures = capture(panels);
        assert_eq!(fixtures.len(), 2);
        let text = fixtures[0].to_text();
        assert!(!text.contains("SECRET"), "{text}");
        assert!(!text.contains("\nS "), "no writes: {text}");
        // The recording replays.
        let mut m = replay(&text, 0).unwrap();
        assert_eq!(m.get("brightness").unwrap(), Value::Int(30));
        assert_eq!(m.get("contrast").unwrap(), Value::Int(70));
    }

    /// Real captures from the dev machine's two monitors (2026-12-04).
    #[test]
    fn dev_machine_monitors_replay() {
        let mut count = 0;
        for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures")).unwrap() {
            let path = entry.unwrap().path();
            let text = std::fs::read_to_string(&path).unwrap();
            let f = Fixture::parse(&text).unwrap();
            let Some(mut m) = open(
                count,
                f.panel.clone(),
                Box::new(ScriptedVcp::new(f.steps.clone())),
            ) else {
                // Recorded as not answering: nothing more was asked.
                assert_eq!(f.steps.len(), 1, "{}", path.display());
                continue;
            };
            count += 1;
            assert!(m.info().id.starts_with("ddc:"));
            let mut expected = f.steps.iter().filter_map(|s| match s {
                Step::Get(c, a) => Some((*c, *a)),
                Step::Set(..) => None,
            });
            let (_, b) = expected.next().unwrap();
            let (_, bmax) = b.unwrap();
            assert_eq!(range_max(&m, "brightness"), Some(bmax as i64));
            let _contrast_probe = expected.next();
            for s in m.settings() {
                let (code, answer) = expected.next().expect("one read per setting");
                assert_eq!(code, if s.id == "brightness" { 0x10 } else { 0x12 });
                match answer {
                    Some((v, _)) => assert_eq!(m.get(s.id).unwrap(), Value::Int(v as i64)),
                    None => assert!(m.get(s.id).is_err()),
                }
            }
        }
        assert!(count >= 1, "no monitor fixture answered");
    }

    #[test]
    fn writes_are_checked_against_the_maximum() {
        let mut m = replay("M id=X\nG 10 -> 30 50\nG 12 ->\nS 10 50\n", 0).unwrap();
        // Contrast didn't answer the probe: brightness only, 0–50, no unit.
        let s = m.settings();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].unit, None);
        assert_eq!(range_max(&m, "brightness"), Some(50));
        assert!(m.set("brightness", Value::Int(51)).is_err());
        assert!(m.set("contrast", Value::Int(10)).is_err());
        m.set("brightness", Value::Int(50)).unwrap();
    }

    #[test]
    fn a_monitor_without_ddc_is_skipped() {
        assert!(replay("M id=laptop\nG 10 ->\n", 0).is_none());
    }
}
