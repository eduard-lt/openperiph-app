use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use super::*;
use crate::definition::tests::QK75;
use crate::protocol::{ALLOWED, MACRO_RESET, UNHANDLED};
use crate::store::tests::temp_store;
use openperiph_core::macros::MacroStep;
use openperiph_core::testing::{candidate, Exchange, ScriptedBackend, ScriptedHid};
use openperiph_core::HidTransport;

const VIA_PAGE: u16 = 0xFF60;
const VIA_USAGE: u16 = 0x61;

// ---------------------------------------------------------------------------
// Scripted exchanges (no definition)
// ---------------------------------------------------------------------------

fn discover_one(script: Vec<Exchange>) -> Vec<Box<dyn Device>> {
    let host = ScriptedBackend::new()
        .with_device("kb", ScriptedHid::new(script))
        .into_host(vec![candidate("kb", 0x320f, 0x5055, VIA_PAGE, VIA_USAGE)]);
    ViaModule::default().discover(&host).unwrap()
}

#[test]
fn v3_keyboard_with_rgb_matrix() {
    let mut devices = discover_one(vec![
        // discover: protocol version 12, then RGB matrix probe
        Exchange::new(&[0x00, 0x01], &[0x01, 0x00, 0x0c]),
        Exchange::new(&[0x00, 0x08, 0x03, 0x01], &[0x08, 0x03, 0x01, 0x80]),
        // get layers
        Exchange::new(&[0x00, 0x11], &[0x11, 0x04]),
        // get + set brightness (set is followed by save)
        Exchange::new(&[0x00, 0x08, 0x03, 0x01], &[0x08, 0x03, 0x01, 0x80]),
        Exchange::new(&[0x00, 0x07, 0x03, 0x01, 200], &[0x07, 0x03, 0x01, 200]),
        Exchange::new(&[0x00, 0x09, 0x03], &[0x09, 0x03]),
    ]);
    assert_eq!(devices.len(), 1);
    let kb = &mut devices[0];
    assert_eq!(kb.info().kind, DeviceKind::Keyboard);
    assert_eq!(kb.info().id, "via:320f:5055:0");

    let ids: Vec<_> = kb.settings().iter().map(|s| s.id).collect();
    assert_eq!(ids, ["protocol", "layers", "rgb_brightness"]);
    assert!(kb.definition().is_none(), "no store, no definition support");

    assert_eq!(kb.get("protocol").unwrap(), Value::Int(12));
    assert_eq!(kb.get("layers").unwrap(), Value::Int(4));
    assert_eq!(kb.get("rgb_brightness").unwrap(), Value::Int(128));
    kb.set("rgb_brightness", Value::Int(200)).unwrap();
}

#[test]
fn v3_keyboard_without_lighting() {
    let mut devices = discover_one(vec![
        Exchange::new(&[0x00, 0x01], &[0x01, 0x00, 0x0c]),
        Exchange::new(&[0x00, 0x08, 0x03, 0x01], &[UNHANDLED]),
        Exchange::new(&[0x00, 0x08, 0x02, 0x01], &[UNHANDLED]),
        Exchange::new(&[0x00, 0x08, 0x05, 0x01], &[UNHANDLED]),
        Exchange::new(&[0x00, 0x08, 0x01, 0x01], &[UNHANDLED]),
    ]);
    let kb = &mut devices[0];
    assert!(kb.settings().iter().all(|s| s.id != "rgb_brightness"));
    assert!(kb.set("rgb_brightness", Value::Int(10)).is_err());
    assert!(kb.set("layers", Value::Int(2)).is_err());
    assert!(kb.get(KEYMAP).is_err());
}

#[test]
fn v3_falls_back_to_rgblight_channel() {
    let mut devices = discover_one(vec![
        Exchange::new(&[0x00, 0x01], &[0x01, 0x00, 0x0c]),
        Exchange::new(&[0x00, 0x08, 0x03, 0x01], &[UNHANDLED]),
        Exchange::new(&[0x00, 0x08, 0x02, 0x01], &[0x08, 0x02, 0x01, 0x40]),
        Exchange::new(&[0x00, 0x07, 0x02, 0x01, 10], &[0x07, 0x02, 0x01, 10]),
        Exchange::new(&[0x00, 0x09, 0x02], &[0x09, 0x02]),
    ]);
    devices[0].set("rgb_brightness", Value::Int(10)).unwrap();
}

