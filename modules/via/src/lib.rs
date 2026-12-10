//! Built-in module: QMK keyboards with VIA support, over raw HID
//! (usage page 0xFF60, usage 0x61, 32-byte reports). Works for any vendor.
//!
//! With a keyboard definition (PLAN.md Phase 8; [`store`]) a keyboard also
//! gets its keymap and macros (setting kinds `Keymap` and `Macro`) and the
//! lighting menus of its definition. Every write is read back, and the
//! keymap and macros are backed up before OpenPeriph first changes them.
//! See [`protocol`] for the commands that are never sent.

use anyhow::{anyhow, bail, Result};
use openperiph_core::keycodes::Table;
use openperiph_core::{
    macros, BackupInfo, DefinitionStatus, Device, DeviceInfo, DeviceKind, HidFilter, HidHost,
    KeySpec, KeycodeSet, KeymapSpec, MacroSpec, Manifest, Module, SettingDescriptor, SettingKind,
    Value,
};

pub mod definition;
pub mod menus;
pub mod protocol;
pub mod store;

use definition::Definition;
use menus::MenuSetting;
use protocol::Link;
use store::Snapshot;
pub use store::Store;

// Protocol 11 and later: lighting goes through "custom value" channels.
const PROTOCOL_CHANNELS: u16 = 11;
const CHANNEL_QMK_BACKLIGHT: u8 = 1;
const CHANNEL_QMK_RGBLIGHT: u8 = 2;
const CHANNEL_QMK_RGB_MATRIX: u8 = 3;
const CHANNEL_QMK_LED_MATRIX: u8 = 5;
const VALUE_BRIGHTNESS: u8 = 1;

/// Setting ids of the keymap and macros.
pub const KEYMAP: &str = "keymap";
pub const MACROS: &str = "macros";

/// How a keyboard without definition menus addresses its lighting
/// brightness, if it has any.
///
/// Protocol < 11 (VIA v2) has no reliable way to detect lighting: firmware
/// often echoes unknown lighting ids instead of answering 0xFF. Those
/// boards get no lighting.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Lighting {
    None,
    /// `[cmd, channel, VALUE_BRIGHTNESS, value]`
    Channel(u8),
}

pub struct ViaModule {
    manifest: Manifest,
    store: Option<Store>,
}

impl Default for ViaModule {
    /// Without a store: no definitions, so no keymap or menus.
    fn default() -> Self {
        Self::with_store(None)
    }
}

impl ViaModule {
    pub fn with_store(store: Option<Store>) -> Self {
        Self {
            manifest: Manifest {
                id: "via",
                name: "VIA keyboards",
                description: "QMK keyboards with VIA enabled, any brand",
                hid: vec![HidFilter {
                    usage_page: Some(0xFF60),
                    usage: Some(0x61),
                    ..Default::default()
                }],
                ddc: false,
            },
            store,
        }
    }
}

impl Module for ViaModule {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn discover(&self, host: &HidHost) -> Result<Vec<Box<dyn Device>>> {
        let mut out: Vec<Box<dyn Device>> = Vec::new();
        for c in host.candidates_for(&self.manifest) {
            let Ok(hid) = host.open_for(&self.manifest, c) else {
                continue;
            };
            let mut link = Link::new(hid);
            // Not a VIA device if it doesn't answer the version query.
            let Ok(protocol) = link.protocol() else {
                continue;
            };
            let id = format!(
                "via:{:04x}:{:04x}:{}",
                c.vendor_id,
                c.product_id,
                c.serial.as_deref().unwrap_or("0")
            );
            let mut kb = ViaKeyboard {
                info: DeviceInfo {
                    id,
                    name: c.product.clone().unwrap_or_else(|| "VIA keyboard".into()),
                    manufacturer: c.manufacturer.clone(),
                    kind: DeviceKind::Keyboard,
                    module: "via",
                    usb_id: Some((c.vendor_id, c.product_id)),
                },
                link,
                protocol,
                lighting: Lighting::None,
                store: self.store.clone(),
                def: None,
                def_status: None,
                menus: Vec::new(),
                keymap: None,
                macros: None,
                backed_up: false,
            };
            if let Some(store) = &self.store {
                kb.def_status = Some(DefinitionStatus {
                    name: None,
                    source: None,
                    error: None,
                });
                match store.load_definition(c.vendor_id, c.product_id) {
                    Ok(Some((def, source))) => {
                        if let Err(e) = kb.use_definition(def, source) {
                            kb.def_failed(e);
                        }
                    }
                    Ok(None) => {}
                    Err(e) => kb.def_failed(e),
                }
            }
            if kb.menus.is_empty() {
                kb.lighting = kb.probe_lighting();
            }
            out.push(Box::new(kb));
        }
        Ok(out)
    }
}

