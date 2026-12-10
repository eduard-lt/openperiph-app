//! Prototype: the OpenPeriph Lighting page drawn with rust-glass.
//!
//! Two looks, switched at the bottom of the sidebar:
//! - **Clear**: direction A with glass toned down. Solid surfaces, tinted
//!   lenses, nothing refracts.
//! - **Glass**: direction A with rust-glass panels and lenses over a glow in
//!   the colour of the device's light.
//!
//! It talks to the running service like `openperiph-ui` does. Without the
//! service (or with `--demo`) it shows three demo devices and writes nothing.
//!
//! `--shot DIR` renders the pages to PNG without a window (needs a GPU or a
//! software Vulkan driver) and exits.

mod model;

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use model::{Device, Write};
use openperiph_ipc::lighting::Effect;
use openperiph_ipc::{Client, DeviceKind, Event, Request, Value};
use rust_glass::prelude::*;

const SWATCHES: [u32; 8] = [
    0xBF5AF2, 0xFF453A, 0xFF9F0A, 0xFFD60A, 0x30D158, 0x64D2FF, 0x0A84FF, 0xF2F3F7,
];
const ACCENT: Color = Color::hex(0x8B95FF);
/// Brightness drags send at most this often.
const SEND_EVERY: Duration = Duration::from_millis(80);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Look {
    Clear,
    Glass,
}

struct Proto {
    look: Look,
    devices: Vec<Device>,
    selected: usize,
    client: Option<Client>,
    events: Option<Receiver<Event>>,
    /// Latest value per (device, setting), sent on the next flush.
    outbox: HashMap<(String, String), Value>,
    last_send: Instant,
    status: String,
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let demo = args.iter().any(|a| a == "--demo");
    let shot = args
        .iter()
        .position(|a| a == "--shot")
        .and_then(|i| args.get(i + 1))
        .cloned();

    let mut app = if demo || shot.is_some() {
        Proto::demo()
    } else {
        Proto::connect()
    };
    if args.iter().any(|a| a == "--clear") {
        app.look = Look::Clear;
    }
    if let Some(dir) = shot {
        return shots(&mut app, &dir);
    }
    let options = Options {
        title: "OpenPeriph · Lighting prototype".into(),
        size: (1040.0, 700.0),
        min_size: (760.0, 520.0),
        title_bar_follows_theme: true,
        ..Default::default()
    };
    run(options, app)
}

impl Proto {
    fn demo() -> Self {
        Self {
            look: Look::Glass,
            devices: model::demo(),
            selected: 0,
            client: None,
            events: None,
            outbox: HashMap::new(),
            last_send: Instant::now(),
            status: "Demo devices: changes are not sent anywhere.".into(),
        }
    }

    fn connect() -> Self {
        match Self::load() {
            Ok(p) => p,
            Err(e) => {
                let mut p = Self::demo();
                p.status = format!("The service isn't running ({e}). Showing demo devices.");
                p
            }
        }
    }

    fn load() -> anyhow::Result<Self> {
        let client = Client::connect("openperiph-glass", true)?;
        let events = client.take_events();
        let (devices, _) = client.list_devices()?;
        let mut out = vec![];
        for d in devices
            .into_iter()
            .filter(|d| !d.lighting.is_empty() && !d.offline)
        {
            let states = client.get_settings(&d.id)?;
            let dev = Device::new(d, states);
            if !dev.zones().is_empty() {
                out.push(dev);
            }
        }
        let status = if out.is_empty() {
            "No device with lighting is connected.".into()
        } else {
            String::new()
        };
        Ok(Self {
            look: Look::Glass,
            devices: out,
            selected: 0,
            client: Some(client),
            events,
            outbox: HashMap::new(),
            last_send: Instant::now(),
            status,
        })
    }

    fn queue(&mut self, device: &str, writes: Vec<Write>) {
        for w in writes {
            self.outbox.insert((device.to_string(), w.setting), w.value);
        }
    }