#[test]
fn protocol_11_probes_lighting_channels() {
    // The QwertyKey75 speaks protocol 11, which uses the channel commands.
    let devices = discover_one(vec![
        Exchange::new(&[0x00, 0x01], &[0x01, 0x00, 0x0b]),
        Exchange::new(&[0x00, 0x08, 0x03, 0x01], &[0x08, 0x03, 0x01, 0x05]),
    ]);
    assert!(devices[0]
        .settings()
        .iter()
        .any(|s| s.id == "rgb_brightness"));
}

#[test]
fn v2_keyboard_sends_no_lighting_requests() {
    let mut devices = discover_one(vec![Exchange::new(&[0x00, 0x01], &[0x01, 0x00, 0x0a])]);
    assert!(devices[0].set("rgb_brightness", Value::Int(10)).is_err());
    assert!(devices[0]
        .settings()
        .iter()
        .all(|s| s.id != "rgb_brightness"));
}

#[test]
fn silent_interface_is_not_a_via_keyboard() {
    let devices = discover_one(vec![Exchange::new(&[0x00, 0x01], &[])]);
    assert!(devices.is_empty());
}

#[test]
fn mismatched_reply_is_rejected() {
    let devices = discover_one(vec![Exchange::new(&[0x00, 0x01], &[0x42, 0x00, 0x0b])]);
    assert!(devices.is_empty());
}

