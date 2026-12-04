//! `openperiph definition | keymap | macro`: keyboard definitions, keymaps
//! and macros (PLAN.md Phase 8). Each works through the service when it
//! runs, or on the device in-process.

use anyhow::{anyhow, bail, Result};
use openperiph_core::keycodes::Table;
use openperiph_core::{
    macros, BackupInfo, DefinitionStatus, KeycodeSet, KeymapSpec, SettingKind, Value,
};

pub const DEFINITION_USAGE: &str = "usage: definition <dev> [show | load <file> | remove]";
pub const KEYMAP_USAGE: &str = "usage: keymap <dev> [show [layer] | set <layer> <row,col> <keycode> | backups | backup | restore <name>]";
pub const MACRO_USAGE: &str = "usage: macro <dev> [show | set <n> \"<text>\"]";

/// What these commands need from a device, wherever it runs.
pub trait Target {
    fn kinds(&mut self) -> Result<Vec<(String, SettingKind)>>;
    fn get(&mut self, id: &str) -> Result<Value>;
    fn set(&mut self, id: &str, v: Value) -> Result<()>;
    fn definition(&mut self) -> Result<Option<DefinitionStatus>>;
    fn load_definition(&mut self, json: String, source: String) -> Result<()>;
    fn remove_definition(&mut self) -> Result<()>;
    fn backups(&mut self) -> Result<Vec<BackupInfo>>;
    fn backup(&mut self) -> Result<BackupInfo>;
    fn restore(&mut self, name: &str) -> Result<()>;
}

/// A device in the running service.
pub struct Service<'a> {
    pub client: &'a openperiph_ipc::Client,
    pub id: String,
}

impl Service<'_> {
    fn summary(&self) -> Result<openperiph_ipc::DeviceSummary> {
        self.client
            .list_devices()?
            .0
            .into_iter()
            .find(|d| d.id == self.id)
            .ok_or_else(|| anyhow!("no device '{}'", self.id))
    }

    fn done(&self, request: openperiph_ipc::Request) -> Result<()> {
        match self.client.request(request)? {
            openperiph_ipc::Reply::Done => Ok(()),
            other => bail!("unexpected reply {other:?}"),
        }
    }

    fn list(&self, request: openperiph_ipc::Request) -> Result<Vec<BackupInfo>> {
        match self.client.request(request)? {
            openperiph_ipc::Reply::Backups { backups } => Ok(backups),
            other => bail!("unexpected reply {other:?}"),
        }
    }
}

impl Target for Service<'_> {
    fn kinds(&mut self) -> Result<Vec<(String, SettingKind)>> {
        Ok(self
            .client
            .get_settings(&self.id)?
            .into_iter()
            .map(|s| (s.setting.id, s.setting.kind))
            .collect())
    }
    fn get(&mut self, id: &str) -> Result<Value> {
        self.client.get(&self.id, id)
    }
    fn set(&mut self, id: &str, v: Value) -> Result<()> {
        self.client.set(&self.id, id, v)
    }
    fn definition(&mut self) -> Result<Option<DefinitionStatus>> {
        Ok(self.summary()?.definition)
    }
    fn load_definition(&mut self, json: String, source: String) -> Result<()> {
        self.done(openperiph_ipc::Request::SetDefinition {
            device: self.id.clone(),
            json,
            source,
        })
    }
    fn remove_definition(&mut self) -> Result<()> {
        self.done(openperiph_ipc::Request::RemoveDefinition {
            device: self.id.clone(),
        })
    }
    fn backups(&mut self) -> Result<Vec<BackupInfo>> {
        self.list(openperiph_ipc::Request::ListBackups {
            device: self.id.clone(),
        })
    }
    fn backup(&mut self) -> Result<BackupInfo> {
        self.list(openperiph_ipc::Request::Backup {
            device: self.id.clone(),
        })?
        .into_iter()
        .filter(|b| b.kind == "manual")
        .max_by_key(|b| (b.taken, b.name.len(), b.name.clone()))
        .ok_or_else(|| anyhow!("the backup wasn't listed"))
    }
    fn restore(&mut self, name: &str) -> Result<()> {
        self.done(openperiph_ipc::Request::RestoreBackup {
            device: self.id.clone(),
            name: name.into(),
        })
    }
}

/// A device opened in this process (no service running).
pub struct Local<'a> {
    pub device: &'a mut dyn openperiph_core::Device,
}