/// The keyboard's keymap, as its definition lays it out.
struct Keymap {
    table: Table,
    layers: u8,
    rows: u8,
    cols: u8,
    /// Visible keys (one per matrix position), in [`Value::Keymap`] order.
    keys: Vec<KeySpec>,
    /// Last keymap read or written, per layer, in `keys` order.
    cache: Option<Vec<Vec<u16>>>,
}

struct Macros {
    count: u8,
    size: u16,
}

struct ViaKeyboard {
    info: DeviceInfo,
    link: Link,
    protocol: u16,
    lighting: Lighting,
    store: Option<Store>,
    def: Option<Definition>,
    def_status: Option<DefinitionStatus>,
    menus: Vec<MenuSetting>,
    keymap: Option<Keymap>,
    macros: Option<Macros>,
    /// A "before-edit" backup was taken on this connection.
    backed_up: bool,
}

impl ViaKeyboard {
    fn def_failed(&mut self, e: anyhow::Error) {
        if let Some(s) = &mut self.def_status {
            s.error = Some(format!("{e:#}"));
        }
    }

    /// Set up the keymap, macros and menus a definition describes.
    fn use_definition(&mut self, def: Definition, source: Option<String>) -> Result<()> {
        let owner = format!("via:{:04x}:{:04x}", def.vendor_id, def.product_id);
        if self.protocol >= PROTOCOL_CHANNELS {
            self.menus = menus::settings(&def.menus, &owner)?;
        }
        if let Some(table) = Table::for_protocol(self.protocol) {
            let layers = self.link.layer_count()?;
            let choices = match self.link.layout_options()? {
                Some(packed) => def.decode_options(packed),
                None => vec![0; def.options.len()],
            };
            let mut keys = def.visible_keys(&choices);
            // One entry per matrix position.
            let mut seen = std::collections::HashSet::new();
            keys.retain(|k| seen.insert((k.row, k.col)));
            self.keymap = Some(Keymap {
                table,
                layers,
                rows: def.rows,
                cols: def.cols,
                keys,
                cache: None,
            });
            if let Some(count) = self.link.macro_count()?.filter(|c| *c > 0) {
                let size = self.link.macro_buffer_size()?;
                if size > 0 {
                    self.macros = Some(Macros { count, size });
                }
            }
        }
        self.def_status = Some(DefinitionStatus {
            name: Some(def.name.clone()),
            source,
            error: None,
        });
        self.def = Some(def);
        Ok(())
    }

    /// Find the first lighting system the firmware answers for.
    fn probe_lighting(&mut self) -> Lighting {
        if self.protocol < PROTOCOL_CHANNELS {
            return Lighting::None;
        }
        for ch in [
            CHANNEL_QMK_RGB_MATRIX,
            CHANNEL_QMK_RGBLIGHT,
            CHANNEL_QMK_LED_MATRIX,
            CHANNEL_QMK_BACKLIGHT,
        ] {
            if matches!(self.read_brightness(Lighting::Channel(ch)), Ok(Some(_))) {
                return Lighting::Channel(ch);
            }
        }
        Lighting::None
    }

    /// `Ok(None)` if the firmware does not support this lighting system.
    fn read_brightness(&mut self, l: Lighting) -> Result<Option<u8>> {
        match l {
            Lighting::None => Ok(None),
            Lighting::Channel(ch) => Ok(self
                .link
                .custom_get(&[ch, VALUE_BRIGHTNESS], 1)?
                .map(|v| v[0])),
        }
    }

