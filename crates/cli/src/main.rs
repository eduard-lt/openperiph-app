//! `openperiph` CLI. `list`, `get` and `set` go through the running service
//! (`openperiphd`), so they see the same devices as the tray and don't fight
//! it for them; without a service they open the devices in-process.
//! `scan` and `capture` always run in-process.
//!
//!   openperiph [--local]            list devices and their settings
//!   openperiph scan                 list every HID interface + suggested modules
//!   openperiph get <dev> <setting>  dev = index from `list` or device id
//!   openperiph set <dev> <setting> <value>
//!   openperiph profile <dev>        list the device's saved profiles
//!   openperiph profile <dev> use|new|delete <name>
//!   openperiph profile <dev> rename <old> <new>
//!   openperiph profile <dev> import <file>
//!                                   add the profiles of a Razer Synapse
//!                                   export (.synapse4)
//!                                   (profiles live in the service)
//!   openperiph listen <vid:pid> [seconds]
//!                                   print every input report the device sends
//!                                   on each interface Windows lets us open
//!                                   (read-only; e.g. press a DPI button)
//!   openperiph definition <dev> [show | load <file> | remove]
//!                                   the keyboard's VIA definition (layout,
//!                                   lighting menus), kept per VID:PID
//!   openperiph keymap <dev> [show [layer]]
//!   openperiph keymap <dev> set <layer> <row,col> <keycode>
//!                                   e.g. `set 1 0,1 KC_F1`, `LCTL(KC_C)`, `MO(2)`
//!   openperiph keymap <dev> backups | backup | restore <name>
//!   openperiph macro <dev> [show | set <n> "<text>"]
//!                                   VIA macro text: `Hi{KC_ENT}`, `{KC_LCTL,KC_C}`
//!   openperiph capture <vid:pid> [dir]
//!                                   record what the modules exchange with a
//!                                   device into fixture files (read-only)
//!   openperiph capture ddc [dir]    the same for every monitor (DDC/CI)

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{anyhow, bail, Result};
use openperiph_core::{suggest_module_for_vendor, Device, HidHost, Module, Value};
use openperiph_ipc::{Client, DeviceSummary, Profiles, Reply, Request};

mod keys;

/// `definition`, `keymap` and `macro` on a device, wherever it is.
fn keys_command(cmd: &str, t: &mut dyn keys::Target, args: &[String]) -> Result<()> {
    match cmd {
        "definition" => keys::definition(t, args),
        "keymap" => keys::keymap(t, args),
        _ => keys::macro_cmd(t, args),
    }
}

fn keys_usage(cmd: &str) -> &'static str {
    match cmd {
        "definition" => keys::DEFINITION_USAGE,
        "keymap" => keys::KEYMAP_USAGE,
        _ => keys::MACRO_USAGE,
    }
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

/// A setting's kind for `list`: keymaps and macros by name only (their
/// layout is long; `keymap <dev>` shows it).
fn kind_text(kind: &openperiph_core::SettingKind) -> String {
    match kind {
        openperiph_core::SettingKind::Keymap(_) => "Keymap (see `keymap <dev>`)".into(),
        openperiph_core::SettingKind::Macro(_) => "Macros (see `macro <dev>`)".into(),
        other => format!("{other:?}"),
    }
}

fn parse_vid_pid(s: &str) -> Result<(u16, u16)> {
    let (v, p) = s
        .split_once(':')
        .ok_or_else(|| anyhow!("expected vid:pid in hex, e.g. 1038:22a1"))?;
    Ok((u16::from_str_radix(v, 16)?, u16::from_str_radix(p, 16)?))
}

/// Run every read the modules would do (discover, battery, each setting),
/// never a write of a setting, and save what was exchanged.
fn capture(
    host: &mut HidHost,
    modules: &[Box<dyn Module>],
    vid: u16,
    pid: u16,
    dir: &std::path::Path,
) -> Result<()> {
    let log = host.record();
    let mut devices = discover(host, modules);
    for d in &mut devices {
        let _ = d.battery();
        for s in d.settings() {
            let _ = d.get(s.id);
        }
    }
    drop(devices);

    std::fs::create_dir_all(dir)?;
    let mut written = 0;
    for (i, s) in log.sessions().iter().enumerate() {
        let c = &s.candidate;
        if (c.vendor_id, c.product_id) != (vid, pid) || s.entries.is_empty() {
            continue;
        }
        let path = dir.join(format!(
            "{vid:04x}-{pid:04x}-if{}-{}-{i}.txt",
            c.interface_number, s.module
        ));
        std::fs::write(&path, s.to_fixture())?;
        println!("wrote {}", path.display());
        written += 1;
    }
    if written == 0 {
        println!("No module talked to {vid:04x}:{pid:04x}. Is its module built in?");
    } else {
        println!("Check the files for serial numbers before sharing them.");
    }
    Ok(())
}