impl Local<'_> {
    fn store(&self) -> Result<(openperiph_builtin::via::Store, u16, u16)> {
        if self.device.definition().is_none() {
            bail!("this device doesn't use keyboard definitions");
        }
        let (vid, pid) = self
            .device
            .info()
            .usb_id
            .ok_or_else(|| anyhow!("this device has no USB id"))?;
        let store = openperiph_builtin::via_store(&openperiph_builtin::ModuleDirs::detect())
            .ok_or_else(|| anyhow!("no config folder for keyboard definitions"))?;
        Ok((store, vid, pid))
    }
}

impl Target for Local<'_> {
    fn kinds(&mut self) -> Result<Vec<(String, SettingKind)>> {
        Ok(self
            .device
            .settings()
            .into_iter()
            .map(|s| (s.id.to_owned(), s.kind))
            .collect())
    }
    fn get(&mut self, id: &str) -> Result<Value> {
        self.device.get(id)
    }
    fn set(&mut self, id: &str, v: Value) -> Result<()> {
        let desc = self
            .device
            .settings()
            .into_iter()
            .find(|s| s.id == id)
            .ok_or_else(|| anyhow!("unknown setting '{id}'"))?;
        let v = v.check_for(&desc.kind).map_err(|e| anyhow!(e))?;
        self.device.set(id, v)
    }
    fn definition(&mut self) -> Result<Option<DefinitionStatus>> {
        Ok(self.device.definition())
    }
    fn load_definition(&mut self, json: String, source: String) -> Result<()> {
        let (store, vid, pid) = self.store()?;
        store.save_definition(vid, pid, &json, &source)?;
        Ok(())
    }
    fn remove_definition(&mut self) -> Result<()> {
        let (store, vid, pid) = self.store()?;
        store.remove_definition(vid, pid)
    }
    fn backups(&mut self) -> Result<Vec<BackupInfo>> {
        self.device.backups()
    }
    fn backup(&mut self) -> Result<BackupInfo> {
        self.device.backup()
    }
    fn restore(&mut self, name: &str) -> Result<()> {
        self.device.restore(name)
    }
}

fn kind_of(t: &mut dyn Target, id: &str) -> Result<SettingKind> {
    t.kinds()?
        .into_iter()
        .find(|(i, _)| i == id)
        .map(|(_, k)| k)
        .ok_or_else(|| match id {
            "keymap" => anyhow!("no keymap: load the keyboard's VIA definition first (`definition <dev> load <file>`)"),
            _ => anyhow!("this keyboard has no {id}"),
        })
}

pub fn definition(t: &mut dyn Target, args: &[String]) -> Result<()> {
    match args {
        [] => {
            let s = t
                .definition()?
                .ok_or_else(|| anyhow!("this device doesn't use definitions"))?;
            match (&s.name, &s.error) {
                (Some(n), _) => {
                    println!("{n} ({})", s.source.as_deref().unwrap_or("source unknown"))
                }
                (None, Some(e)) => println!("The stored definition can't be used: {e}"),
                (None, None) => println!("No definition loaded."),
            }
        }
        [cmd] if cmd == "show" => return definition(t, &[]),
        [cmd, file] if cmd == "load" => {
            let json = std::fs::read_to_string(file).map_err(|e| anyhow!("reading {file}: {e}"))?;
            let name = std::path::Path::new(file)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file");
            t.load_definition(json, format!("file {name} {}", today()))?;
            println!("ok");
        }
        [cmd] if cmd == "remove" => {
            t.remove_definition()?;
            println!("ok");
        }
        _ => bail!(DEFINITION_USAGE),
    }
    Ok(())
}