#[test]
fn other_interfaces_are_not_visible() {
    let host = ScriptedBackend::new().into_host(vec![
        candidate("kbd", 0x320f, 0x5055, 0x0001, 0x0006),
        candidate("vendor", 0x320f, 0x5055, 0xFF1C, 0x92),
    ]);
    assert!(ViaModule::default().discover(&host).unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// A simulated VIA keyboard
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Fw {
    protocol: u16,
    layers: u8,
    rows: u8,
    cols: u8,
    keymap: Vec<u16>,
    macro_count: u8,
    macros: Vec<u8>,
    layout_options: Option<u32>,
    custom: HashMap<(u8, u8), Vec<u8>>,
    saves: Vec<u8>,
    /// Keys that ignore writes (layer, row, col).
    stuck_keys: HashSet<(u8, u8, u8)>,
    /// Macro writes are ignored.
    stuck_macros: bool,
    /// Writes go to a staging copy while the stored macros read as erased
    /// (`FF`), until the VIA app's "done" marker (`00` written to the last
    /// byte) commits them. What the QwertyKey75 did with plain chunk writes.
    staging: Option<Vec<u8>>,
    /// Custom values that ignore writes.
    stuck_custom: HashSet<(u8, u8)>,
    /// Every command id received.
    sent: Vec<u8>,
    key_writes: Vec<(u8, u8, u8, u16)>,
    macro_writes: usize,
}

impl Fw {
    fn qk75() -> Self {
        let (layers, rows, cols) = (4, 8, 16);
        let mut keymap = vec![0u16; layers * rows * cols];
        for (i, k) in keymap.iter_mut().enumerate() {
            *k = 0x04 + (i % 26) as u16; // letters
        }
        // Layer 1, key 0,0: MO(1) in protocol 11 numbering… and a vendor key.
        keymap[rows * cols] = 0x5221;
        keymap[rows * cols + 1] = 0x7F05;
        // A key the vendor already set to the bootloader key.
        keymap[rows * cols + 2] = 0x7C00;
        let mut custom = HashMap::new();
        for (v, d) in [
            (1u8, vec![5u8]),
            (2, vec![1]),
            (3, vec![2]),
            (4, vec![0, 255]),
        ] {
            custom.insert((3, v), d);
        }
        Fw {
            protocol: 11,
            layers: layers as u8,
            rows: rows as u8,
            cols: cols as u8,
            keymap,
            macro_count: 4,
            macros: vec![0; 64],
            layout_options: Some(0),
            custom,
            ..Default::default()
        }
    }

    fn index(&self, l: u8, r: u8, c: u8) -> usize {
        (l as usize * self.rows as usize + r as usize) * self.cols as usize + c as usize
    }

    fn reply(&mut self, cmd: &[u8]) -> Vec<u8> {
        let id = cmd[0];
        self.sent.push(id);
        let mut r = cmd.to_vec();
        r.resize(32, 0);
        match id {
            0x01 => {
                r[1..3].copy_from_slice(&self.protocol.to_be_bytes());
            }
            0x02 if cmd[1] == 0x02 => match self.layout_options {
                Some(v) => r[2..6].copy_from_slice(&v.to_be_bytes()),
                None => return vec![UNHANDLED],
            },
            // Like the QwertyKey75: a wrong answer to "get one key".
            0x04 => {
                r[..4].copy_from_slice(&[0x01, cmd[1], 0x09, cmd[3]]);
                r[4..].fill(0);
            }
            0x05 => {
                let code = u16::from_be_bytes([cmd[4], cmd[5]]);
                self.key_writes.push((cmd[1], cmd[2], cmd[3], code));
                if !self.stuck_keys.contains(&(cmd[1], cmd[2], cmd[3])) {
                    let i = self.index(cmd[1], cmd[2], cmd[3]);
                    self.keymap[i] = code;
                }
            }
            0x07 => match self.custom.get(&(cmd[1], cmd[2])) {
                Some(old) => {
                    let n = old.len();
                    if !self.stuck_custom.contains(&(cmd[1], cmd[2])) {
                        self.custom.insert((cmd[1], cmd[2]), cmd[3..3 + n].to_vec());
                    }
                }
                None => return vec![UNHANDLED],
            },
            0x08 => match self.custom.get(&(cmd[1], cmd[2])) {
                Some(v) => r[3..3 + v.len()].copy_from_slice(v),
                None => return vec![UNHANDLED],
            },
            0x09 => self.saves.push(cmd[1]),
            0x0C => r[1] = self.macro_count,
            0x0D => r[1..3].copy_from_slice(&(self.macros.len() as u16).to_be_bytes()),
            0x0E | 0x12 => {
                let off = u16::from_be_bytes([cmd[1], cmd[2]]) as usize;
                let n = cmd[3] as usize;
                let src: Vec<u8> = if id == 0x0E {
                    self.macros.clone()
                } else {
                    self.keymap.iter().flat_map(|k| k.to_be_bytes()).collect()
                };
                for i in 0..n {
                    r[4 + i] = src.get(off + i).copied().unwrap_or(0);
                }
            }
            0x0F => {
                self.macro_writes += 1;
                if !self.stuck_macros {
                    let off = u16::from_be_bytes([cmd[1], cmd[2]]) as usize;
                    let n = cmd[3] as usize;
                    let size = self.macros.len();
                    let staged = self.staging.get_or_insert_with(|| self.macros.clone());
                    staged[off..off + n].copy_from_slice(&cmd[4..4 + n]);
                    if (off, n, cmd[4]) == (size - 1, 1, 0) {
                        self.macros = self.staging.take().unwrap();
                    } else {
                        self.macros.fill(0xFF);
                    }
                }
            }
            0x10 => {
                if !self.stuck_macros {
                    self.staging = Some(vec![0; self.macros.len()]);
                    self.macros.fill(0xFF);
                }
            }
            0x11 => r[1] = self.layers,
            _ => return vec![UNHANDLED],
        }
        r
    }
}

struct FakeKeyboard {
    fw: Arc<Mutex<Fw>>,
    pending: Option<Vec<u8>>,
}

impl HidTransport for FakeKeyboard {
    fn write(&mut self, data: &[u8]) -> anyhow::Result<usize> {
        assert_eq!(data.len(), 33, "report id + 32 bytes");
        self.pending = Some(self.fw.lock().unwrap().reply(&data[1..]));
        Ok(data.len())
    }
    fn read_timeout(&mut self, buf: &mut [u8], _: i32) -> anyhow::Result<usize> {
        let r = self.pending.take().unwrap_or_default();
        buf[..r.len()].copy_from_slice(&r);
        Ok(r.len())
    }
    fn send_feature_report(&mut self, _: &[u8]) -> anyhow::Result<()> {
        unreachable!()
    }
    fn get_feature_report(&mut self, _: &mut [u8]) -> anyhow::Result<usize> {
        unreachable!()
    }
    fn get_input_report(&mut self, _: &mut [u8]) -> anyhow::Result<usize> {
        unreachable!()
    }
    fn get_report_descriptor(&mut self, _: &mut [u8]) -> anyhow::Result<usize> {
        unreachable!()
    }
}

struct Rig {
    fw: Arc<Mutex<Fw>>,
    store: Store,
    kb: Box<dyn Device>,
}

impl Rig {
    fn new(tag: &str, fw: Fw, definition: Option<&str>) -> Self {
        let store = temp_store(tag);
        if let Some(d) = definition {
            store
                .save_definition(0x320f, 0x5055, d, "file test.json")
                .unwrap();
        }
        let fw = Arc::new(Mutex::new(fw));
        let host = ScriptedBackend::new()
            .with_transport(
                "kb",
                Box::new(FakeKeyboard {
                    fw: fw.clone(),
                    pending: None,
                }),
            )
            .into_host(vec![candidate("kb", 0x320f, 0x5055, VIA_PAGE, VIA_USAGE)]);
        let mut devices = ViaModule::with_store(Some(store.clone()))
            .discover(&host)
            .unwrap();
        assert_eq!(devices.len(), 1);
        Rig {
            fw,
            store,
            kb: devices.remove(0),
        }
    }

    fn fw(&self) -> std::sync::MutexGuard<'_, Fw> {
        self.fw.lock().unwrap()
    }

    fn keymap(&mut self) -> Vec<Vec<u16>> {
        match self.kb.get(KEYMAP).unwrap() {
            Value::Keymap(k) => k,
            v => panic!("{v:?}"),
        }
    }

    fn spec(&self) -> KeymapSpec {
        match self
            .kb
            .settings()
            .into_iter()
            .find(|s| s.id == KEYMAP)
            .unwrap()
            .kind
        {
            SettingKind::Keymap(s) => s,
            k => panic!("{k:?}"),
        }
    }

    fn key_index(&self, row: u8, col: u8) -> usize {
        self.spec()
            .keys
            .iter()
            .position(|k| (k.row, k.col) == (row, col))
            .unwrap()
    }
}

impl Drop for Rig {
    /// Whatever a test did, only allowed commands reached the keyboard.
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        let sent = self.fw().sent.clone();
        for (i, &id) in sent.iter().enumerate() {
            if id == MACRO_RESET {
                // Only as the first step of saving macros.
                assert_eq!(
                    sent.get(i + 1),
                    Some(&0x0F),
                    "a macro reset that isn't part of a save"
                );
                continue;
            }
            assert!(ALLOWED.contains(&id), "sent forbidden command {id:#04x}");
        }
    }
}