    /// Sends what's queued, at most every [`SEND_EVERY`] unless `now`.
    fn flush(&mut self, ctx: &mut Context, now: bool) {
        if self.outbox.is_empty() {
            return;
        }
        if !now && self.last_send.elapsed() < SEND_EVERY {
            ctx.request_repaint_after(SEND_EVERY);
            return;
        }
        self.last_send = Instant::now();
        let Some(client) = &self.client else {
            self.outbox.clear();
            return;
        };
        for ((device, setting), value) in self.outbox.drain() {
            // Fire and forget: the reply (or a SettingChanged event) comes back
            // on the client's thread.
            if let Err(e) = client.send(Request::Set {
                device,
                setting,
                value,
            }) {
                self.status = format!("Couldn't send the change: {e}");
            }
        }
    }

    fn poll_events(&mut self) {
        let Some(rx) = &self.events else { return };
        while let Ok(ev) = rx.try_recv() {
            match ev {
                Event::SettingChanged {
                    device,
                    setting,
                    value,
                    ..
                } => {
                    if let Some(d) = self.devices.iter_mut().find(|d| d.summary.id == device) {
                        d.apply(&setting, value);
                    }
                }
                Event::BatteryChanged { device, battery } => {
                    if let Some(d) = self.devices.iter_mut().find(|d| d.summary.id == device) {
                        d.summary.battery = battery;
                    }
                }
                Event::DeviceRemoved { id } => {
                    self.devices.retain(|d| d.summary.id != id);
                    self.selected = self.selected.min(self.devices.len().saturating_sub(1));
                }
                _ => {}
            }
        }
    }

    fn apply_look(&self, ctx: &mut Context) {
        let t = &mut ctx.theme;
        t.dark = true;
        t.accent = ACCENT;
        t.body_size = 14.0;
        t.title_size = 28.0;
        match self.look {
            Look::Clear => {
                t.glass_tint = 1.0;
                t.reduce_transparency = true;
            }
            Look::Glass => {
                t.glass_tint = 0.25;
                t.reduce_transparency = false;
            }
        }
    }
}

impl App for Proto {
    fn setup(&mut self, ctx: &mut Context) {
        for f in [
            &include_bytes!("../../../crates/ui/fonts/Inter-Regular.ttf")[..],
            &include_bytes!("../../../crates/ui/fonts/Inter-Medium.ttf")[..],
            &include_bytes!("../../../crates/ui/fonts/Inter-SemiBold.ttf")[..],
            &include_bytes!("../../../crates/ui/fonts/Inter-Bold.ttf")[..],
        ] {
            ctx.text.add_font(f.to_vec());
        }
        ctx.text.sans = "Inter".into();
        // Wake the window when the service reports something.
        if let (Some(rx), Some(waker)) = (self.events.take(), ctx.waker()) {
            let (tx, out) = mpsc::channel();
            std::thread::spawn(move || {
                for ev in rx {
                    if tx.send(ev).is_err() {
                        break;
                    }
                    waker.wake();
                }
            });
            self.events = Some(out);
        }
    }

    fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
        self.poll_events();
        self.apply_look(ctx);
        let screen = ctx.screen;
        let glass = self.look == Look::Glass;
        let glow = self
            .devices
            .get(self.selected)
            .and_then(Device::glow)
            .map(rgb);

        // Backdrop.
        {
            let mut bg = ctx.background();
            let all = screen.expand(64.0);
            if glass {
                bg.fill(all, 0.0, Color::hex(0x16181D));
                let c = glow.unwrap_or(ACCENT);
                let a = Rect::from_center_size(
                    vec2(screen.width() * 0.62, screen.height() * 0.22),
                    vec2(360.0, 260.0),
                );
                bg.shadow(a, Corner::Capsule, 260.0, c.alpha(0.55));
                let b = Rect::from_center_size(
                    vec2(screen.width() * 0.12, screen.height()),
                    vec2(320.0, 240.0),
                );
                bg.shadow(b, Corner::Capsule, 240.0, Color::hex(0x4F5BD5).alpha(0.45));
                let o = Rect::from_center_size(
                    vec2(screen.width(), screen.height()),
                    vec2(240.0, 200.0),
                );
                bg.shadow(o, Corner::Capsule, 220.0, Color::hex(0xFF9F0A).alpha(0.18));
            } else {
                bg.fill(all, 0.0, Color::hex(0x202329));
                bg.fill(
                    rect(-64.0, -64.0, 64.0 + 248.0, screen.height() + 128.0),
                    0.0,
                    Color::hex(0x1B1D23),
                );
            }
        }