/// `YYYY-MM-DD` in UTC.
pub fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (y, m, d) = civil(secs / 86400);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Days since 1970-01-01 → (year, month, day).
fn civil(days: u64) -> (i64, u32, u32) {
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

fn table_of(spec: &KeymapSpec) -> Result<(Table, Vec<String>)> {
    match &spec.keycodes {
        KeycodeSet::Qmk {
            protocol, custom, ..
        } => Ok((
            Table::for_protocol(*protocol)
                .ok_or_else(|| anyhow!("VIA protocol {protocol} is too old to edit"))?,
            custom.iter().map(|c| c.name.clone()).collect(),
        )),
        KeycodeSet::List(_) => bail!("this device's keys are not QMK keycodes"),
    }
}

pub fn keymap(t: &mut dyn Target, args: &[String]) -> Result<()> {
    let spec = match kind_of(t, "keymap")? {
        SettingKind::Keymap(s) => s,
        _ => bail!("not a keymap"),
    };
    let (table, custom) = table_of(&spec)?;
    let Value::Keymap(mut map) = t.get("keymap")? else {
        bail!("the device didn't return a keymap");
    };
    match args {
        [] | [_] if args.first().is_none_or(|a| a == "show") => {
            for (l, layer) in map.iter().enumerate() {
                println!("Layer {l}");
                print_layer(&spec, layer, table, &custom);
            }
        }
        [cmd, l] if cmd == "show" => {
            let l: usize = l.parse()?;
            let layer = map.get(l).ok_or_else(|| anyhow!("no layer {l}"))?;
            print_layer(&spec, layer, table, &custom);
        }
        [cmd, l, pos, code] if cmd == "set" => {
            let l: usize = l.parse()?;
            let (r, c) = pos
                .split_once(',')
                .ok_or_else(|| anyhow!("expected row,col"))?;
            let (r, c): (u8, u8) = (r.trim().parse()?, c.trim().parse()?);
            let k = spec
                .keys
                .iter()
                .position(|k| (k.row, k.col) == (r, c))
                .ok_or_else(|| anyhow!("no key {r},{c} in this layout"))?;
            let code = table.parse(code, &custom)?;
            *map.get_mut(l)
                .ok_or_else(|| anyhow!("no layer {l}"))?
                .get_mut(k)
                .expect("key") = code;
            t.set("keymap", Value::Keymap(map))?;
            println!("ok: layer {l}, key {r},{c} is now {}", table.format(code));
        }
        [cmd] if cmd == "backups" => {
            for b in t.backups()? {
                println!("{:<24} {:<12} {}", b.name, b.kind, b.taken);
            }
        }
        [cmd] if cmd == "backup" => println!("saved {}", t.backup()?.name),
        [cmd, name] if cmd == "restore" => {
            t.restore(name)?;
            println!("ok");
        }
        _ => bail!(KEYMAP_USAGE),
    }
    Ok(())
}

fn print_layer(spec: &KeymapSpec, codes: &[u16], table: Table, custom: &[String]) {
    let mut keys: Vec<(usize, &openperiph_core::KeySpec)> = spec.keys.iter().enumerate().collect();
    keys.sort_by(|a, b| {
        (a.1.y.round() as i32, a.1.x)
            .partial_cmp(&(b.1.y.round() as i32, b.1.x))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut row = None;
    let mut line = String::new();
    for (i, k) in keys {
        let y = k.y.round() as i32;
        if row != Some(y) {
            if !line.is_empty() {
                println!("  {line}");
            }
            line.clear();
            row = Some(y);
        }
        let label = table.label(codes[i], custom);
        line.push_str(&format!(
            "[{},{} {}] ",
            k.row,
            k.col,
            if label.is_empty() { "—" } else { &label }
        ));
    }
    if !line.is_empty() {
        println!("  {line}");
    }
}

pub fn macro_cmd(t: &mut dyn Target, args: &[String]) -> Result<()> {
    let spec = match kind_of(t, "macros")? {
        SettingKind::Macro(s) => s,
        _ => bail!("not macros"),
    };
    let table = Table::for_protocol(spec.protocol)
        .ok_or_else(|| anyhow!("VIA protocol {} is too old to edit", spec.protocol))?;
    let Value::Macros(mut m) = t.get("macros")? else {
        bail!("the device didn't return macros");
    };
    match args {
        [] => {
            let used = macros::encode(&m, spec.protocol).map_or(0, |b| b.len());
            println!("{used} of {} bytes used", spec.bytes);
            for (i, steps) in m.iter().enumerate() {
                println!("M{i:<3} {}", macros::to_text(steps, table, &[]));
            }
        }
        [cmd] if cmd == "show" => return macro_cmd(t, &[]),
        [cmd, n, text] if cmd == "set" => {
            let n: usize = n.trim_start_matches(['M', 'm']).parse()?;
            let slot = m.get_mut(n).ok_or_else(|| anyhow!("no macro {n}"))?;
            *slot = macros::from_text(text, table, &[])?;
            t.set("macros", Value::Macros(m))?;
            println!("ok");
        }
        _ => bail!(MACRO_USAGE),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_425), (2025, 12, 3));
        assert_eq!(civil(11_016), (2000, 2, 29));
    }
}
