//! VIA macros: the bytes a keyboard stores and a text form people edit.
//!
//! A VIA keyboard keeps all its macros in one buffer, each ended by a zero
//! byte. Inside a macro, printable ASCII is typed as text and a few control
//! sequences press keys:
//!
//! | Protocol | Tap / down / up | Delay |
//! |---|---|---|
//! | 11 and later | `01 01 kc` / `01 02 kc` / `01 03 kc` | `01 04 <ASCII digits> '|'` (ms) |
//! | 10 and earlier | `01 kc` / `02 kc` / `03 kc` | none |
//!
//! `kc` is one byte, so only basic keycodes can appear in a macro.
//!
//! The text form (VIA's own): `Hello{KC_ENT}` types "Hello" then taps
//! Enter; `{KC_LCTL,KC_C}` is a chord (press in order, release in reverse);
//! `{+KC_LSFT}` / `{-KC_LSFT}` press and release; `{250}` waits 250 ms;
//! `\{` and `\\` are a literal brace and backslash. Bytes this module
//! doesn't understand are kept as `{#01 05}` so rewriting a macro never
//! loses them.

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};

use crate::keycodes::Table;

/// One step of a macro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MacroStep {
    /// Printable ASCII, typed as is.
    Text(String),
    Tap(u16),
    Down(u16),
    Up(u16),
    /// Milliseconds (protocol 11+), at most [`MAX_DELAY`].
    Delay(u16),
    /// Bytes kept as they were.
    Raw(Vec<u8>),
}

pub const MAX_DELAY: u16 = 9999;

const PREFIX: u8 = 0x01;
const TAP: u8 = 0x01;
const DOWN: u8 = 0x02;
const UP: u8 = 0x03;
const DELAY: u8 = 0x04;
const DELAY_END: u8 = b'|';

fn has_prefix(protocol: u16) -> bool {
    protocol >= 11
}

/// Split a macro buffer into `count` macros. Anything after the last one is
/// unused space.
pub fn decode(buf: &[u8], count: usize, protocol: u16) -> Vec<Vec<MacroStep>> {
    let mut out = Vec::with_capacity(count);
    let mut i = 0;
    while out.len() < count {
        let mut steps = Vec::new();
        while i < buf.len() && buf[i] != 0 {
            let (step, used) = decode_step(&buf[i..], protocol);
            push(&mut steps, step);
            i += used;
        }
        i += 1; // the terminator (or past the end)
        out.push(steps);
    }
    out
}

/// Appends, merging text and raw runs.
fn push(steps: &mut Vec<MacroStep>, step: MacroStep) {
    match (steps.last_mut(), step) {
        (Some(MacroStep::Text(a)), MacroStep::Text(b)) => a.push_str(&b),
        (Some(MacroStep::Raw(a)), MacroStep::Raw(b)) => a.extend(b),
        (_, s) => steps.push(s),
    }
}

/// One step at the start of `b` (not empty, not starting with 0) and how
/// many bytes it used.
fn decode_step(b: &[u8], protocol: u16) -> (MacroStep, usize) {
    let key = |action: u8, at: usize| -> Option<(MacroStep, usize)> {
        let kc = *b.get(at).filter(|k| **k != 0)?;
        let kc = u16::from(kc);
        Some((
            match action {
                TAP => MacroStep::Tap(kc),
                DOWN => MacroStep::Down(kc),
                _ => MacroStep::Up(kc),
            },
            at + 1,
        ))
    };
    let raw = || (MacroStep::Raw(vec![b[0]]), 1);
    if has_prefix(protocol) {
        if b[0] == PREFIX {
            let Some(&action) = b.get(1) else {
                return raw();
            };
            match action {
                TAP | DOWN | UP => return key(action, 2).unwrap_or_else(raw),
                DELAY => {
                    let digits: Vec<u8> = b[2..]
                        .iter()
                        .take_while(|c| c.is_ascii_digit())
                        .copied()
                        .collect();
                    let end = 2 + digits.len();
                    if !digits.is_empty() && b.get(end) == Some(&DELAY_END) {
                        if let Ok(ms) = std::str::from_utf8(&digits).unwrap_or("").parse::<u16>() {
                            return (MacroStep::Delay(ms), end + 1);
                        }
                    }
                    return raw();
                }
                _ => return raw(),
            }
        }
    } else if matches!(b[0], TAP | DOWN | UP) {
        return key(b[0], 1).unwrap_or_else(raw);
    }
    if (0x20..=0x7E).contains(&b[0]) {
        return (MacroStep::Text((b[0] as char).to_string()), 1);
    }
    raw()
}

