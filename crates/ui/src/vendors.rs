//! Vendor apps that may control a device too (PLAN.md Phase 9): Razer
//! Synapse repaints the Basilisk's lighting, G HUB and SteelSeries GG write
//! their own settings, and any of them can hold a device so OpenPeriph
//! can't open it. The window says which one is running, in plain words,
//! and how to stop it.
//!
//! Found by process name, looked up only when a device page opens (one
//! snapshot of the process list, a millisecond); nothing polls. The
//! service doesn't do this: it stays small, and only the window shows it.

use openperiph_ipc::{DeviceKind, DeviceSummary};

/// A vendor app, the processes that mean it runs, and the devices it
/// drives.
#[derive(Debug, PartialEq, Eq)]
pub struct VendorApp {
    pub name: &'static str,
    /// Lowercase executable names. Background services that don't talk to
    /// devices (updaters, elevation helpers) are left out.
    pub processes: &'static [&'static str],
    /// USB vendor ids of the devices it drives.
    pub usb_vendors: &'static [u16],
    /// Monitor manufacturer ids (EDID, as DDC/CI reports them).
    pub monitors: &'static [&'static str],
    /// How to stop it, in one or two sentences.
    pub how: &'static str,
}

pub const APPS: &[VendorApp] = &[
    VendorApp {
        name: "Razer Synapse",
        processes: &[
            "razerappengine.exe", // Synapse 4
            "razer synapse 3.exe",
            "razer synapse service.exe",
            "razer synapse service process.exe",
            "razer synapse.exe",
            "razer central.exe",
            "razercentralservice.exe",
        ],
        usb_vendors: &[0x1532],
        monitors: &[],
        how: "Quit Razer Synapse from its tray icon, and turn it off in Task Manager › Startup apps. If Razer Central Service still runs, set it to Manual in Services.",
    },
    VendorApp {
        name: "Logitech G HUB",
        processes: &["lghub.exe", "lghub_agent.exe", "lghub_system_tray.exe"],
        usb_vendors: &[0x046d],
        monitors: &[],
        how: "Quit G HUB from its tray icon, and turn off “Launch at startup” in G HUB’s settings. Its background agent stops with it.",
    },
    VendorApp {
        name: "Logitech Gaming Software",
        processes: &["lcore.exe"],
        usb_vendors: &[0x046d],
        monitors: &[],
        how: "Quit Logitech Gaming Software from its tray icon, and turn it off in Task Manager › Startup apps.",
    },
    VendorApp {
        name: "Logi Options+",
        processes: &["logioptionsplus_agent.exe", "logioptionsplus.exe"],
        usb_vendors: &[0x046d],
        monitors: &[],
        how: "Quit Logi Options+ from its tray icon, and turn it off in Task Manager › Startup apps.",
    },
    VendorApp {
        name: "SteelSeries GG",
        processes: &[
            "steelseriesgg.exe",
            "steelseriesengine.exe",
            "steelseriesggclient.exe",
        ],
        usb_vendors: &[0x1038],
        monitors: &[],
        how: "Quit SteelSeries GG from its tray icon (Exit), and turn it off in Task Manager › Startup apps.",
    },
    VendorApp {
        name: "Samsung Easy Setting Box",
        processes: &["easysettingbox.exe"],
        usb_vendors: &[],
        monitors: &["SAM"],
        how: "Quit Easy Setting Box from its tray icon, and turn it off in Task Manager › Startup apps.",
    },
    VendorApp {
        name: "Samsung Settings",
        processes: &["samsungsettings.exe"],
        usb_vendors: &[],
        monitors: &["SAM"],
        how: "Close Samsung Settings, and turn it off in Task Manager › Startup apps.",
    },
];

/// The apps among `running` (executable names, any case).
pub fn detect<S: AsRef<str>>(running: &[S]) -> Vec<&'static VendorApp> {
    let running: Vec<String> = running
        .iter()
        .map(|p| p.as_ref().to_ascii_lowercase())
        .collect();
    APPS.iter()
        .filter(|a| a.processes.iter().any(|p| running.iter().any(|r| r == p)))
        .collect()
}