#[test]
fn a_keyboard_with_a_definition_gets_keymap_macros_and_menus() {
    let mut rig = Rig::new("discover", Fw::qk75(), Some(QK75));
    let ids: Vec<_> = rig.kb.settings().iter().map(|s| s.id).collect();
    assert_eq!(
        ids,
        ["protocol", "layers", KEYMAP, MACROS, "ch3_1", "ch3_2", "ch3_3", "ch3_4"]
    );
    let st = rig.kb.definition().unwrap();
    assert_eq!(st.name.as_deref(), Some("Test75"));
    assert_eq!(st.source.as_deref(), Some("file test.json"));

    let spec = rig.spec();
    assert_eq!(spec.layers, 4);
    assert_eq!(spec.keys.len(), 9, "layout option 0 shown");
    match &spec.keycodes {
        KeycodeSet::Qmk {
            protocol,
            custom,
            macros,
            lighting,
        } => {
            assert_eq!(
                (*protocol, custom.len(), *macros, *lighting),
                (11, 2, 4, true)
            );
        }
        k => panic!("{k:?}"),
    }

    let map = rig.keymap();
    assert_eq!(map.len(), 4);
    let i = rig.key_index(0, 0);
    assert_eq!(map[1][i], 0x5221);
    assert_eq!(map[0][i], 0x04);

    // Lighting from the definition's menu.
    assert_eq!(rig.kb.get("ch3_1").unwrap(), Value::Int(5));
    assert_eq!(rig.kb.get("ch3_2").unwrap(), Value::Text("Wave".into()));
    assert_eq!(rig.kb.get("ch3_4").unwrap(), Value::Color([255, 0, 0]));

    let m = match rig.kb.get(MACROS).unwrap() {
        Value::Macros(m) => m,
        v => panic!("{v:?}"),
    };
    assert_eq!(m, vec![vec![]; 4]);
    assert!(rig.fw().key_writes.is_empty(), "reading writes nothing");
}