/// Read every monitor's settings over DDC/CI (never a write) and save
/// what each answered, one fixture per monitor.
fn capture_ddc(dir: &std::path::Path) -> Result<()> {
    let fixtures = openperiph_builtin::ddc::fixture::capture_real();
    if fixtures.is_empty() {
        println!("No monitors found.");
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    for (i, f) in fixtures.iter().enumerate() {
        let name = f
            .panel
            .model
            .as_deref()
            .unwrap_or("monitor")
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>();
        let path = dir.join(format!("ddc-{i}-{name}.txt"));
        std::fs::write(&path, f.to_text())?;
        println!("wrote {}", path.display());
    }
    Ok(())
}

/// `list`, `get` and `set` through the service. `None` = the command isn't
/// one of those; the caller runs it in-process.
fn via_service(client: &Client, args: &[String]) -> Option<Result<()>> {
    Some(match args.first().map(String::as_str) {
        None | Some("list") => service_list(client),
        Some("get") => {
            let [_, dev, setting] = args else {
                return Some(Err(anyhow!("usage: get <dev> <setting>")));
            };
            resolve(client, dev)
                .and_then(|id| client.get(&id, setting))
                .map(|v| println!("{v}"))
        }
        Some("set") => {
            let [_, dev, setting, raw] = args else {
                return Some(Err(anyhow!("usage: set <dev> <setting> <value>")));
            };
            (|| {
                let id = resolve(client, dev)?;
                let desc = client
                    .get_settings(&id)?
                    .into_iter()
                    .find(|s| s.setting.id == *setting)
                    .ok_or_else(|| anyhow!("unknown setting '{setting}'"))?;
                client.set(&id, setting, Value::parse_for(&desc.setting.kind, raw)?)?;
                println!("ok");
                Ok(())
            })()
        }
        Some("profile") => profile(client, &args[1..]),
        Some(cmd @ ("definition" | "keymap" | "macro")) => {
            let Some(dev) = args.get(1) else {
                return Some(Err(anyhow!(keys_usage(cmd))));
            };
            resolve(client, dev).and_then(|id| {
                let mut t = keys::Service { client, id };
                keys_command(cmd, &mut t, &args[2..])
            })
        }
        _ => return None,
    })
}

/// `profile <dev> [use|new|delete <name> | rename <old> <new>]`.
fn profile(client: &Client, args: &[String]) -> Result<()> {
    const USAGE: &str =
        "usage: profile <dev> [use <name> | new <name> | delete <name> | rename <old> <new> | import <file>]";
    let Some((dev, rest)) = args.split_first() else {
        bail!(USAGE)
    };
    let device = resolve(client, dev)?;
    let request = match rest {
        [] => {
            let (devices, _) = client.list_devices()?;
            let d = devices.iter().find(|d| d.id == device).expect("resolved");
            match &d.profiles {
                Some(p) => print_profiles(p),
                None => println!("{} has no settings to keep.", d.name),
            }
            return Ok(());
        }
        [cmd, name] if cmd == "use" => Request::UseProfile {
            device,
            name: name.clone(),
        },
        [cmd, name] if cmd == "new" => Request::NewProfile {
            device,
            name: name.clone(),
        },
        [cmd, name] if cmd == "delete" => Request::DeleteProfile {
            device,
            name: name.clone(),
        },
        [cmd, file] if cmd == "import" => Request::ImportProfiles {
            device,
            file_name: std::path::Path::new(file)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
                .to_owned(),
            text: std::fs::read_to_string(file)
                .map_err(|e| anyhow::anyhow!("can't read {file}: {e}"))?,
        },
        [cmd, from, to] if cmd == "rename" => Request::RenameProfile {
            device,
            from: from.clone(),
            to: to.clone(),
        },
        _ => bail!(USAGE),
    };
    match client.request(request)? {
        Reply::Profiles { profiles } => print_profiles(&profiles),
        Reply::Imported { profiles, imported } => {
            for p in imported {
                println!("added {}: {}", p.name, p.notes.join(", "));
            }
            print_profiles(&profiles);
        }
        other => bail!("unexpected reply {other:?}"),
    }
    Ok(())
}

fn print_profiles(p: &Profiles) {
    for name in &p.names {
        let mark = if *name == p.active { "*" } else { " " };
        println!("{mark} {name}");
    }
}

/// A device index from `list`, or a device id.
fn resolve(client: &Client, key: &str) -> Result<String> {
    let (devices, _) = client.list_devices()?;
    if let Ok(i) = key.parse::<usize>() {
        return devices
            .get(i)
            .map(|d| d.id.clone())
            .ok_or_else(|| anyhow!("no device #{i}"));
    }
    devices
        .iter()
        .find(|d| d.id == key)
        .map(|d| d.id.clone())
        .ok_or_else(|| anyhow!("no device '{key}'"))
}

fn service_list(client: &Client) -> Result<()> {
    let (devices, unknown) = client.list_devices()?;
    if devices.is_empty() {
        println!("No supported devices found. Try `openperiph scan`.");
    }
    for (i, d) in devices.iter().enumerate() {
        print_header(i, d);
        for s in client.get_settings(&d.id)? {
            let v = match (s.value, s.error) {
                (Some(v), _) => v.to_string(),
                (None, Some(e)) => format!("<{e}>"),
                (None, None) => "?".into(),
            };
            println!(
                "    {:<16} {:<8} {}",
                s.setting.id,
                v,
                kind_text(&s.setting.kind)
            );
        }
    }
    for u in unknown {
        println!(
            "unknown: {:04x}:{:04x} {} (no module)",
            u.vendor_id, u.product_id, u.name
        );
    }
    Ok(())
}

fn print_header(i: usize, d: &DeviceSummary) {
    println!("#{i} {} [{:?}] ({})", d.name, d.kind, d.id);
    match d.battery {
        Some(b) => println!(
            "    battery: {}%{}",
            b.percent,
            if b.charging { " (charging)" } else { "" }
        ),
        None if d.offline => println!("    battery: unavailable (off or asleep)"),
        None => {}
    }
    if let Some(p) = &d.profiles {
        println!("    profile: {} (of {})", p.active, p.names.join(", "));
    }
}

/// Print the input reports a device pushes, on every interface we may open.
fn listen(host: &HidHost, vid: u16, pid: u16, secs: u64) -> Result<()> {
    use openperiph_core::{HidFilter, Manifest};
    let manifest = Manifest {
        id: "listen",
        name: "listen",
        description: "",
        hid: vec![HidFilter {
            vendor_id: Some(vid),
            product_id: Some(pid),
            ..Default::default()
        }],
        ddc: false,
    };
    let start = std::time::Instant::now();
    let deadline = start + std::time::Duration::from_secs(secs);
    let mut threads = Vec::new();
    for c in host.candidates_for(&manifest) {
        let label = format!(
            "if{} {:04x}/{:04x}",
            c.interface_number, c.usage_page, c.usage
        );
        let mut hid = match host.open_for(&manifest, c) {
            Ok(h) => h,
            Err(e) => {
                println!("{label}: not opened ({e:#})");
                continue;
            }
        };
        println!("{label}: listening");
        threads.push(std::thread::spawn(move || {
            let mut buf = [0u8; 128];
            while std::time::Instant::now() < deadline {
                match hid.read_timeout(&mut buf, 200) {
                    Ok(0) => {}
                    Ok(n) => {
                        let hex: Vec<String> =
                            buf[..n].iter().map(|b| format!("{b:02x}")).collect();
                        println!(
                            "{:>7.3}s {label}: {}",
                            start.elapsed().as_secs_f32(),
                            hex.join(" ")
                        );
                    }
                    Err(e) => {
                        println!("{label}: stopped ({e:#})");
                        break;
                    }
                }
            }
        }));
    }
    for t in threads {
        let _ = t.join();
    }
    Ok(())
}

fn main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let local = match args.iter().position(|a| a == "--local") {
        Some(i) => {
            args.remove(i);
            true
        }
        None => false,
    };
    if !local {
        if let Ok(client) = Client::connect("openperiph-cli", false) {
            if let Some(r) = via_service(&client, &args) {
                return r;
            }
        }
    }

    let mut host = HidHost::new()?;
    let modules = openperiph_builtin::modules();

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
                    println!("    {:<16} {:<8} {}", s.id, v, kind_text(&s.kind));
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
        Some("capture") if args.get(1).is_some_and(|a| a == "ddc") => {
            let dir = PathBuf::from(args.get(2).map(String::as_str).unwrap_or("."));
            capture_ddc(&dir)?;
        }
        Some("capture") => {
            let [_, id, rest @ ..] = args.as_slice() else {
                bail!("usage: capture <vid:pid> [dir] | capture ddc [dir]")
            };
            let (vid, pid) = parse_vid_pid(id)?;
            let dir = PathBuf::from(rest.first().map(String::as_str).unwrap_or("."));
            capture(&mut host, &modules, vid, pid, &dir)?;
        }
        Some("listen") => {
            let [_, id, rest @ ..] = args.as_slice() else {
                bail!("usage: listen <vid:pid> [seconds]")
            };
            let (vid, pid) = parse_vid_pid(id)?;
            let secs = rest.first().and_then(|s| s.parse().ok()).unwrap_or(30);
            listen(&host, vid, pid, secs)?;
        }
        Some("profile") => {
            bail!("profiles are kept by the service: start openperiphd and try again")
        }
        Some(cmd @ ("definition" | "keymap" | "macro")) => {
            let Some(dev) = args.get(1) else {
                bail!(keys_usage(cmd))
            };
            let mut devices = discover(&host, &modules);
            let d = find(&mut devices, dev)?;
            keys_command(cmd, &mut keys::Local { device: d.as_mut() }, &args[2..])?;
        }
        Some(other) => {
            bail!(
                "unknown command '{other}' (list | scan | get | set | profile | definition | keymap | macro | listen | capture)"
            )
        }
    }
    Ok(())
}
