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
    pub fn new() -> Result<Self> {
        let icon = TrayIconBuilder::new()
            .with_icon(draw_icon(false))
            .with_tooltip("OpenPeriph")
            .with_menu_on_left_click(true)
            .build()?;
        Ok(Self { icon, low: false })
    }

    pub fn update(&mut self, s: &TrayState) -> Result<()> {
        let low = summary::any_low(s.devices, s.low_threshold);
        if low != self.low {
            self.icon.set_icon(Some(draw_icon(low)))?;
            self.low = low;
        }
        self.icon.set_tooltip(Some(summary::tooltip(s.devices)))?;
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

/// A ring with a dot, drawn at runtime so no image assets are needed until
/// the Phase 3 icon exists. Amber when a battery is low.
fn draw_icon(low: bool) -> Icon {
    const SIZE: u32 = 32;
    let (r, g, b) = if low {
        (0xF5, 0x9E, 0x0B)
    } else {
        (0x3B, 0x82, 0xF6)
    };
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    let c = SIZE as f32 / 2.0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let d = ((x as f32 + 0.5 - c).powi(2) + (y as f32 + 0.5 - c).powi(2)).sqrt();
            // Coverage of the ring (radius 10..15) and the dot (radius < 5),
            // with one pixel of anti-aliasing.
            let ring = (d - 10.0).min(15.0 - d) + 0.5;
            let dot = 5.0 - d + 0.5;
            let a = ring.max(dot).clamp(0.0, 1.0);
            rgba.extend_from_slice(&[r, g, b, (a * 255.0) as u8]);
        }
    }
    Icon::from_rgba(rgba, SIZE, SIZE).expect("icon size matches buffer")
}