    fn write_brightness(&mut self, v: u8) -> Result<()> {
        match self.lighting {
            Lighting::None => bail!("keyboard has no lighting"),
            Lighting::Channel(ch) => {
                self.link.custom_set(&[ch, VALUE_BRIGHTNESS], &[v])?;
                self.link.custom_save(ch)?;
            }
        }
        Ok(())
    }

    fn keymap_spec(&self, km: &Keymap) -> KeymapSpec {
        let def = self.def.as_ref();
        KeymapSpec {
            layers: km.layers,
            keys: km.keys.clone(),
            keycodes: KeycodeSet::Qmk {
                protocol: self.protocol,
                custom: def.map(|d| d.custom_keycodes.clone()).unwrap_or_default(),
                macros: self.macros.as_ref().map_or(0, |m| m.count),
                lighting: def.is_some_and(|d| d.lighting_keycodes),
            },
        }
    }

    // --- keymap -----------------------------------------------------------

    /// Every matrix position of every layer, as the keyboard stores it.
    fn read_matrix(&mut self) -> Result<Vec<Vec<u16>>> {
        let km = self.keymap.as_ref().ok_or_else(no_keymap)?;
        let (layers, per_layer) = (km.layers as usize, km.rows as usize * km.cols as usize);
        let bytes = self.link.keymap_buffer(layers * per_layer * 2)?;
        Ok(bytes
            .chunks(per_layer * 2)
            .map(|l| {
                l.chunks(2)
                    .map(|k| u16::from_be_bytes([k[0], k[1]]))
                    .collect()
            })
            .collect())
    }

    /// The keymap in [`Value::Keymap`] order, read from the keyboard.
    fn read_keymap(&mut self) -> Result<Vec<Vec<u16>>> {
        let matrix = self.read_matrix()?;
        let km = self.keymap.as_mut().ok_or_else(no_keymap)?;
        let cols = km.cols as usize;
        let map: Vec<Vec<u16>> = matrix
            .iter()
            .map(|layer| {
                km.keys
                    .iter()
                    .map(|k| layer[k.row as usize * cols + k.col as usize])
                    .collect()
            })
            .collect();
        km.cache = Some(map.clone());
        Ok(map)
    }

    /// Write one key and read it back. On a mismatch the old code is put
    /// back and the error says what happened.
    fn write_key(&mut self, layer: u8, row: u8, col: u8, code: u16, old: u16) -> Result<()> {
        let km = self.keymap.as_ref().ok_or_else(no_keymap)?;
        let def = self.def.as_ref().ok_or_else(no_keymap)?;
        if layer >= km.layers || row >= km.rows || col >= km.cols || !def.has_key(row, col) {
            bail!("key {row},{col} on layer {layer} isn't on this keyboard");
        }
        if km.table.is_forbidden(code) {
            bail!(
                "{} can't be assigned from OpenPeriph (it resets the keyboard or starts its bootloader)",
                km.table.format(code)
            );
        }
        self.link.set_key(layer, row, col, code)?;
        let index =
            (layer as usize * km.rows as usize + row as usize) * km.cols as usize + col as usize;
        let got = match self.link.keymap_key(index) {
            Ok(got) => got,
            Err(e) => {
                // Can't tell what the key is now: put the old one back.
                let _ = self.link.set_key(layer, row, col, old);
                return Err(e.context(format!(
                    "couldn't check the change to key {row},{col} on layer {layer}, so the old key was written back"
                )));
            }
        };
        if got != code {
            let _ = self.link.set_key(layer, row, col, old);
            let _ = self.link.keymap_key(index);
            bail!(
                "the keyboard didn't keep the change to key {row},{col} on layer {layer} (it reports {got:#06x}); the old key was put back"
            );
        }
        Ok(())
    }