        let side = if glass {
            rect(12.0, 12.0, 236.0, screen.height() - 24.0)
        } else {
            rect(0.0, 0.0, 248.0, screen.height())
        };
        let page = Rect {
            min: vec2(side.max.x + 8.0, 0.0),
            max: screen.max,
        };

        // Page first, so it sits under the sidebar's glass.
        region(ctx, "page", page, |ui| {
            ScrollArea::new()
                .content_width(680.0)
                .insets(28.0, 28.0)
                .show(ui, |ui| {
                    ui.padded(vec2(20.0, 0.0), |ui| self.page(ui));
                });
        });

        let mut sel = self.selected;
        let mut look = self.look as usize;
        let items: Vec<(Icon, String)> = self
            .devices
            .iter()
            .map(|d| (icon(d.summary.kind), d.summary.name.clone()))
            .collect();
        let items: Vec<(Icon, &str)> = items.iter().map(|(i, n)| (*i, n.as_str())).collect();
        let sidebar = |ui: &mut Ui| {
            ui.caption("Devices with lighting");
            ui.space(2.0);
            nav_list(ui, &mut sel, &items);
            let left = ui.available_height() - 72.0;
            ui.space(left.max(12.0));
            ui.caption("Look (prototype)");
            ui.add(Segmented::new(&mut look, &["Clear", "Glass"]).width(ui.available_width()));
        };
        if glass {
            Panel::new("side", side).padding(14.0).show(ctx, sidebar);
        } else {
            region(ctx, "side", side.shrink2(vec2(14.0, 16.0)), sidebar);
        }
        self.selected = sel;
        self.look = if look == 0 { Look::Clear } else { Look::Glass };

        self.flush(ctx, false);
    }
}

