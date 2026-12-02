//! Text the tray shows. Kept apart from the tray so it can be tested on any OS.

#![cfg_attr(not(windows), allow(dead_code))]

use crate::service::DeviceView;

/// Windows tray tooltips hold 127 characters.
const TOOLTIP_MAX: usize = 127;

pub fn battery_text(v: &DeviceView) -> Option<String> {
    v.battery.map(|b| {
        if b.charging {
            format!("{}% (charging)", b.percent)
        } else {
            format!("{}%", b.percent)
        }
    })
}

/// One menu line: "Basilisk V3 Pro — 80%".
pub fn menu_label(v: &DeviceView) -> String {
    match battery_text(v) {
        Some(b) => format!("{} — {b}", v.name),
        None => v.name.clone(),
    }
}

/// "OpenPeriph" plus one line per device with a battery. While a battery
/// is low, the first line names it, so the red icon is never the only
/// signal (DESIGN.md › App mark).
pub fn tooltip(devices: &[DeviceView], threshold: u8) -> String {
    let mut s = match first_low(devices, threshold) {
        Some(d) => format!(
            "OpenPeriph: {} battery low ({} %)",
            d.name,
            d.battery.map(|b| b.percent).unwrap_or(0)
        ),
        None => String::from("OpenPeriph"),
    };
    for d in devices {
        if let Some(b) = battery_text(d) {
            let line = format!("\n{}: {b}", d.name);
            // Leave room for the ellipsis line.
            if s.chars().count() + line.chars().count() + 2 > TOOLTIP_MAX {
                s.push_str("\n…");
                break;
            }
            s.push_str(&line);
        }
    }
    s
}

/// The first device at or below the threshold and not charging.
pub fn first_low(devices: &[DeviceView], threshold: u8) -> Option<&DeviceView> {
    if threshold == 0 {
        return None;
    }
    devices.iter().find(|d| {
        d.battery
            .is_some_and(|b| !b.charging && b.percent <= threshold)
    })
}

/// True if any device is at or below the threshold and not charging.
pub fn any_low(devices: &[DeviceView], threshold: u8) -> bool {
    first_low(devices, threshold).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use openperiph_core::{Battery, DeviceKind};

    fn dev(name: &str, battery: Option<(u8, bool)>) -> DeviceView {
        DeviceView {
            name: name.into(),
            kind: DeviceKind::Mouse,
            battery: battery.map(|(percent, charging)| Battery { percent, charging }),
        }
    }

    #[test]
    fn labels() {
        assert_eq!(menu_label(&dev("Mouse", Some((80, false)))), "Mouse — 80%");
        assert_eq!(
            menu_label(&dev("Headset", Some((40, true)))),
            "Headset — 40% (charging)"
        );
        assert_eq!(menu_label(&dev("Monitor", None)), "Monitor");
    }

    #[test]
    fn tooltip_lists_batteries_only_and_fits() {
        let devices = [dev("Mouse", Some((80, false))), dev("Monitor", None)];
        assert_eq!(tooltip(&devices, 15), "OpenPeriph\nMouse: 80%");
        assert_eq!(tooltip(&[], 15), "OpenPeriph");

        let low = [
            dev("Mouse", Some((80, false))),
            dev("Arctis Nova 7", Some((14, false))),
        ];
        assert_eq!(
            tooltip(&low, 15),
            "OpenPeriph: Arctis Nova 7 battery low (14 %)\nMouse: 80%\nArctis Nova 7: 14%"
        );
        // Charging: no longer low.
        let charging = [dev("Arctis Nova 7", Some((14, true)))];
        assert!(tooltip(&charging, 15).starts_with("OpenPeriph\n"));

        let many: Vec<_> = (0..20)
            .map(|i| dev(&format!("Wireless device {i}"), Some((50, false))))
            .collect();
        let t = tooltip(&many, 15);
        assert!(t.chars().count() <= TOOLTIP_MAX, "{}", t.len());
        assert!(t.ends_with('…'));
    }

    #[test]
    fn low_battery_detection() {
        let devices = [dev("A", Some((15, false))), dev("B", Some((5, true)))];
        assert!(any_low(&devices, 15));
        assert!(!any_low(&devices, 14));
        assert!(!any_low(&devices, 0));
        assert!(!any_low(&[dev("B", Some((5, true)))], 15));
    }
}
