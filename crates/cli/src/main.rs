//! `openperiph` CLI. In M0 it runs discovery in-process; later it talks to the daemon.
//!
//!   openperiph                      list devices and their settings
//!   openperiph scan                 list every HID interface + suggested modules
//!   openperiph get <dev> <setting>  dev = index from `list` or device id
//!   openperiph set <dev> <setting> <value>

use std::collections::BTreeMap;

use anyhow::{anyhow, bail, Result};
use openperiph_core::{suggest_module_for_vendor, Device, HidHost, Module, Value};

// Entries depend on cargo features, so the vec can't be built with `vec![]`.
#[allow(unused_mut, clippy::vec_init_then_push)]
fn builtin_modules() -> Vec<Box<dyn Module>> {
    let mut v: Vec<Box<dyn Module>> = Vec::new();
    #[cfg(feature = "via")]
    v.push(Box::new(openperiph_module_via::ViaModule::default()));
    #[cfg(feature = "ddc")]
    v.push(Box::new(openperiph_module_ddc::DdcModule::default()));
    v
}

fn discover(host: &HidHost, modules: &[Box<dyn Module>]) -> Vec<Box<dyn Device>> {
    let mut devices = Vec::new();
    for m in modules {
        match m.discover(host) {
            Ok(d) => devices.extend(d),
            Err(e) => eprintln!("module '{}' failed: {e:#}", m.manifest().id),
        }
    }
    devices
}

fn find<'a>(devices: &'a mut [Box<dyn Device>], key: &str) -> Result<&'a mut Box<dyn Device>> {
    if let Ok(i) = key.parse::<usize>() {
        return devices.get_mut(i).ok_or_else(|| anyhow!("no device #{i}"));
    }
    devices
        .iter_mut()
        .find(|d| d.info().id == key)
        .ok_or_else(|| anyhow!("no device '{key}'"))
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let host = HidHost::new()?;
    let modules = builtin_modules();

    match args.first().map(String::as_str) {
        None | Some("list") => {
            let mut devices = discover(&host, &modules);
            if devices.is_empty() {
                println!("No supported devices found. Try `openperiph scan`.");
            }
            for (i, d) in devices.iter_mut().enumerate() {
                let info = d.info().clone();
                println!("#{i} {} [{:?}] ({})", info.name, info.kind, info.id);
                if let Ok(Some(b)) = d.battery() {
                    println!(
                        "    battery: {}%{}",
                        b.percent,
                        if b.charging { " (charging)" } else { "" }
                    );
                }
                for s in d.settings() {
                    let v = d
                        .get(s.id)
                        .map(|v| v.to_string())
                        .unwrap_or_else(|e| format!("<{e}>"));
                    println!("    {:<16} {:<8} {:?}", s.id, v, s.kind);
                }
            }
        }
        Some("scan") => {
            // Group interfaces by VID:PID so module authors see one line per product.
            let mut by_product: BTreeMap<(u16, u16), (String, Vec<String>)> = BTreeMap::new();
            for c in host.candidates() {
                let e = by_product
                    .entry((c.vendor_id, c.product_id))
                    .or_insert_with(|| {
                        let name = format!(
                            "{} {}",
                            c.manufacturer.as_deref().unwrap_or("?"),
                            c.product.as_deref().unwrap_or("?")
                        );
                        (name, vec![])
                    });
                e.1.push(format!(
                    "if{} {:04x}/{:04x}",
                    c.interface_number, c.usage_page, c.usage
                ));
            }
            let installed: Vec<&str> = modules.iter().map(|m| m.manifest().id).collect();
            for ((vid, pid), (name, ifaces)) in by_product {
                let hint = match suggest_module_for_vendor(vid) {
                    Some((id, _)) if installed.contains(&id) => {
                        format!("  -> module '{id}' (installed)")
                    }
                    Some((id, vendor)) => format!("  -> {vendor}: module '{id}' (not installed)"),
                    None => String::new(),
                };
                println!("{vid:04x}:{pid:04x} {}{hint}", name.trim());
                println!("    {}", ifaces.join(", "));
            }
        }
        Some("get") => {
            let [_, dev, setting] = args.as_slice() else {
                bail!("usage: get <dev> <setting>")
            };
            let mut devices = discover(&host, &modules);
            println!("{}", find(&mut devices, dev)?.get(setting)?);
        }
        Some("set") => {
            let [_, dev, setting, raw] = args.as_slice() else {
                bail!("usage: set <dev> <setting> <value>")
            };
            let mut devices = discover(&host, &modules);
            let d = find(&mut devices, dev)?;
            let desc = d
                .settings()
                .into_iter()
                .find(|s| s.id == setting)
                .ok_or_else(|| anyhow!("unknown setting '{setting}'"))?;
            d.set(setting, Value::parse_for(&desc.kind, raw)?)?;
            println!("ok");
        }
        Some(other) => bail!("unknown command '{other}' (list | scan | get | set)"),
    }
    Ok(())
}