    fn set_keymap(&mut self, new: Vec<Vec<u16>>) -> Result<()> {
        let current = match self.keymap.as_ref().and_then(|k| k.cache.clone()) {
            Some(c) => c,
            None => self.read_keymap()?,
        };
        let km = self.keymap.as_ref().ok_or_else(no_keymap)?;
        let mut changes = Vec::new();
        for (l, layer) in new.iter().enumerate() {
            for (k, code) in layer.iter().enumerate() {
                let old = current[l][k];
                if old != *code {
                    if km.table.is_forbidden(*code) {
                        bail!(
                            "{} can't be assigned from OpenPeriph (it resets the keyboard or starts its bootloader)",
                            km.table.format(*code)
                        );
                    }
                    let key = &km.keys[k];
                    changes.push((l as u8, k, key.row, key.col, *code, old));
                }
            }
        }
        if changes.is_empty() {
            return Ok(());
        }
        self.ensure_backups()?;
        for (layer, k, row, col, code, old) in changes {
            if let Err(e) = self.write_key(layer, row, col, code, old) {
                // Show what the keyboard really holds now.
                if let Some(km) = self.keymap.as_mut() {
                    km.cache = None;
                }
                let _ = self.read_keymap();
                return Err(e);
            }
            if let Some(c) = self.keymap.as_mut().and_then(|k| k.cache.as_mut()) {
                c[layer as usize][k] = code;
            }
        }
        Ok(())
    }

    // --- macros -----------------------------------------------------------

    fn read_macros(&mut self) -> Result<Vec<Vec<macros::MacroStep>>> {
        let m = self
            .macros
            .as_ref()
            .ok_or_else(|| anyhow!("this keyboard has no macros"))?;
        let (count, size) = (m.count, m.size);
        let buf = self.link.macro_buffer(size as usize)?;
        Ok(macros::decode(&buf, count as usize, self.protocol))
    }

    /// Replace the macro buffer with `new` (then zeros), with the VIA app's
    /// save sequence ([`protocol::Link::write_macros`]), and read it all
    /// back. If it doesn't read back right, the old bytes are written back
    /// the same way.
    fn write_macro_bytes(&mut self, new: &[u8]) -> Result<()> {
        let size = self
            .macros
            .as_ref()
            .ok_or_else(|| anyhow!("this keyboard has no macros"))?
            .size as usize;
        if new.len() > size {
            bail!(
                "the macros take {} bytes; the keyboard has room for {size}",
                new.len()
            );
        }
        let holds_new =
            |buf: &[u8]| buf[..new.len()] == *new && buf[new.len()..].iter().all(|&b| b == 0);
        let old = self.link.macro_buffer(size)?;
        if holds_new(&old) {
            return Ok(());
        }
        self.ensure_backups()?;
        let written = self.link.write_macros(size, new);
        let back = self.link.macro_buffer(size);
        let why = match (&written, &back) {
            (Ok(()), Ok(b)) if holds_new(b) => return Ok(()),
            (Err(e), _) | (_, Err(e)) => format!(" ({e:#})"),
            _ => String::new(),
        };
        let _ = self.link.write_macros(size, &old);
        bail!("the keyboard didn't keep the macros; the old ones were put back{why}")
    }

    // --- backups ----------------------------------------------------------

    fn snapshot(&mut self, kind: &str) -> Result<Snapshot> {
        let keymap = self.read_matrix()?;
        let km = self.keymap.as_ref().ok_or_else(no_keymap)?;
        let (layers, rows, cols) = (km.layers, km.rows, km.cols);
        let mut snap = Snapshot {
            format: 1,
            device: self.info.id.clone(),
            kind: kind.to_owned(),
            taken: store::now_secs(),
            protocol: self.protocol,
            layers,
            rows,
            cols,
            keymap,
            macro_count: 0,
            macros: String::new(),
            layout_options: self.link.layout_options()?,
        };
        if let Some(m) = &self.macros {
            let (count, size) = (m.count, m.size);
            snap.macro_count = count;
            let bytes = self.link.macro_buffer(size as usize)?;
            snap.set_macro_bytes(&bytes);
        }
        Ok(snap)
    }

    /// Before the first change on this connection: keep the original (once
    /// per keyboard, ever) and a "before-edit" copy. Nothing is written to
    /// the keyboard if this fails.
    fn ensure_backups(&mut self) -> Result<()> {
        if self.backed_up {
            return Ok(());
        }
        let store = self.store.clone().ok_or_else(|| {
            anyhow!("there is no backup folder, so OpenPeriph won't change the keymap")
        })?;
        let mut snap = self.snapshot("before-edit")?;
        if !store.has_original(&self.info.id) {
            snap.kind = "original".into();
            store.save_backup(&snap)?;
            snap.kind = "before-edit".into();
        }
        store.save_backup(&snap)?;
        self.backed_up = true;
        Ok(())
    }

