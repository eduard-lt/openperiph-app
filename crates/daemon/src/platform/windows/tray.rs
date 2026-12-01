//! The tray icon: battery tooltip and a menu with devices, Open, Start at
//! login and Quit. Rebuilt only when something changes.

use anyhow::Result;
use tray_icon::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::service::DeviceView;
use crate::summary;

pub const ID_OPEN: &str = "open";
pub const ID_START_AT_LOGIN: &str = "start-at-login";
pub const ID_QUIT: &str = "quit";
/// Not a menu item: a left click on the icon (opens the tray popup).
pub const ID_CLICK: &str = "tray-click";

pub struct Tray {
    icon: TrayIcon,
    low: bool,
}

/// What the tray needs to draw itself.
pub struct TrayState<'a> {
    pub devices: &'a [DeviceView],
    pub low_threshold: u8,
    pub start_at_login: bool,
    pub can_open: bool,
}

impl Tray {
    /// `popup`: left click opens the tray popup (the menu stays on right
    /// click); without the UI installed, left click shows the menu too.
    pub fn new(popup: bool) -> Result<Self> {
        let icon = TrayIconBuilder::new()
            .with_icon(draw_icon(false))
            .with_tooltip("OpenPeriph")
            .with_menu_on_left_click(!popup)
            .build()?;
        Ok(Self { icon, low: false })
    }

    pub fn update(&mut self, s: &TrayState) -> Result<()> {
        let low = summary::any_low(s.devices, s.low_threshold);
        if low != self.low {
            self.icon.set_icon(Some(draw_icon(low)))?;
            self.low = low;
        }
        self.icon
            .set_tooltip(Some(summary::tooltip(s.devices, s.low_threshold)))?;
        self.icon.set_menu(Some(Box::new(build_menu(s)?)));
        Ok(())
    }
}

fn build_menu(s: &TrayState) -> Result<Menu> {
    let menu = Menu::new();
    if s.devices.is_empty() {
        menu.append(&MenuItem::new("No devices found", false, None))?;
    }
    for d in s.devices {
        // `&` marks a keyboard shortcut in Windows menus; `&&` is a literal one.
        let label = summary::menu_label(d).replace('&', "&&");
        menu.append(&MenuItem::new(label, false, None))?;
    }
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&MenuItem::with_id(
        ID_OPEN,
        "Open OpenPeriph",
        s.can_open,
        None,
    ))?;
    menu.append(&CheckMenuItem::with_id(
        ID_START_AT_LOGIN,
        "Start at login",
        true,
        s.start_at_login,
        None,
    ))?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&MenuItem::with_id(ID_QUIT, "Quit OpenPeriph", true, None))?;
    Ok(menu)
}

/// The app mark (DESIGN.md › App mark): the battery ring left open, with a
/// dot in the gap. Drawn at runtime so the service needs no image assets.
/// Accent normally, `crit` red while a battery is low.
fn draw_icon(low: bool) -> Icon {
    const SIZE: u32 = 32;
    let (r, g, b) = mark_color(low, taskbar_is_light());
    Icon::from_rgba(mark_rgba(SIZE, [r, g, b]), SIZE, SIZE).expect("icon size matches buffer")
}

fn mark_color(low: bool, light_taskbar: bool) -> (u8, u8, u8) {
    match (low, light_taskbar) {
        (true, true) => (0xD9, 0x3A, 0x3A),
        (true, false) => (0xFF, 0x7A, 0x7A),
        (false, true) => (0x4F, 0x5B, 0xD5),
        (false, false) => (0x8B, 0x95, 0xFF),
    }
}

/// Windows' taskbar follows the system mode, not the app mode.
fn taskbar_is_light() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let key = super::wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let name = super::wide("SystemUsesLightTheme");
    let mut v = 0u32;
    let mut size = 4u32;
    // SAFETY: valid strings and a 4-byte buffer.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut v as *mut u32).cast(),
            &mut size,
        )
    };
    r == 0 && v == 1
}

/// Rasterise the mark on its 24-unit grid: circle (12, 12) r 8.5, stroke 3
/// with round caps, open from 12 o'clock to 2 o'clock; dot (16.6, 4.2) r 1.9.
pub(crate) fn mark_rgba(size: u32, rgb: [u8; 3]) -> Vec<u8> {
    let scale = size as f32 / 24.0;
    let (cx, cy, radius, half) = (12.0f32, 12.0f32, 8.5f32, 1.5f32);
    // Arc ends (radians, y down): start at -30°, the gap runs to -90°.
    let start = (-4.25f32).atan2(7.36);
    let end = -std::f32::consts::FRAC_PI_2;
    let ends = [
        (cx + radius * start.cos(), cy + radius * start.sin()),
        (cx + radius * end.cos(), cy + radius * end.sin()),
    ];
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for py in 0..size {
        for px in 0..size {
            let (x, y) = ((px as f32 + 0.5) / scale, (py as f32 + 0.5) / scale);
            let a = (y - cy).atan2(x - cx);
            let in_gap = a > end && a < start;
            let ring = if in_gap {
                ends.iter()
                    .map(|(ex, ey)| ((x - ex).powi(2) + (y - ey).powi(2)).sqrt())
                    .fold(f32::MAX, f32::min)
            } else {
                (((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - radius).abs()
            };
            let dot = ((x - 16.6).powi(2) + (y - 4.2).powi(2)).sqrt() - 1.9;
            // Distance in pixels to the shape's edge, one pixel of anti-aliasing.
            let d = (ring - half).min(dot) * scale;
            let alpha = (0.5 - d).clamp(0.0, 1.0);
            rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], (alpha * 255.0) as u8]);
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(px: &[u8], size: u32, x: u32, y: u32) -> u8 {
        px[((y * size + x) * 4 + 3) as usize]
    }

    #[test]
    fn mark_is_an_open_ring_with_a_dot() {
        let px = mark_rgba(24, [1, 2, 3]);
        assert_eq!(&px[..3], &[1, 2, 3]);
        // On the ring, left and bottom.
        assert_eq!(alpha(&px, 24, 3, 12), 255);
        assert_eq!(alpha(&px, 24, 12, 20), 255);
        // Centre and corners are empty.
        assert_eq!(alpha(&px, 24, 12, 12), 0);
        assert_eq!(alpha(&px, 24, 0, 0), 0);
        // The dot sits in the gap; the gap between ring end and dot is open.
        assert_eq!(alpha(&px, 24, 16, 4), 255);
        assert!(alpha(&px, 24, 14, 3) < 128);
    }

    #[test]
    fn low_is_red() {
        assert_eq!(mark_color(true, true), (0xD9, 0x3A, 0x3A));
        assert_eq!(mark_color(false, true), (0x4F, 0x5B, 0xD5));
    }
}