/// The running app that drives this device, if any.
pub fn for_device(apps: &[&'static VendorApp], d: &DeviceSummary) -> Option<&'static VendorApp> {
    apps.iter().copied().find(|a| match d.kind {
        DeviceKind::Monitor => d
            .manufacturer
            .as_deref()
            .is_some_and(|m| a.monitors.iter().any(|x| x.eq_ignore_ascii_case(m.trim()))),
        _ => d
            .usb_id
            .is_some_and(|(vid, _)| a.usb_vendors.contains(&vid)),
    })
}

/// Vendor apps running now. Empty where processes can't be listed.
pub fn running() -> Vec<&'static VendorApp> {
    detect(&process_names())
}

thread_local! {
    static CACHE: std::cell::RefCell<Option<(std::time::Instant, Vec<&'static VendorApp>)>> =
        const { std::cell::RefCell::new(None) };
}

/// [`running`], looked up at most every few seconds (pages re-render on
/// every battery change). `fresh` looks now ("Try again").
pub fn running_cached(fresh: bool) -> Vec<&'static VendorApp> {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        match &*c {
            Some((t, apps)) if !fresh && t.elapsed() < std::time::Duration::from_secs(5) => {
                apps.clone()
            }
            _ => {
                let apps = running();
                *c = Some((std::time::Instant::now(), apps.clone()));
                apps
            }
        }
    })
}

#[cfg(windows)]
fn process_names() -> Vec<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    let mut out = Vec::new();
    // SAFETY: a snapshot handle we close; entries are plain structs with a
    // NUL-terminated name.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        while ok {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
            out.push(String::from_utf16_lossy(&e.szExeFile[..len]));
            ok = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
    out
}

#[cfg(not(windows))]
fn process_names() -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(kind: DeviceKind, usb: Option<(u16, u16)>, maker: Option<&str>) -> DeviceSummary {
        DeviceSummary {
            id: "d".into(),
            name: "D".into(),
            manufacturer: maker.map(str::to_owned),
            kind,
            module: "m".into(),
            battery: None,
            offline: false,
            usb_id: usb,
            quick: vec![],
            profiles: None,
            definition: None,
            busy: false,
            lighting: Vec::new(),
        }
    }

    #[test]
    fn finds_apps_by_process_name_in_any_case() {
        // What the dev machine ran on 2026-12-04.
        let apps = detect(&[
            "RazerAppEngine.exe",
            "razer_elevation_service.exe",
            "SteelSeriesGG.exe",
            "SteelSeriesPrism.exe",
            "explorer.exe",
            "logi_lamparray_service.exe",
        ]);
        let names: Vec<_> = apps.iter().map(|a| a.name).collect();
        assert_eq!(names, ["Razer Synapse", "SteelSeries GG"]);
        assert!(
            detect(&["lghub_updater.exe"]).is_empty(),
            "the updater alone"
        );
        assert!(detect::<&str>(&[]).is_empty());
    }

    #[test]
    fn matches_devices_by_vendor() {
        let apps = detect(&[
            "RazerAppEngine.exe",
            "lghub_agent.exe",
            "EasySettingBox.exe",
        ]);
        let mouse = device(DeviceKind::Mouse, Some((0x1532, 0x00ab)), Some("Razer"));
        assert_eq!(for_device(&apps, &mouse).unwrap().name, "Razer Synapse");
        let g502 = device(DeviceKind::Mouse, Some((0x046d, 0xc08b)), None);
        assert_eq!(for_device(&apps, &g502).unwrap().name, "Logitech G HUB");
        let headset = device(DeviceKind::Headset, Some((0x1038, 0x22a1)), None);
        assert_eq!(for_device(&apps, &headset), None, "GG isn't running");
        let samsung = device(DeviceKind::Monitor, None, Some("SAM"));
        assert_eq!(
            for_device(&apps, &samsung).unwrap().name,
            "Samsung Easy Setting Box"
        );
        let dell = device(DeviceKind::Monitor, None, Some("DEL"));
        assert_eq!(for_device(&apps, &dell), None);
        let kb = device(DeviceKind::Keyboard, Some((0x320f, 0x5055)), None);
        assert_eq!(for_device(&apps, &kb), None);
    }

    #[test]
    fn every_app_says_how_to_stop_it() {
        for a in APPS {
            assert!(
                !a.processes.is_empty() && a.how.ends_with('.'),
                "{}",
                a.name
            );
            assert!(!a.usb_vendors.is_empty() || !a.monitors.is_empty());
            assert!(a.processes.iter().all(|p| *p == p.to_ascii_lowercase()));
        }
    }

    #[test]
    fn listing_processes_works_here() {
        let names = process_names();
        if cfg!(windows) {
            assert!(names.len() > 3, "{names:?}");
        }
    }
}