    fn restore_snapshot(&mut self, snap: &Snapshot) -> Result<()> {
        let km = self.keymap.as_ref().ok_or_else(no_keymap)?;
        if (snap.protocol, snap.layers, snap.rows, snap.cols)
            != (self.protocol, km.layers, km.rows, km.cols)
            || snap.keymap.len() != snap.layers as usize
            || snap
                .keymap
                .iter()
                .any(|l| l.len() != snap.rows as usize * snap.cols as usize)
        {
            bail!("this backup was made with a different keymap layout or firmware");
        }
        // Always back up first, so a restore can itself be undone.
        self.backed_up = false;
        self.ensure_backups()?;
        let current = self.read_matrix()?;
        let cols = snap.cols as usize;
        let def = self.def.as_ref().ok_or_else(no_keymap)?;
        let mut writes = Vec::new();
        for (l, layer) in snap.keymap.iter().enumerate() {
            for (i, code) in layer.iter().enumerate() {
                let (row, col) = ((i / cols) as u8, (i % cols) as u8);
                if current[l][i] != *code && def.has_key(row, col) {
                    writes.push((l as u8, row, col, *code, current[l][i]));
                }
            }
        }
        for (layer, row, col, code, old) in writes {
            self.write_key(layer, row, col, code, old)?;
        }
        if let Some(km) = self.keymap.as_mut() {
            km.cache = None;
        }
        if let (Some(m), true) = (&self.macros, snap.macro_count > 0) {
            if snap.macro_count != m.count {
                bail!("the keymap was restored, but this backup has a different number of macros");
            }
            let bytes = snap.macro_bytes()?;
            let n = bytes.len().min(m.size as usize);
            self.write_macro_bytes(&bytes[..n])?;
        }
        Ok(())
    }
}

fn no_keymap() -> anyhow::Error {
    anyhow!("this keyboard needs its VIA definition before its keys can be read")
}

impl Device for ViaKeyboard {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn settings(&self) -> Vec<SettingDescriptor> {
        let mut s = vec![
            SettingDescriptor::new("protocol", "VIA protocol", SettingKind::Info)
                .section("Keyboard"),
            SettingDescriptor::new("layers", "Keymap layers", SettingKind::Info)
                .section("Keyboard"),
        ];
        if let Some(km) = &self.keymap {
            s.push(
                SettingDescriptor::new(KEYMAP, "Keymap", SettingKind::Keymap(self.keymap_spec(km)))
                    .section("Keys")
                    .icon("keyboard"),
            );
        }
        if let Some(m) = &self.macros {
            s.push(
                SettingDescriptor::new(
                    MACROS,
                    "Macros",
                    SettingKind::Macro(MacroSpec {
                        count: m.count,
                        bytes: m.size,
                        protocol: self.protocol,
                    }),
                )
                .section("Keys"),
            );
        }
        s.extend(self.menus.iter().map(|m| m.descriptor.clone()));
        if self.lighting != Lighting::None {
            s.push(
                SettingDescriptor::new(
                    "rgb_brightness",
                    "Brightness",
                    SettingKind::Range {
                        min: 0,
                        max: 255,
                        step: 1,
                    },
                )
                .section("Lighting")
                .icon("sun")
                .live(),
            );
        }
        s
    }

    fn get(&mut self, id: &str) -> Result<Value> {
        if let Some(m) = self.menus.iter().find(|m| m.id == id).cloned() {
            let data = self
                .link
                .custom_get(&m.item.address, m.item.control.width())?
                .ok_or_else(|| anyhow!("the keyboard doesn't answer for {}", m.item.label))?;
            return m.decode(&data);
        }
        Ok(match id {
            "protocol" => Value::Int(self.protocol as i64),
            "layers" => Value::Int(self.link.layer_count()? as i64),
            KEYMAP => Value::Keymap(self.read_keymap()?),
            MACROS => Value::Macros(self.read_macros()?),
            "rgb_brightness" if self.lighting != Lighting::None => {
                match self.read_brightness(self.lighting)? {
                    Some(v) => Value::Int(v as i64),
                    None => bail!("keyboard stopped answering lighting requests"),
                }
            }
            _ => bail!("unknown setting '{id}'"),
        })
    }