#[test]
fn layout_options_reported_by_the_keyboard_pick_the_keys() {
    let mut fw = Fw::qk75();
    fw.layout_options = Some(1); // 7u bottom row
    let rig = Rig::new("options", fw, Some(QK75));
    assert_eq!(rig.spec().keys.len(), 8);
}

#[test]
fn changing_a_key_writes_only_that_key_reads_it_back_and_backs_up_first() {
    let mut rig = Rig::new("onekey", Fw::qk75(), Some(QK75));
    let mut map = rig.keymap();
    let i = rig.key_index(1, 1);
    map[1][i] = 0x29; // Esc on layer 1
    rig.kb.set(KEYMAP, Value::Keymap(map.clone())).unwrap();
    assert_eq!(rig.fw().key_writes, [(1, 1, 1, 0x29)]);
    assert_eq!(rig.keymap(), map);

    let backups = rig.kb.backups().unwrap();
    let kinds: Vec<_> = backups.iter().map(|b| b.kind.as_str()).collect();
    assert_eq!(kinds, ["before-edit", "original"]);
    let original = rig
        .store
        .load_backup("via:320f:5055:0", "original")
        .unwrap();
    assert_eq!(
        original.keymap[1][16 + 1],
        0x04 + ((128 + 17) % 26) as u16,
        "taken before the change"
    );

    // A second change on the same connection: no new backup.
    map[1][i] = 0x2A;
    rig.kb.set(KEYMAP, Value::Keymap(map)).unwrap();
    assert_eq!(rig.kb.backups().unwrap().len(), 2);
    // Setting the same map again writes nothing.
    let same = rig.keymap();
    rig.kb.set(KEYMAP, Value::Keymap(same)).unwrap();
    assert_eq!(rig.fw().key_writes.len(), 2);
}

#[test]
fn keys_the_keyboard_doesnt_keep_are_put_back() {
    let mut fw = Fw::qk75();
    fw.stuck_keys.insert((0, 1, 1));
    let mut rig = Rig::new("stuck", fw, Some(QK75));
    let mut map = rig.keymap();
    let before = map.clone();
    let (a, b) = (rig.key_index(0, 0), rig.key_index(1, 1));
    map[0][a] = 0x29;
    map[0][b] = 0x29;
    let e = rig
        .kb
        .set(KEYMAP, Value::Keymap(map))
        .unwrap_err()
        .to_string();
    assert!(e.contains("didn't keep the change to key 1,1"), "{e}");
    // The first key changed, the stuck one was written twice (new, old).
    let writes = rig.fw().key_writes.clone();
    assert_eq!(writes[0], (0, 0, 0, 0x29));
    assert_eq!(&writes[1..], [(0, 1, 1, 0x29), (0, 1, 1, before[0][b])]);
    let now = rig.keymap();
    assert_eq!(now[0][a], 0x29);
    assert_eq!(now[0][b], before[0][b]);
}