impl Proto {
    fn page(&mut self, ui: &mut Ui) {
        ui.spacing = 14.0;
        if !self.status.is_empty() {
            ui.caption(&self.status.clone());
        }
        let glass = self.look == Look::Glass;
        let Some(dev) = self.devices.get_mut(self.selected) else {
            ui.heading("Lighting");
            ui.secondary("Connect a device with lighting, or start with --demo.");
            return;
        };
        let id = dev.summary.id.clone();

        // Header.
        ui.heading(&dev.summary.name);
        let mut line = vec![];
        if let Some(m) = &dev.summary.manufacturer {
            line.push(m.clone());
        }
        line.push(kind_name(dev.summary.kind).into());
        if let Some(b) = dev.summary.battery {
            line.push(format!(
                "{} %{}",
                b.percent,
                if b.charging { " charging" } else { "" }
            ));
        }
        ui.secondary(&line.join(" · "));
        ui.space(14.0);

        let zones = dev.zones();
        let several = zones.len() > 1;
        let kind = kind_name(dev.summary.kind).to_lowercase();

        // Section heading with the Basic / Advanced switch.
        ui.horizontal(|ui| {
            let w = ui.available_width() - if several { 220.0 } else { 0.0 };
            ui.vertical(w.max(120.0), |ui| {
                ui.spacing = 2.0;
                ui.subheading("Lighting");
                let note = if !several {
                    format!("{}.", zones[0].name)
                } else if dev.advanced {
                    "Set each zone on its own.".to_string()
                } else {
                    format!("One colour and effect for the whole {kind}.")
                };
                ui.secondary(&note);
            });
            if several {
                let mut m = dev.advanced as usize;
                ui.add(Segmented::new(&mut m, &["Basic", "Advanced"]).width(210.0));
                dev.advanced = m == 1;
            }
        });

        let mut writes = vec![];
        if !dev.advanced || !several {
            let zone_names: Vec<String> = zones
                .iter()
                .map(|z| z.name.replace(" lighting", "").to_lowercase())
                .collect();
            group(ui, glass, |ui| {
                let first = &zones[0];
                let effects = dev.common_effects();
                let effect = dev.effect_of(first);
                let shows_color = zones.iter().any(|z| z.color.is_some())
                    && effect.is_none_or(Effect::uses_color);
                if shows_color {
                    ui.strong("Colour");
                    if several {
                        ui.caption(&format!("The whole {kind}: {}", zone_names.join(", ")));
                    }
                    if let Some(c) = swatches(ui, dev.color_of(first)) {
                        writes.extend(dev.set_color(None, c));
                    }
                    ui.separator();
                }
                if !effects.is_empty() {
                    if let Some(e) = effect_row(ui, &effects, effect) {
                        writes.extend(dev.set_effect(None, e));
                    }
                }
                if let Some(b) = zones.iter().find_map(|z| dev.brightness_of(z)) {
                    ui.separator();
                    if let Some(v) = brightness(ui, b) {
                        writes.extend(dev.set_brightness(None, v));
                    }
                }
            });
            if several && dev.mixed() {
                ui.caption("The zones differ. A change here sets every zone.");
            }
        } else {
            for z in &zones {
                let name = z.name.clone();
                group(ui, glass, |ui| {
                    ui.horizontal(|ui| {
                        if let Some(c) = dev.color_of(z) {
                            let r = ui.allocate(vec2(12.0, 12.0));
                            ui.painter().fill(r, Corner::Capsule, rgb(c));
                        }
                        ui.strong(&name);
                    });
                    let effects = dev.effects_of(z);
                    let effect = dev.effect_of(z);
                    if !effects.is_empty() {
                        if let Some(e) = effect_row(ui, &effects, effect) {
                            writes.extend(dev.set_effect(Some(&name), e));
                        }
                    }
                    if z.color.is_some() && effect.is_none_or(Effect::uses_color) {
                        ui.separator();
                        if let Some(c) = swatches(ui, dev.color_of(z)) {
                            writes.extend(dev.set_color(Some(&name), c));
                        }
                    }
                    if let Some(b) = dev.brightness_of(z) {
                        ui.separator();
                        if let Some(v) = brightness(ui, b) {
                            writes.extend(dev.set_brightness(Some(&name), v));
                        }
                    }
                });
            }
            ui.caption("Switching back to Basic sets one colour and effect on every zone.");
        }
        self.queue(&id, writes);
    }
}

/// A group of rows: a glass panel in Glass, a solid card in Clear.
fn group(ui: &mut Ui, glass: bool, f: impl FnOnce(&mut Ui)) {
    let f = |ui: &mut Ui| {
        ui.spacing = 12.0;
        f(ui)
    };
    if glass {
        let m = ui.ctx.theme.thick;
        ui.glass_panel(m, f);
    } else {
        ui.card(f);
    }
}

fn effect_row(ui: &mut Ui, effects: &[Effect], current: Option<Effect>) -> Option<Effect> {
    let names: Vec<&str> = effects.iter().map(|e| e.name()).collect();
    let before = current.and_then(|c| effects.iter().position(|e| *e == c));
    let mut i = before.unwrap_or(0);
    let mut out = None;
    // A label and the segments at the row's end. (SettingsRow sizes its
    // trailing part from the previous frame, which a segmented control that
    // takes the width it is given never grows out of.)
    ui.horizontal(|ui| {
        let w = (names.len() as f32 * 96.0).min(400.0);
        let label = (ui.available_width() - w - 12.0).max(60.0);
        ui.vertical(label, |ui| {
            ui.label("Effect");
        });
        let r = ui.add(Segmented::new(&mut i, &names).width(w));
        ui.ctx.access_label(r.id, "Effect");
        if r.changed() && before != Some(i) {
            out = effects.get(i).copied();
        }
    });
    out
}