/// The buffer for these macros, each ended by a zero byte.
pub fn encode(macros: &[Vec<MacroStep>], protocol: u16) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for (n, steps) in macros.iter().enumerate() {
        for s in steps {
            encode_step(s, protocol, &mut out).map_err(|e| anyhow!("macro {n}: {e}"))?;
        }
        out.push(0);
    }
    Ok(out)
}

fn encode_step(s: &MacroStep, protocol: u16, out: &mut Vec<u8>) -> Result<()> {
    let key = |action: u8, kc: u16, out: &mut Vec<u8>| -> Result<()> {
        if kc == 0 || kc > 0xFF {
            bail!("only basic keys can be pressed in a macro, not {kc:#06x}");
        }
        if has_prefix(protocol) {
            out.push(PREFIX);
        }
        out.extend([action, kc as u8]);
        Ok(())
    };
    match s {
        MacroStep::Text(t) => {
            if let Some(c) = t.chars().find(|c| !(' '..='~').contains(c)) {
                bail!("'{c}' can't be typed by a macro (plain ASCII only)");
            }
            out.extend(t.bytes());
        }
        MacroStep::Tap(k) => key(TAP, *k, out)?,
        MacroStep::Down(k) => key(DOWN, *k, out)?,
        MacroStep::Up(k) => key(UP, *k, out)?,
        MacroStep::Delay(ms) => {
            if !has_prefix(protocol) {
                bail!("this keyboard's macros can't wait");
            }
            if *ms == 0 || *ms > MAX_DELAY {
                bail!("a delay is 1–{MAX_DELAY} ms");
            }
            out.extend([PREFIX, DELAY]);
            out.extend(ms.to_string().bytes());
            out.push(DELAY_END);
        }
        MacroStep::Raw(b) => {
            if b.contains(&0) {
                bail!("raw macro bytes can't contain 0");
            }
            out.extend(b);
        }
    }
    Ok(())
}

/// Bytes one macro takes, with its terminator.
pub fn encoded_len(steps: &[MacroStep], protocol: u16) -> Result<usize> {
    Ok(encode(std::slice::from_ref(&steps.to_vec()), protocol)?.len())
}

/// The text form of a macro (see the module docs).
pub fn to_text(steps: &[MacroStep], table: Table, custom: &[String]) -> String {
    let name = |k: u16| table.format(k);
    let mut s = String::new();
    let mut i = 0;
    while i < steps.len() {
        // A chord: n downs then the same n ups in reverse.
        let downs: Vec<u16> = steps[i..]
            .iter()
            .map_while(|s| match s {
                MacroStep::Down(k) => Some(*k),
                _ => None,
            })
            .collect();
        let n = downs.len();
        if n >= 2 && steps.len() >= i + 2 * n {
            let ups = &steps[i + n..i + 2 * n];
            if ups
                .iter()
                .zip(downs.iter().rev())
                .all(|(u, d)| *u == MacroStep::Up(*d))
            {
                let names: Vec<String> = downs.iter().map(|k| name(*k)).collect();
                s.push_str(&format!("{{{}}}", names.join(",")));
                i += 2 * n;
                continue;
            }
        }
        match &steps[i] {
            MacroStep::Text(t) => {
                for c in t.chars() {
                    if c == '{' || c == '\\' {
                        s.push('\\');
                    }
                    s.push(c);
                }
            }
            MacroStep::Tap(k) => s.push_str(&format!("{{{}}}", name(*k))),
            MacroStep::Down(k) => s.push_str(&format!("{{+{}}}", name(*k))),
            MacroStep::Up(k) => s.push_str(&format!("{{-{}}}", name(*k))),
            MacroStep::Delay(ms) => s.push_str(&format!("{{{ms}}}")),
            MacroStep::Raw(b) => {
                let hex: Vec<String> = b.iter().map(|x| format!("{x:02X}")).collect();
                s.push_str(&format!("{{#{}}}", hex.join(" ")));
            }
        }
        i += 1;
    }
    let _ = custom;
    s
}