#[test]
fn bootloader_keys_are_never_assigned_but_existing_ones_stay() {
    let mut rig = Rig::new("boot", Fw::qk75(), Some(QK75));
    let mut map = rig.keymap();
    let (a, b) = (rig.key_index(0, 0), rig.key_index(0, 2));
    assert_eq!(map[1][b], 0x7C00, "the vendor's own bootloader key");
    // Other changes with that key left alone are fine.
    map[1][a] = 0x29;
    rig.kb.set(KEYMAP, Value::Keymap(map.clone())).unwrap();
    // Assigning QK_BOOT anywhere is refused before anything is written.
    let n = rig.fw().key_writes.len();
    map[0][a] = 0x7C00;
    let e = rig
        .kb
        .set(KEYMAP, Value::Keymap(map))
        .unwrap_err()
        .to_string();
    assert!(e.contains("can't be assigned"), "{e}");
    assert_eq!(rig.fw().key_writes.len(), n);
}

#[test]
fn a_keymap_of_the_wrong_shape_is_refused() {
    let mut rig = Rig::new("shape", Fw::qk75(), Some(QK75));
    let mut map = rig.keymap();
    map.pop();
    assert!(rig.kb.set(KEYMAP, Value::Keymap(map)).is_err());
    let mut map = rig.keymap();
    map[0].push(4);
    assert!(rig.kb.set(KEYMAP, Value::Keymap(map)).is_err());
    assert!(rig.fw().key_writes.is_empty());
}

#[test]
fn macros_are_written_in_changed_chunks_and_read_back() {
    let mut rig = Rig::new("macros", Fw::qk75(), Some(QK75));
    let mut m = vec![vec![]; 4];
    m[1] = vec![MacroStep::Text("Hello".into()), MacroStep::Tap(0x28)];
    rig.kb.set(MACROS, Value::Macros(m.clone())).unwrap();
    assert_eq!(rig.kb.get(MACROS).unwrap(), Value::Macros(m.clone()));
    assert_eq!(
        rig.fw().macro_writes,
        3,
        "12 bytes: one chunk, between the in-progress and done markers"
    );
    assert!(rig.store.has_original("via:320f:5055:0"));

    // Too big for the 64-byte buffer.
    m[2] = vec![MacroStep::Text("x".repeat(60))];
    let e = rig
        .kb
        .set(MACROS, Value::Macros(m))
        .unwrap_err()
        .to_string();
    assert!(e.contains("room for 64"), "{e}");
    assert_eq!(rig.fw().macro_writes, 3);
}

#[test]
fn macros_the_keyboard_doesnt_keep_are_put_back() {
    let mut fw = Fw::qk75();
    fw.stuck_macros = true;
    let mut rig = Rig::new("macrostuck", fw, Some(QK75));
    let mut m = vec![vec![]; 4];
    m[0] = vec![MacroStep::Text("abc".into())];
    let e = rig
        .kb
        .set(MACROS, Value::Macros(m))
        .unwrap_err()
        .to_string();
    assert!(e.contains("didn't keep the macros"), "{e}");
}

#[test]
fn menu_values_are_read_back_before_they_are_saved() {
    let mut fw = Fw::qk75();
    fw.stuck_custom.insert((3, 1));
    let mut rig = Rig::new("menus", fw, Some(QK75));
    rig.kb.set("ch3_2", Value::Text("Breathe".into())).unwrap();
    assert_eq!(rig.fw().custom[&(3, 2)], [5]);
    assert_eq!(rig.fw().saves, [3]);
    rig.kb.set("ch3_4", Value::Color([0, 0, 255])).unwrap();
    assert_eq!(rig.fw().custom[&(3, 4)], [171, 255]);
    let e = rig.kb.set("ch3_1", Value::Int(9)).unwrap_err().to_string();
    assert!(e.contains("didn't keep brightness"), "{e}");
    assert_eq!(rig.fw().saves, [3, 3], "not saved");
}