    fn set(&mut self, id: &str, value: Value) -> Result<()> {
        if let Some(m) = self.menus.iter().find(|m| m.id == id).cloned() {
            let data = m.encode(&value)?;
            let addr = &m.item.address;
            self.link.custom_set(addr, &data)?;
            let back = self.link.custom_get(addr, data.len())?;
            if back.as_deref() != Some(&data[..]) {
                bail!(
                    "the keyboard didn't keep {}; it wasn't saved",
                    m.item.label.to_lowercase()
                );
            }
            return self.link.custom_save(addr[0]);
        }
        match (id, value) {
            (KEYMAP, Value::Keymap(map)) => {
                let spec = match &self.keymap {
                    Some(km) => self.keymap_spec(km),
                    None => return Err(no_keymap()),
                };
                let map = match Value::Keymap(map).check_for(&SettingKind::Keymap(spec))? {
                    Value::Keymap(m) => m,
                    _ => unreachable!(),
                };
                self.set_keymap(map)
            }
            (MACROS, Value::Macros(m)) => {
                let spec = match &self.macros {
                    Some(x) => MacroSpec {
                        count: x.count,
                        bytes: x.size,
                        protocol: self.protocol,
                    },
                    None => bail!("this keyboard has no macros"),
                };
                let m = match Value::Macros(m).check_for(&SettingKind::Macro(spec))? {
                    Value::Macros(m) => m,
                    _ => unreachable!(),
                };
                let bytes = macros::encode(&m, self.protocol)?;
                self.write_macro_bytes(&bytes)
            }
            ("rgb_brightness", Value::Int(v)) if self.lighting != Lighting::None => {
                self.write_brightness(v.clamp(0, 255) as u8)
            }
            (id, _) => bail!("setting '{id}' is not writable"),
        }
    }

    fn definition(&self) -> Option<DefinitionStatus> {
        self.def_status.clone()
    }

    fn backups(&self) -> Result<Vec<BackupInfo>> {
        match &self.store {
            Some(s) => s.list(&self.info.id),
            None => Ok(Vec::new()),
        }
    }

    fn backup(&mut self) -> Result<BackupInfo> {
        let store = self
            .store
            .clone()
            .ok_or_else(|| anyhow!("there is no backup folder"))?;
        let mut snap = self.snapshot("manual")?;
        if !store.has_original(&self.info.id) {
            snap.kind = "original".into();
            store.save_backup(&snap)?;
            snap.kind = "manual".into();
        }
        store.save_backup(&snap)
    }

    fn restore(&mut self, name: &str) -> Result<()> {
        let store = self
            .store
            .clone()
            .ok_or_else(|| anyhow!("there is no backup folder"))?;
        let snap = store.load_backup(&self.info.id, name)?;
        self.restore_snapshot(&snap)
    }

    fn backup_value(&mut self, name: &str, id: &str) -> Result<Value> {
        if id != KEYMAP {
            bail!("a backup's '{id}' can't be shown, only its keymap");
        }
        let store = self
            .store
            .clone()
            .ok_or_else(|| anyhow!("there is no backup folder"))?;
        let snap = store.load_backup(&self.info.id, name)?;
        let km = self.keymap.as_ref().ok_or_else(no_keymap)?;
        let cells = snap.rows as usize * snap.cols as usize;
        if (snap.protocol, snap.layers, snap.rows, snap.cols)
            != (self.protocol, km.layers, km.rows, km.cols)
            || snap.keymap.len() != snap.layers as usize
            || snap.keymap.iter().any(|l| l.len() != cells)
        {
            bail!("this backup was made with a different keymap layout or firmware");
        }
        // Matrix order → the keys' order, as `get` gives it.
        let cols = snap.cols as usize;
        Ok(Value::Keymap(
            snap.keymap
                .iter()
                .map(|layer| {
                    km.keys
                        .iter()
                        .map(|k| layer[k.row as usize * cols + k.col as usize])
                        .collect()
                })
                .collect(),
        ))
    }
}

#[cfg(test)]
mod fuzz;
#[cfg(test)]
mod tests;