/// Read the text form back (see the module docs).
pub fn from_text(text: &str, table: Table, custom: &[String]) -> Result<Vec<MacroStep>> {
    let mut steps = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let next = chars
                    .next()
                    .ok_or_else(|| anyhow!("'\\' at the end needs a character after it"))?;
                // Escaped or not, only what a keyboard can type.
                if !(' '..='~').contains(&next) {
                    bail!("'{next}' can't be typed by a macro (plain ASCII only)");
                }
                push(&mut steps, MacroStep::Text(next.to_string()));
            }
            '{' => {
                let mut inner = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(c) => inner.push(c),
                        None => bail!("'{{' without a closing '}}'"),
                    }
                }
                group(inner.trim(), table, custom, &mut steps)?;
            }
            c => {
                if !(' '..='~').contains(&c) {
                    bail!("'{c}' can't be typed by a macro (plain ASCII only)");
                }
                push(&mut steps, MacroStep::Text(c.to_string()));
            }
        }
    }
    Ok(steps)
}

fn group(inner: &str, table: Table, custom: &[String], steps: &mut Vec<MacroStep>) -> Result<()> {
    if inner.is_empty() {
        bail!("empty '{{}}'");
    }
    let key = |s: &str| -> Result<u16> {
        let k = table.parse(s, custom)?;
        if k == 0 || k > 0xFF {
            bail!("'{s}' can't be pressed in a macro (basic keys only)");
        }
        Ok(k)
    };
    if let Some(hex) = inner.strip_prefix('#') {
        let bytes = hex
            .split_whitespace()
            .map(|h| u8::from_str_radix(h, 16).map_err(|_| anyhow!("bad byte '{h}'")))
            .collect::<Result<Vec<u8>>>()?;
        if bytes.is_empty() || bytes.contains(&0) {
            bail!("'{{#…}}' needs non-zero bytes");
        }
        push(steps, MacroStep::Raw(bytes));
    } else if inner.bytes().all(|b| b.is_ascii_digit()) {
        let ms: u16 = inner
            .parse()
            .map_err(|_| anyhow!("a delay is 1–{MAX_DELAY} ms"))?;
        if ms == 0 || ms > MAX_DELAY {
            bail!("a delay is 1–{MAX_DELAY} ms");
        }
        steps.push(MacroStep::Delay(ms));
    } else if let Some(k) = inner.strip_prefix('+') {
        steps.push(MacroStep::Down(key(k)?));
    } else if let Some(k) = inner.strip_prefix('-') {
        steps.push(MacroStep::Up(key(k)?));
    } else {
        let keys = inner
            .split(',')
            .map(|k| key(k.trim()))
            .collect::<Result<Vec<u16>>>()?;
        if keys.len() == 1 {
            steps.push(MacroStep::Tap(keys[0]));
        } else {
            steps.extend(keys.iter().map(|k| MacroStep::Down(*k)));
            steps.extend(keys.iter().rev().map(|k| MacroStep::Up(*k)));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use MacroStep::*;

    const T: Table = Table::V11;

    #[test]
    fn escaped_characters_are_plain_ascii_too() {
        // Found by the Phase 9 property tests.
        assert!(from_text("\\¡", T, &[]).is_err());
        assert!(from_text("\\\n", T, &[]).is_err());
        assert_eq!(from_text("\\{", T, &[]).unwrap(), [Text("{".into())]);
    }

    #[test]
    fn protocol_11_bytes() {
        let m = vec![vec![
            Text("Hi".into()),
            Tap(0x28),
            Delay(250),
            Down(0xE0),
            Down(0x06),
            Up(0x06),
            Up(0xE0),
        ]];
        let b = encode(&m, 11).unwrap();
        assert_eq!(
            b,
            [
                b'H', b'i', 1, 1, 0x28, 1, 4, b'2', b'5', b'0', b'|', 1, 2, 0xE0, 1, 2, 6, 1, 3, 6,
                1, 3, 0xE0, 0
            ]
        );
        assert_eq!(decode(&b, 1, 11), m);
        assert_eq!(encoded_len(&m[0], 11).unwrap(), b.len());
    }

    #[test]
    fn old_protocol_bytes_have_no_prefix_and_no_delay() {
        let m = vec![vec![Tap(0x04), Text("x".into())], vec![]];
        let b = encode(&m, 10).unwrap();
        assert_eq!(b, [1, 4, b'x', 0, 0]);
        assert_eq!(decode(&b, 2, 10), m);
        assert!(encode(&[vec![Delay(5)]], 10).is_err());
    }

    #[test]
    fn decode_stops_after_count_and_pads_missing_macros() {
        let b = [b'a', 0, b'b', 0, b'c', 0, 0xFF, 0xFF];
        let d = decode(&b, 2, 11);
        assert_eq!(d, vec![vec![Text("a".into())], vec![Text("b".into())]]);
        // A buffer of zeros is that many empty macros.
        assert_eq!(decode(&[0; 4], 3, 11), vec![vec![], vec![], vec![]]);
        // Fewer terminators than macros: the rest are empty.
        assert_eq!(decode(b"z", 2, 11), vec![vec![Text("z".into())], vec![]]);
    }

    #[test]
    fn unknown_bytes_are_kept() {
        let b = [1, 5, 0x12, 0x14, 0x80, b'k', 0];
        let d = decode(&b, 1, 11);
        assert_eq!(
            d[0],
            vec![Raw(vec![1, 5, 0x12, 0x14, 0x80]), Text("k".into())]
        );
        assert_eq!(encode(&d, 11).unwrap(), b);
        let text = to_text(&d[0], T, &[]);
        assert_eq!(text, "{#01 05 12 14 80}k");
        assert_eq!(from_text(&text, T, &[]).unwrap(), d[0]);
    }

    #[test]
    fn text_form_round_trips() {
        for t in [
            "Hello{KC_ENT}",
            "{KC_LCTL,KC_C}{100}{KC_LCTL,KC_V}",
            "{+KC_LSFT}abc{-KC_LSFT}",
            "a\\{b\\\\c",
            "",
        ] {
            let steps = from_text(t, T, &[]).unwrap();
            assert_eq!(to_text(&steps, T, &[]), t);
        }
        assert_eq!(
            from_text("{kc_lctl, kc_c}", T, &[]).unwrap(),
            vec![Down(0xE0), Down(6), Up(6), Up(0xE0)]
        );
        assert_eq!(from_text("{esc}", T, &[]).unwrap(), vec![Tap(0x29)]);
    }

    #[test]
    fn bad_text_is_refused_with_a_reason() {
        for (t, why) in [
            ("{KC_A", "closing"),
            ("{}", "empty"),
            ("{MO(1)}", "basic keys"),
            ("{10000}", "1–9999"),
            ("{0}", "1–9999"),
            ("é", "ASCII"),
            ("{KC_NOPE}", "unknown"),
            ("\\", "end"),
        ] {
            let e = from_text(t, T, &[]).unwrap_err().to_string();
            assert!(e.contains(why), "{t}: {e}");
        }
    }
}