#[test]
fn restoring_the_original_puts_keys_and_macros_back() {
    let mut rig = Rig::new("restore", Fw::qk75(), Some(QK75));
    let first = rig.keymap();
    let mut map = first.clone();
    let i = rig.key_index(2, 1);
    map[0][i] = 0x29;
    map[3][i] = 0x2A;
    rig.kb.set(KEYMAP, Value::Keymap(map)).unwrap();
    let mut m = vec![vec![]; 4];
    m[3] = vec![MacroStep::Text("zz".into())];
    rig.kb.set(MACROS, Value::Macros(m)).unwrap();

    let writes = rig.fw().key_writes.len();
    rig.kb.restore("original").unwrap();
    assert_eq!(
        rig.fw().key_writes.len(),
        writes + 2,
        "only the two changed keys"
    );
    assert_eq!(rig.keymap(), first);
    assert_eq!(rig.kb.get(MACROS).unwrap(), Value::Macros(vec![vec![]; 4]));
    // The restore itself was backed up first.
    assert_eq!(
        rig.kb
            .backups()
            .unwrap()
            .iter()
            .filter(|b| b.kind == "before-edit")
            .count(),
        2
    );
    assert!(rig.kb.restore("nope").is_err());
}

#[test]
fn a_backup_shows_its_keymap_as_get_gives_it() {
    let mut rig = Rig::new("peek", Fw::qk75(), Some(QK75));
    let first = rig.keymap();
    let mut map = first.clone();
    let i = rig.key_index(2, 1);
    map[0][i] = 0x29;
    rig.kb.set(KEYMAP, Value::Keymap(map.clone())).unwrap();
    // The original holds the keymap from before the change, in keys order.
    assert_eq!(
        rig.kb.backup_value("original", KEYMAP).unwrap(),
        Value::Keymap(first)
    );
    assert_eq!(rig.kb.get(KEYMAP).unwrap(), Value::Keymap(map));
    assert!(rig.kb.backup_value("original", MACROS).is_err());
    assert!(rig.kb.backup_value("nope", KEYMAP).is_err());
}

#[test]
fn a_backup_from_other_firmware_is_refused() {
    let mut rig = Rig::new("otherfw", Fw::qk75(), Some(QK75));
    rig.kb.backup().unwrap();
    let mut snap = rig
        .store
        .load_backup("via:320f:5055:0", "original")
        .unwrap();
    snap.layers = 2;
    snap.kind = "manual".into();
    snap.taken = 1;
    rig.store.save_backup(&snap).unwrap();
    let e = rig.kb.restore("manual-1").unwrap_err().to_string();
    assert!(e.contains("different"), "{e}");
    assert!(rig.fw().key_writes.is_empty());
}

#[test]
fn a_definition_for_another_keyboard_is_reported_not_used() {
    let store = temp_store("wrongdef");
    std::fs::create_dir_all(&store.keyboards).unwrap();
    std::fs::write(
        store.keyboards.join("320f-5055.json"),
        QK75.replace("0x5055", "0x1111"),
    )
    .unwrap();
    let fw = Arc::new(Mutex::new(Fw::qk75()));
    let host = ScriptedBackend::new()
        .with_transport("kb", Box::new(FakeKeyboard { fw, pending: None }))
        .into_host(vec![candidate("kb", 0x320f, 0x5055, VIA_PAGE, VIA_USAGE)]);
    let devices = ViaModule::with_store(Some(store)).discover(&host).unwrap();
    let st = devices[0].definition().unwrap();
    assert!(st.name.is_none());
    assert!(st.error.unwrap().contains("not this keyboard"));
    assert!(devices[0].settings().iter().all(|s| s.id != KEYMAP));
}

#[test]
fn without_a_definition_there_is_a_status_and_no_keymap() {
    let rig = Rig::new("nodef", Fw::qk75(), None);
    let st = rig.kb.definition().unwrap();
    assert_eq!((st.name, st.error), (None, None));
    // Protocol 11 without menus: the channel probe finds channel 3.
    let ids: Vec<_> = rig.kb.settings().iter().map(|s| s.id).collect();
    assert_eq!(ids, ["protocol", "layers", "rgb_brightness"]);
}