fn brightness(ui: &mut Ui, percent: f32) -> Option<f32> {
    let mut v = percent.round();
    SettingsRow::new("Brightness").show(ui, |ui| {
        ui.strong(&format!("{} %", v as i64));
    });
    let r = ui.add(
        Slider::new(&mut v, 0.0..=100.0)
            .step(1.0)
            .width(ui.available_width()),
    );
    ui.ctx.access_label(r.id, "Brightness");
    (r.changed() && (v - percent.round()).abs() >= 1.0).then_some(v)
}

/// A row of colour swatches and a picker for any colour.
fn swatches(ui: &mut Ui, current: Option<[u8; 3]>) -> Option<[u8; 3]> {
    let cur = current.map(|c| u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]));
    let mut out = None;
    ui.horizontal(|ui| {
        ui.spacing = 10.0;
        for hex in SWATCHES {
            let r = ui.allocate_response(vec2(30.0, 30.0), Sense::Click);
            ui.ctx.focusable(r.id);
            if let Some(n) = ui.access(r.id, rust_glass::accessibility::Role::RadioButton, r.rect) {
                n.label(format!("Colour #{hex:06X}"))
                    .selected(cur == Some(hex));
            }
            let on = cur == Some(hex);
            let ring = ui.surface.text_color();
            let mut p = ui.painter();
            if on {
                p.stroke(r.rect.expand(3.5), Corner::Capsule, 2.0, ring);
            }
            let grow = if r.hovered && !on { 1.0 } else { 0.0 };
            p.fill(r.rect.expand(grow), Corner::Capsule, Color::hex(hex));
            ui.focus_ring(r.id, r.rect.expand(4.0), Corner::Capsule);
            if r.clicked {
                out = Some(split(hex));
            }
        }
        ui.space(6.0);
        let mut c = rgb(current.unwrap_or([255, 255, 255]));
        if ui.color_picker(&mut c).changed() {
            out = Some(split(c.to_hex()));
        }
    });
    out
}

fn split(hex: u32) -> [u8; 3] {
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8]
}

fn rgb(c: [u8; 3]) -> Color {
    Color::hex(u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]))
}

fn icon(kind: DeviceKind) -> Icon {
    match kind {
        DeviceKind::Keyboard => Icon::Keyboard,
        DeviceKind::Headset => Icon::Volume,
        DeviceKind::Monitor => Icon::Window,
        DeviceKind::Mouse => Icon::Sliders,
        _ => Icon::Palette,
    }
}

fn kind_name(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Mouse => "Mouse",
        DeviceKind::Keyboard => "Keyboard",
        DeviceKind::Headset => "Headset",
        DeviceKind::Monitor => "Monitor",
        DeviceKind::Receiver => "Receiver",
        DeviceKind::Other => "Device",
    }
}

/// Renders Basic and Advanced in both looks to PNG files in `dir`.
fn shots(app: &mut Proto, dir: &str) -> Result<(), String> {
    use rust_glass::headless::Headless;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let (w, h) = (1040u32, 700u32);
    for look in [Look::Clear, Look::Glass] {
        for advanced in [false, true] {
            app.look = look;
            app.devices[0].advanced = advanced;
            let mut hl = Headless::new(w, h, 1.0)?;
            app.setup(&mut hl.ctx);
            hl.settle(app, 2.0);
            let px = hl.pixels();
            let name = format!(
                "{dir}/{:?}-{}.ppm",
                look,
                if advanced { "advanced" } else { "basic" }
            )
            .to_lowercase();
            let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
            for p in px.chunks(4) {
                out.extend_from_slice(&p[..3]);
            }
            std::fs::write(&name, out).map_err(|e| e.to_string())?;
            println!("{name}");
        }
    }
    Ok(())
}