// ---------------------------------------------------------------------------
// The real keyboard (PLAN.md Phase 9): `openperiph capture 320f:5055` on the
// dev machine, replayed with a definition shaped like its own (QK75 has the
// same 8 × 16 matrix and channel-3 lighting menu).
// ---------------------------------------------------------------------------

const CAPTURE: &str = include_str!("../fixtures/qwertykey75.txt");

/// Discover from a fixture and read everything, as the capture did.
fn replay_capture(fixture: &str, tag: &str) -> HashMap<String, anyhow::Result<Value>> {
    let store = temp_store(tag);
    store
        .save_definition(0x320f, 0x5055, QK75, "file test.json")
        .unwrap();
    let host = ScriptedBackend::new()
        .with_device("kb", ScriptedHid::from_fixture(fixture).unwrap())
        .into_host(vec![candidate("kb", 0x320f, 0x5055, VIA_PAGE, VIA_USAGE)]);
    let mut devices = ViaModule::with_store(Some(store)).discover(&host).unwrap();
    assert_eq!(devices.len(), 1);
    let kb = &mut devices[0];
    assert_eq!(kb.battery().unwrap(), None);
    let mut values = HashMap::new();
    for s in kb.settings() {
        values.insert(s.id.to_owned(), kb.get(s.id));
    }
    // Dropping the scripted keyboard checks every recorded exchange was used.
    values
}

#[test]
fn qwertykey75_capture_replays() {
    let v = replay_capture(CAPTURE, "capture");
    let int = |id: &str| match v[id].as_ref().unwrap() {
        Value::Int(n) => *n,
        other => panic!("{id}: {other:?}"),
    };
    assert_eq!(int("protocol"), 11);
    assert_eq!(int("layers"), 4);
    let Ok(Value::Keymap(map)) = &v[KEYMAP] else {
        panic!("{:?}", v[KEYMAP].as_ref().err())
    };
    assert_eq!(map.len(), 4);
    // Top-left key (0,0) is Esc on layer 0.
    assert_eq!(map[0][0], 0x29);
    let Ok(Value::Macros(m)) = &v[MACROS] else {
        panic!("{:?}", v[MACROS].as_ref().err())
    };
    assert_eq!(m.len(), 16);
    // Lighting from the definition's menu, read over channel 3.
    let lighting: Vec<_> = v.keys().filter(|k| k.starts_with("ch3_")).collect();
    assert_eq!(lighting.len(), 4, "{lighting:?}");
    assert_eq!(int("ch3_1"), 9, "brightness at its top");
}

#[test]
fn the_capture_sends_only_reads() {
    use openperiph_core::capture::{parse_fixture, Entry};
    const READS: &[u8] = &[0x01, 0x02, 0x08, 0x0C, 0x0D, 0x0E, 0x11, 0x12];
    for e in parse_fixture(CAPTURE).unwrap() {
        if let Entry::Exchange(x) = e {
            let cmd = x.expect[1];
            assert!(READS.contains(&cmd), "{cmd:#04x}");
            assert!(ALLOWED.contains(&cmd));
            // Firmware quirk: `0x04` (get one key) answers junk, so keys
            // come from the keymap buffer and 0x04 is never sent.
            assert_ne!(cmd, 0x04);
        }
    }
}

/// The QwertyKey75 sometimes sends a stray report after answering (Phase 8):
/// the same capture with one after every reply still reads the same.
#[test]
fn stray_reports_in_the_capture_are_skipped() {
    let mut chatty = String::new();
    for line in CAPTURE.lines() {
        chatty.push_str(line);
        chatty.push('\n');
        if line.starts_with("W 00 12") {
            chatty.push_str("P 00 ff 01 ..32\n");
        }
    }
    let plain = replay_capture(CAPTURE, "plain");
    let noisy = replay_capture(&chatty, "chatty");
    assert_eq!(plain.len(), noisy.len());
    for (k, a) in &plain {
        assert_eq!(
            a.as_ref().ok(),
            noisy[k].as_ref().ok(),
            "{k} differs with stray reports"
        );
    }
}
