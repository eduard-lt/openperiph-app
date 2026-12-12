//! The window: rail, device page with tabs, the button picker and the
//! profile menu.

use std::path::Path;
use std::rc::Rc;

use rust_glass::headless::Headless;
use rust_glass::input::Event;
use rust_glass::prelude::*;
use rust_glass::text::TextLayout;

use crate::model::{self, ButtonSpot, Effect, Profile, BASILISK, CATEGORIES, OTHERS};
use crate::synapse;

const BG: Color = Color::hex(0x0E1015);
const TEXT: Color = Color::hex(0xE7E9EE);
const DIM: Color = Color::hex(0x9AA1AF);
const FAINT: Color = Color::hex(0x6B7280);
const SWATCHES: [u32; 9] = [
    0xFF00FF, 0x8B5CF6, 0x3B82F6, 0x06B6D4, 0x22C55E, 0xEAB308, 0xF97316, 0xEF4444, 0xFFFFFF,
];
const STAGE_COLORS: [u32; 5] = [0xEF4444, 0x22C55E, 0x3B82F6, 0x06B6D4, 0xEAB308];
const SLOT_COLORS: [u32; 4] = [0xEF4444, 0x22C55E, 0x3B82F6, 0x06B6D4];
const TABS: [&str; 5] = ["Buttons", "Performance", "Lighting", "Power", "Device"];
/// The picture box of the Buttons tab, and where the picture sits in it.
const BOX: Vec2 = vec2(600.0, 460.0);
const PICTURE: Rect = Rect {
    min: vec2(196.0, 26.0),
    max: vec2(404.0, 444.0),
};
const PICKER_W: f32 = 340.0;

/// A Home card: name, kind, colour, big value, battery level, line.
type Card<'a> = (String, &'a str, u32, String, Option<f32>, String);

static MOUSE_PNG: &[u8] = include_bytes!("../assets/basilisk-v3-pro.png");

/// The import dialog's list.
struct Pending {
    file: String,
    rows: Vec<(synapse::Imported, bool)>,
}

pub struct Window {
    /// 0 is Home, 1 the Basilisk, then [`OTHERS`].
    nav: usize,
    tab: usize,
    profiles: Vec<Profile>,
    current: usize,
    /// On-board slots: index into `profiles`, or none.
    slots: [Option<usize>; 4],
    second_layer: bool,
    /// Index into [`BASILISK`] of the button being changed.
    picking: Option<usize>,
    category: usize,
    pending: Option<String>,
    query: String,
    import: Option<Pending>,
    import_open: bool,
    import_error: Option<String>,
    sleep: usize,
    mouse: Option<ImageId>,
    /// Where the profile menu button was last drawn, for scripted shots.
    menu_at: Rect,
}

impl Window {
    pub fn new() -> Self {
        Self {
            nav: 1,
            tab: 0,
            profiles: vec![Profile::default_for_device()],
            current: 0,
            slots: [Some(0), None, None, None],
            second_layer: false,
            picking: None,
            category: 1,
            pending: None,
            query: String::new(),
            import: None,
            import_open: false,
            import_error: None,
            sleep: 2,
            mouse: None,
            menu_at: Rect::from_min_size(vec2(0.0, 0.0), vec2(0.0, 0.0)),
        }
    }

    /// Reads a Synapse export and opens the import dialog with its profiles.
    pub fn open_import(&mut self, path: &Path) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        match std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|t| synapse::read(&t))
        {
            Ok(list) if !list.is_empty() => {
                self.import = Some(Pending {
                    file: name,
                    rows: list.into_iter().map(|p| (p, true)).collect(),
                });
                self.import_error = None;
            }
            Ok(_) => self.import_error = Some(format!("{name} has no profiles.")),
            Err(e) => self.import_error = Some(e),
        }
        self.import_open = true;
    }

    fn profile(&self) -> &Profile {
        &self.profiles[self.current]
    }

    fn accent(&self) -> Color {
        Color::hex(self.profile().color)
    }

    /// Adds the ticked profiles. Ones with the same name are replaced.
    fn finish_import(&mut self, ctx: &mut Context) {
        let Some(p) = self.import.take() else { return };
        let mut added = 0;
        let mut last = None;
        for (imp, on) in p.rows {
            if !on {
                continue;
            }
            let prof = imp.profile;
            let slot = prof.slot;
            let i = match self.profiles.iter().position(|q| q.name == prof.name) {
                Some(i) => {
                    self.profiles[i] = prof;
                    i
                }
                None => {
                    self.profiles.push(prof);
                    self.profiles.len() - 1
                }
            };
            if let Some(s) = slot.filter(|s| (1..=4).contains(s)) {
                self.slots[s - 1] = Some(i);
            }
            if slot.is_some() {
                last = Some(i);
            }
            added += 1;
        }
        if let Some(i) = last {
            self.current = i;
        }
        self.picking = None;
        if added > 0 {
            let s = if added == 1 { "profile" } else { "profiles" };
            ctx.toast(
                Some(Icon::Check),
                format!("Imported {added} {s} from Synapse"),
            );
        }
    }
}

impl App for Window {
    fn setup(&mut self, ctx: &mut Context) {
        for f in [
            &include_bytes!("../../ui/fonts/Inter-Regular.ttf")[..],
            &include_bytes!("../../ui/fonts/Inter-Medium.ttf")[..],
            &include_bytes!("../../ui/fonts/Inter-SemiBold.ttf")[..],
            &include_bytes!("../../ui/fonts/Inter-Bold.ttf")[..],
        ] {
            ctx.text.add_font(f.to_vec());
        }
        ctx.text.sans = "Inter".into();
        if let Some((w, h, rgba)) = decode_png(MOUSE_PNG) {
            self.mouse = Some(ctx.add_image(w, h, rgba));
        }
    }

    fn file_dropped(&mut self, _: &mut Context, path: &Path) {
        self.open_import(path);
    }

    fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
        let accent = self.accent();
        {
            let t = &mut ctx.theme;
            t.dark = true;
            t.accent = accent;
            t.body_size = 14.0;
            t.title_size = 24.0;
            t.glass_tint = 0.25;
        }
        let screen = ctx.screen;
        backdrop(ctx, screen, accent);

        let side = rect(12.0, 12.0, 76.0, screen.height() - 24.0);
        let page = Rect {
            min: vec2(side.max.x + 20.0, 0.0),
            max: screen.max,
        };

        // The page first, so the rail's glass sits over it.
        match self.nav {
            0 => region(ctx, "home", page.shrink2(vec2(16.0, 24.0)), |ui| {
                self.home(ui)
            }),
            1 => self.device_page(ctx, page),
            i => region(ctx, "other", page.shrink2(vec2(16.0, 24.0)), |ui| {
                let d = &OTHERS[i - 2];
                ui.heading(d.name);
                ui.secondary(&format!("{} · {}", d.kind, d.line));
                ui.space(12.0);
                ui.label("This device's page moves to the new design after the mouse page.");
            }),
        }

        let mut nav = self.nav;
        Panel::new("rail", side).padding(0.0).show(ctx, |ui| {
            rail(ui, side, accent, &mut nav);
        });
        if nav != self.nav {
            self.nav = nav;
            self.picking = None;
        }

        self.import_dialog(ctx);
    }
}

// ---------------------------------------------------------------- pages

impl Window {
    fn home(&mut self, ui: &mut Ui) {
        ui.heading("Your devices");
        ui.secondary(
            "6 connected. Everything is saved on the devices, so you can close this window.",
        );
        ui.space(16.0);
        let p = self.profile();
        let mut cards: Vec<Card> = vec![(
            "Basilisk V3 Pro".into(),
            "Mouse",
            p.color,
            "82 %".into(),
            Some(0.82),
            format!("Profile {}, DPI {}", p.name, p.dpi()),
        )];
        for d in &OTHERS {
            cards.push((
                d.name.into(),
                d.kind,
                d.color,
                d.big.into(),
                d.battery,
                d.line.into(),
            ));
        }
        let mut open = None;
        for (ri, row) in cards.chunks(3).enumerate() {
            ui.grid(3, 16.0, |ui, col| {
                let Some((name, kind, color, big, level, line)) = row.get(col) else {
                    return;
                };
                let i = ri * 3 + col;
                ui.card(|ui| {
                    ui.spacing = 10.0;
                    ui.horizontal(|ui| {
                        let r = ui.allocate(vec2(10.0, 10.0));
                        ui.painter()
                            .shadow(r, Corner::Capsule, 8.0, Color::hex(*color).alpha(0.8));
                        ui.painter().fill(r, Corner::Capsule, Color::hex(*color));
                        ui.strong(name);
                    });
                    ui.caption(kind);
                    ui.styled_text(big, TextStyle::new(26.0).weight(Weight::Semibold), TEXT);
                    match level {
                        Some(l) => {
                            ui.add(ProgressBar::new(*l).height(4.0).tint(Color::hex(*color)));
                        }
                        None => {
                            ui.allocate(vec2(10.0, 4.0));
                        }
                    }
                    ui.secondary(line);
                    if ui.add(Button::new("Open").small()).clicked() {
                        open = Some(i + 1);
                    }
                });
            });
            ui.space(16.0);
        }
        if let Some(n) = open {
            self.nav = n;
            ui.ctx.request_relayout();
        }
    }

    fn device_page(&mut self, ctx: &mut Context, page: Rect) {
        let head = Rect {
            min: page.min + vec2(16.0, 22.0),
            max: vec2(page.max.x - 16.0, page.min.y + 150.0),
        };
        let body = Rect {
            min: vec2(page.min.x, head.max.y + 8.0),
            max: page.max,
        };
        region(ctx, "head", head, |ui| self.header(ui));
        match self.tab {
            0 => self.buttons_tab(ctx, body),
            t => region(ctx, ("tab", t), body.shrink2(vec2(16.0, 0.0)), |ui| {
                ScrollArea::new()
                    .id("tab")
                    .insets(0.0, 24.0)
                    .show(ui, |ui| match t {
                        1 => self.performance(ui),
                        2 => self.lighting(ui),
                        3 => self.power(ui),
                        _ => self.device(ui),
                    })
            }),
        }
    }

    fn header(&mut self, ui: &mut Ui) {
        let slot = self.slots.iter().position(|s| *s == Some(self.current));
        ui.horizontal(|ui| {
            let w = ui.available_width() - 420.0;
            ui.vertical(w.max(200.0), |ui| {
                ui.spacing = 4.0;
                ui.heading("Razer Basilisk V3 Pro");
                ui.secondary(&format!(
                    "Battery 82 %  ·  2.4 GHz dongle  ·  DPI {}",
                    self.profile().dpi()
                ));
            });
            let chip = match slot {
                Some(s) => format!("On the mouse, slot {}", s + 1),
                None => "Only on this PC".into(),
            };
            chip_label(ui, &chip);
            self.profile_menu(ui);
        });
        ui.space(14.0);
        let mut tab = self.tab;
        let r = ui.add(Segmented::new(&mut tab, &TABS).width(560.0));
        ui.ctx.access_label(r.id, "Page");
        if tab != self.tab {
            self.tab = tab;
            self.picking = None;
            ui.ctx.request_relayout();
        }
    }

    fn profile_menu(&mut self, ui: &mut Ui) {
        let name = self.profile().name.clone();
        let mut picked = None;
        let mut action = None;
        let slots = self.slots;
        let names: Vec<String> = self.profiles.iter().map(|p| p.name.clone()).collect();
        let current = self.current;
        let menu = MenuButton::new(&name)
            .chevron()
            .min_width(230.0)
            .menu_width(290.0)
            .show(ui, |ui| {
                ui.caption("Profiles");
                for (i, n) in names.iter().enumerate() {
                    let label = match slots.iter().position(|s| *s == Some(i)) {
                        Some(s) => format!("{n}   ·   slot {}", s + 1),
                        None => n.clone(),
                    };
                    if ui
                        .add(MenuItem::new(&label).checked(i == current))
                        .clicked()
                    {
                        picked = Some(i);
                    }
                }
                ui.separator();
                for (i, (icon, label)) in [
                    (Icon::Plus, "New profile"),
                    (Icon::Download, "Import from Synapse…"),
                    (Icon::Copy, "Duplicate"),
                    (Icon::Share, "Export"),
                ]
                .into_iter()
                .enumerate()
                {
                    if ui.add(MenuItem::new(label).icon(icon)).clicked() {
                        action = Some(i);
                    }
                }
                if names.len() > 1
                    && ui
                        .add(MenuItem::new("Delete").icon(Icon::Trash).destructive())
                        .clicked()
                {
                    action = Some(9);
                }
            });
        self.menu_at = menu.rect;
        if picked.is_some() || action.is_some() {
            ui.ctx.set_popup(menu.id, false);
            ui.ctx.request_relayout();
        }
        if let Some(i) = picked {
            self.current = i;
            self.picking = None;
        }
        match action {
            Some(0) => {
                let mut p = Profile::default_for_device();
                p.name = format!("Profile {}", self.profiles.len() + 1);
                p.slot = None;
                self.profiles.push(p);
                self.current = self.profiles.len() - 1;
            }
            Some(1) => self.ask_for_file(),
            Some(2) => {
                let mut p = self.profile().clone();
                p.name = format!("{} copy", p.name);
                self.profiles.push(p);
                self.current = self.profiles.len() - 1;
            }
            Some(3) => ui
                .ctx
                .toast(Some(Icon::Info), "Export comes in a later step"),
            Some(9) => {
                let gone = self.current;
                self.profiles.remove(gone);
                for s in &mut self.slots {
                    *s = match *s {
                        Some(i) if i == gone => None,
                        Some(i) if i > gone => Some(i - 1),
                        other => other,
                    };
                }
                self.current = 0;
            }
            _ => {}
        }
    }

    #[cfg(windows)]
    fn ask_for_file(&mut self) {
        let file = rfd::FileDialog::new()
            .set_title("Import profiles from Razer Synapse")
            .add_filter("Synapse export", &["synapse4", "synapse3"])
            .pick_file();
        if let Some(f) = file {
            self.open_import(&f);
        }
    }

    #[cfg(not(windows))]
    fn ask_for_file(&mut self) {
        self.import = None;
        self.import_error = Some("Drop a .synapse4 file on the window to import it.".into());
        self.import_open = true;
    }

    // ------------------------------------------------------------ Buttons

    fn buttons_tab(&mut self, ctx: &mut Context, body: Rect) {
        let stage = Rect {
            min: body.min,
            max: vec2(body.max.x - PICKER_W - 24.0, body.max.y),
        };
        let picker = rect(
            body.max.x - PICKER_W - 12.0,
            body.min.y,
            PICKER_W,
            body.height() - 12.0,
        );
        region(ctx, "stage", stage, |ui| self.mouse_view(ui));
        Panel::new("picker", picker)
            .padding(18.0)
            .show(ctx, |ui| self.picker(ui));
    }

    fn mouse_view(&mut self, ui: &mut Ui) {
        let area = vec2(ui.available_width(), ui.available_height());
        let scale = (area.x / (BOX.x + 20.0))
            .min((area.y - 80.0) / BOX.y)
            .clamp(0.6, 1.0);
        let size = BOX * scale;
        let origin = vec2(ui.cursor.x + (area.x - size.x) * 0.5, ui.cursor.y + 4.0);
        let at = |p: Vec2| origin + p * scale;
        let accent = self.accent();
        let second = self.second_layer;

        // The light of the mouse, in the profile's colour.
        {
            let pic = Rect {
                min: at(PICTURE.min),
                max: at(PICTURE.max),
            };
            let mut p = ui.painter();
            p.shadow(
                pic.shrink(18.0 * scale),
                Corner::Capsule,
                46.0 * scale,
                accent.alpha(0.55),
            );
            if let Some(img) = self.mouse {
                p.image(pic, 0.0, img, rect(0.0, 0.0, 1.0, 1.0), Color::WHITE);
            }
            let logo = Rect::from_center_size(at(vec2(300.0, 322.0)), vec2(24.0, 24.0) * scale);
            p.shadow(logo, Corner::Capsule, 14.0 * scale, accent.alpha(0.9));
            p.fill(
                logo.shrink(7.0 * scale),
                Corner::Capsule,
                accent.lerp(Color::WHITE, 0.3),
            );
        }

        let mut clicked = None;
        for (i, b) in BASILISK.iter().enumerate() {
            let on = self.picking == Some(i);
            let label = rect(if b.left { 10.0 } else { 418.0 }, b.y, 172.0, 40.0);
            let label = Rect {
                min: at(label.min),
                max: at(label.max),
            };
            let from = if b.left {
                vec2(label.max.x + 2.0, label.center().y)
            } else {
                vec2(label.min.x - 2.0, label.center().y)
            };

            let value = match (&self.pending, on) {
                (Some(a), true) if a == model::RESTORE => {
                    if second {
                        "Not set".to_string()
                    } else {
                        b.default.to_string()
                    }
                }
                (Some(a), true) => a.clone(),
                _ => self.profile().action(b, second),
            };
            let edited = self.profile().map.contains_key(&key(b, second));
            let id = ui.make_id(("btn", i));
            let r = ui.interact(id, label, Sense::Click);
            ui.ctx.focusable(r.id);
            // Leader lines stay faint so they don't crowd the outline; the
            // hovered or chosen one lights up and marks its button.
            let to = at(vec2(b.anchor.0, b.anchor.1));
            let (line, width, dot) = if on {
                (accent, 2.0, 7.0)
            } else if r.hovered {
                (Color::white(0.45), 1.0, 5.0)
            } else {
                (Color::white(0.07), 1.0, 3.0)
            };
            ui.painter().line(from, to, width, line);
            ui.painter().fill(
                Rect::from_center_size(to, vec2(dot, dot)),
                Corner::Capsule,
                if on { accent } else { Color::white(0.5) },
            );
            if let Some(n) = ui.access(r.id, rust_glass::accessibility::Role::Button, label) {
                n.label(format!("{}: {}", b.name, value));
            }
            let surface = if on {
                let m = ui.ctx.theme.regular.tinted(accent.alpha(0.35));
                Some(ui.glass(id.with("g"), label, Corner::Radius(10.0), m, false))
            } else {
                if r.hovered {
                    let c = ui.surface.fill_color();
                    ui.painter().fill(label, Corner::Radius(10.0), c);
                }
                None
            };
            let text = surface.map_or(TEXT, |s| s.text_color());
            let name_l = layout(ui, b.name, 11.0, Weight::Regular);
            let val_l = layout(ui, &value, 13.0, Weight::Medium);
            let x = |w: f32| {
                if b.left {
                    label.max.x - 10.0 - w
                } else {
                    label.min.x + 10.0
                }
            };
            let vc = if value == "Not set" {
                FAINT
            } else if edited || on {
                text
            } else {
                text.lerp(DIM, 0.25)
            };
            let mut p = ui.painter();
            p.text(vec2(x(name_l.size.x), label.min.y + 4.0), &name_l, DIM);
            p.text(vec2(x(val_l.size.x), label.min.y + 19.0), &val_l, vc);
            ui.focus_ring(r.id, label, Corner::Radius(10.0));
            if r.clicked {
                clicked = Some(i);
            }
        }
        if let Some(i) = clicked {
            self.picking = Some(i);
            self.pending = None;
            self.query.clear();
            self.category = category_of(&self.profile().action(&BASILISK[i], second));
            ui.ctx.request_relayout();
        }

        ui.space(size.y + 12.0);
        ui.horizontal_centered(|ui| {
            let mut layer = second as usize;
            let r = ui.add(Segmented::new(&mut layer, &["Standard", "Second layer"]).width(280.0));
            ui.ctx.access_label(r.id, "Layer");
            if (layer == 1) != self.second_layer {
                self.second_layer = layer == 1;
                self.picking = None;
            }
        });
        ui.horizontal_centered(|ui| {
            ui.caption("Second layer actions work while you hold a button set to Second layer.");
        });
    }

    fn picker(&mut self, ui: &mut Ui) {
        let Some(i) = self.picking else {
            ui.spacing = 10.0;
            ui.subheading("Click a button on the mouse");
            ui.secondary(
                "Every label shows what that button does in this profile. Click one to choose from \
                 mouse, keyboard, DPI, media, profile, lighting and Windows actions.",
            );
            ui.space(6.0);
            ui.caption(&format!("Changed in {}", self.profile().name));
            let changed: Vec<(String, String)> = BASILISK
                .iter()
                .flat_map(|b| {
                    let p = self.profile();
                    let a = p.map.get(b.id).map(|a| (b.name.to_string(), a.clone()));
                    let h = p
                        .map
                        .get(&format!("hs:{}", b.id))
                        .map(|a| (format!("{} (second layer)", b.name), a.clone()));
                    a.into_iter().chain(h)
                })
                .collect();
            if changed.is_empty() {
                ui.secondary("All buttons do what they do out of the box.");
            }
            for (b, a) in changed {
                ui.horizontal(|ui| {
                    let w = ui.available_width() - 120.0;
                    ui.vertical(w, |ui| ui.label(&b));
                    ui.strong(&a);
                });
            }
            return;
        };
        let spot = &BASILISK[i];
        let second = self.second_layer;
        let current = self
            .pending
            .clone()
            .unwrap_or_else(|| self.profile().action(spot, second));
        ui.spacing = 10.0;
        ui.caption(if second { "Second layer" } else { "Standard" });
        ui.subheading(spot.name);
        let r = ui.add(
            TextEdit::new(&mut self.query)
                .hint("Search actions, keys, apps")
                .search()
                .width(ui.available_width()),
        );
        ui.ctx.access_label(r.id, "Search actions");

        let list_h = ui.available_height() - 58.0;
        let q = self.query.trim().to_lowercase();
        let mut chosen = None;
        ui.horizontal(|ui| {
            if q.is_empty() {
                ui.vertical(112.0, |ui| {
                    ScrollArea::new().id("cats").height(list_h).show(ui, |ui| {
                        ui.spacing = 2.0;
                        for (c, cat) in CATEGORIES.iter().enumerate() {
                            if select_row(ui, cat.name, c == self.category, 112.0, 30.0, 13.0)
                                .clicked()
                            {
                                self.category = c;
                            }
                        }
                    });
                });
            }
            let w = ui.available_width();
            ui.vertical(w, |ui| {
                ScrollArea::new()
                    .id("actions")
                    .height(list_h)
                    .show(ui, |ui| {
                        ui.spacing = 2.0;
                        let mut any = false;
                        for (c, cat) in CATEGORIES.iter().enumerate() {
                            let show_cat = if q.is_empty() {
                                c == self.category
                            } else {
                                true
                            };
                            if !show_cat {
                                continue;
                            }
                            let extra: Vec<String> = if cat.name == "Profiles" {
                                self.profiles
                                    .iter()
                                    .map(|p| format!("Switch to {}", p.name))
                                    .collect()
                            } else {
                                vec![]
                            };
                            let actions = cat.actions.iter().map(|a| a.to_string()).chain(extra);
                            for a in actions {
                                if !q.is_empty()
                                    && !a.to_lowercase().contains(&q)
                                    && !cat.name.to_lowercase().contains(&q)
                                {
                                    continue;
                                }
                                any = true;
                                let label = if q.is_empty() {
                                    a.clone()
                                } else {
                                    format!("{a}   ·   {}", cat.name)
                                };
                                if select_row(ui, &label, a == current, w - 14.0, 34.0, 14.0)
                                    .clicked()
                                {
                                    chosen = Some(a);
                                }
                            }
                        }
                        if !any {
                            ui.secondary("Nothing matches.");
                        }
                    });
            });
        });
        if let Some(a) = chosen {
            self.pending = Some(a);
        }
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 10.0) / 2.0;
            if ui.add(Button::new("Cancel").width(w)).clicked() {
                self.picking = None;
                self.pending = None;
                self.query.clear();
            }
            if ui.add(Button::new("Save").prominent().width(w)).clicked() {
                if let Some(a) = self.pending.take() {
                    let name = self.profile().name.clone();
                    let on_mouse = self.slots.contains(&Some(self.current));
                    self.profiles[self.current].set_action(spot, second, &a);
                    let where_ = if on_mouse { " and the mouse" } else { "" };
                    ui.ctx
                        .toast(Some(Icon::Check), format!("Saved to {name}{where_}"));
                }
                self.picking = None;
                self.query.clear();
            }
        });
    }

    // ------------------------------------------------------------ other tabs

    fn performance(&mut self, ui: &mut Ui) {
        let accent = self.accent();
        let p = &mut self.profiles[self.current];
        ui.spacing = 16.0;
        section(ui, "DPI stages", |ui| {
            ui.secondary(
                "The DPI button steps through these. Click one to make it the current stage.",
            );
            ui.horizontal(|ui| {
                ui.spacing = 10.0;
                for (i, dpi) in p.stages.clone().iter().enumerate() {
                    let r = ui.allocate_response(vec2(104.0, 84.0), Sense::Click);
                    ui.ctx.focusable(r.id);
                    if let Some(n) =
                        ui.access(r.id, rust_glass::accessibility::Role::RadioButton, r.rect)
                    {
                        n.label(format!("Stage {}: {dpi} DPI", i + 1))
                            .selected(p.active == i);
                    }
                    let on = p.active == i;
                    let fill = if on {
                        accent.alpha(0.22)
                    } else {
                        ui.surface.fill_color()
                    };
                    let big = layout(ui, &dpi.to_string(), 20.0, Weight::Semibold);
                    let small = layout(ui, if on { "Current" } else { "" }, 12.0, Weight::Regular);
                    let mut pt = ui.painter();
                    pt.fill(r.rect, Corner::Radius(12.0), fill);
                    if on {
                        pt.stroke(r.rect, Corner::Radius(12.0), 1.5, accent);
                    }
                    let dot = rect(r.rect.min.x + 12.0, r.rect.min.y + 12.0, 10.0, 10.0);
                    pt.fill(dot, Corner::Capsule, Color::hex(STAGE_COLORS[i % 5]));
                    pt.text(vec2(r.rect.min.x + 12.0, r.rect.min.y + 32.0), &big, TEXT);
                    pt.text(vec2(r.rect.min.x + 12.0, r.rect.min.y + 60.0), &small, DIM);
                    ui.focus_ring(r.id, r.rect, Corner::Radius(12.0));
                    if r.clicked {
                        p.active = i;
                    }
                }
            });
        });
        section(ui, "Sensor", |ui| {
            row_with(ui, "Polling rate", 380.0, |ui| {
                let rates = [125, 500, 1000, 2000, 4000];
                let mut i = rates.iter().position(|r| *r == p.polling).unwrap_or(2);
                ui.add(
                    Segmented::new(&mut i, &["125", "500", "1000", "2000", "4000 Hz"]).width(380.0),
                );
                p.polling = rates[i];
            });
            ui.separator();
            row_with(ui, "Scroll wheel", 220.0, |ui| {
                let mut i = p.free_spin as usize;
                ui.add(Segmented::new(&mut i, &["Tactile", "Free-spin"]).width(220.0));
                p.free_spin = i == 1;
            });
            ui.separator();
            SettingsRow::new("Smart reel").show(ui, |ui| {
                ui.add(Toggle::new(&mut p.smart_reel));
            });
        });
    }

    fn lighting(&mut self, ui: &mut Ui) {
        let name = self.profile().name.clone();
        let p = &mut self.profiles[self.current];
        ui.spacing = 16.0;
        ui.secondary(&format!(
            "Saved in the {name} profile, so switching profile switches the light too."
        ));
        section(ui, "Lighting", |ui| {
            row_with(ui, "Effect", 440.0, |ui| {
                let mut i = Effect::ALL.iter().position(|e| *e == p.effect).unwrap_or(0);
                ui.add(Segmented::new(&mut i, &Effect::NAMES).width(440.0));
                p.effect = Effect::ALL[i];
            });
            ui.separator();
            ui.strong("Colour");
            ui.horizontal(|ui| {
                ui.spacing = 10.0;
                for hex in SWATCHES {
                    let r = ui.allocate_response(vec2(30.0, 30.0), Sense::Click);
                    ui.ctx.focusable(r.id);
                    if let Some(n) =
                        ui.access(r.id, rust_glass::accessibility::Role::RadioButton, r.rect)
                    {
                        n.label(format!("Colour #{hex:06X}"))
                            .selected(p.color == hex);
                    }
                    let on = p.color == hex;
                    let mut pt = ui.painter();
                    if on {
                        pt.stroke(r.rect.expand(3.5), Corner::Capsule, 2.0, TEXT);
                    }
                    pt.fill(r.rect, Corner::Capsule, Color::hex(hex));
                    ui.focus_ring(r.id, r.rect.expand(4.0), Corner::Capsule);
                    if r.clicked {
                        p.color = hex;
                    }
                }
                ui.space(6.0);
                let mut c = Color::hex(p.color);
                if ui.color_picker(&mut c).changed() {
                    p.color = c.to_hex() & 0xFF_FFFF;
                }
            });
            ui.separator();
            SettingsRow::new("Brightness").show(ui, |ui| {
                ui.strong(&format!("{} %", p.brightness.round() as i64));
            });
            let r = ui.add(
                Slider::new(&mut p.brightness, 0.0..=100.0)
                    .step(1.0)
                    .width(ui.available_width()),
            );
            ui.ctx.access_label(r.id, "Brightness");
        });
    }

    fn power(&mut self, ui: &mut Ui) {
        ui.spacing = 16.0;
        section(ui, "Power", |ui| {
            row_with(ui, "Sleep after", 400.0, |ui| {
                ui.add(
                    Segmented::new(
                        &mut self.sleep,
                        &["1 min", "2 min", "5 min", "10 min", "15 min"],
                    )
                    .width(400.0),
                );
            });
        });
        ui.caption("Power settings are a placeholder in this step.");
    }

    fn device(&mut self, ui: &mut Ui) {
        ui.spacing = 16.0;
        let mut names: Vec<String> = vec!["Not used".into()];
        names.extend(self.profiles.iter().map(|p| p.name.clone()));
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        section(ui, "Saved on the mouse", |ui| {
            ui.secondary(
                "The mouse has 4 memory slots. Put a profile in a slot to use it on any PC, even without \
                 OpenPeriph. The bottom button steps through filled slots.",
            );
            for (s, slot) in self.slots.iter_mut().enumerate() {
                ui.separator();
                SettingsRow::new(&format!("Slot {}", s + 1))
                    .icon(Icon::Drop, Color::hex(SLOT_COLORS[s]))
                    .show(ui, |ui| {
                        let mut i = slot.map_or(0, |p| p + 1);
                        ComboBox::new(&mut i, &refs).width(240.0).show(ui);
                        *slot = i.checked_sub(1);
                    });
            }
        });
        section(ui, "Firmware", |ui| {
            SettingsRow::new("Up to date").show(ui, |ui| {
                ui.button("Check again");
            });
        });
    }

    // ------------------------------------------------------------ import

    fn import_dialog(&mut self, ctx: &mut Context) {
        let mut open = self.import_open;
        let mut done = false;
        let mut cancel = false;
        modal(ctx, Id::new("import"), &mut open, 540.0, |ui| {
            ui.spacing = 12.0;
            ui.subheading("Import from Razer Synapse");
            if let Some(e) = &self.import_error {
                ui.secondary(e);
                if ui.button("Close").clicked() {
                    cancel = true;
                }
                return;
            }
            let Some(p) = &mut self.import else { return };
            ui.secondary(&format!("Found in {}", p.file));
            for (imp, on) in &mut p.rows {
                ui.card(|ui| {
                    ui.spacing = 4.0;
                    ui.checkbox(on, &imp.profile.name);
                    ui.caption(&imp.summary);
                });
            }
            ui.caption(
                "DPI stages, buttons, lighting and on-board slots come across. Macros come later.",
            );
            let n = p.rows.iter().filter(|(_, on)| *on).count();
            ui.horizontal_right(|ui| {
                let label = if n == 1 {
                    "Import 1 profile".to_string()
                } else {
                    format!("Import {n} profiles")
                };
                if ui.add(Button::new(&label).prominent()).clicked() {
                    done = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if done {
            self.finish_import(ctx);
            open = false;
        }
        if cancel {
            self.import = None;
            open = false;
        }
        self.import_open = open;
    }
}

// ---------------------------------------------------------------- helpers

fn key(b: &ButtonSpot, second: bool) -> String {
    if second {
        format!("hs:{}", b.id)
    } else {
        b.id.to_string()
    }
}

fn category_of(action: &str) -> usize {
    CATEGORIES
        .iter()
        .position(|c| c.actions.contains(&action))
        .unwrap_or(1)
}

fn layout(ui: &mut Ui, text: &str, size: f32, weight: Weight) -> Rc<TextLayout> {
    ui.layout_text(text, &TextStyle::new(size).weight(weight))
}

/// A row in a list that shows whether it is picked.
fn select_row(ui: &mut Ui, label: &str, on: bool, w: f32, h: f32, size: f32) -> Response {
    let r = ui.allocate_response(vec2(w, h), Sense::Click);
    ui.ctx.focusable(r.id);
    if let Some(n) = ui.access(r.id, rust_glass::accessibility::Role::RadioButton, r.rect) {
        n.label(label).selected(on);
    }
    let accent = ui.ctx.theme.accent;
    let l = layout(
        ui,
        label,
        size,
        if on {
            Weight::Semibold
        } else {
            Weight::Regular
        },
    );
    let hover = ui.surface.fill_color();
    let mut p = ui.painter();
    if on {
        p.fill(r.rect, Corner::Radius(9.0), accent.alpha(0.28));
        p.stroke(r.rect, Corner::Radius(9.0), 1.0, accent.alpha(0.9));
    } else if r.hovered {
        p.fill(r.rect, Corner::Radius(9.0), hover);
    }
    p.text(
        vec2(r.rect.min.x + 10.0, r.rect.center().y - l.size.y * 0.5),
        &l,
        if on { TEXT } else { TEXT.lerp(DIM, 0.2) },
    );
    ui.focus_ring(r.id, r.rect, Corner::Radius(9.0));
    r
}

/// A label at the start of a row and a control of fixed width at its end.
/// (`SettingsRow` sizes its end from the previous frame, which a segmented
/// control that takes the width it is given never grows out of.)
fn row_with(ui: &mut Ui, label: &str, w: f32, f: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        let lw = (ui.available_width() - w - 12.0).max(60.0);
        ui.vertical(lw, |ui| {
            ui.label(label);
        });
        f(ui);
    });
}

fn chip_label(ui: &mut Ui, text: &str) {
    let l = layout(ui, text, 12.0, Weight::Medium);
    let r = ui.allocate(l.size + vec2(22.0, 12.0));
    let mut p = ui.painter();
    p.fill(r, Corner::Capsule, Color::white(0.07));
    p.text_centered(r, &l, DIM, 1.0);
}

/// What a rail entry draws in its circle.
#[derive(Clone, Copy)]
enum Glyph {
    Home,
    Mouse,
    Headset,
    Keyboard,
    Monitor,
}

fn glyph_for(kind: &str) -> Glyph {
    match kind {
        "Headset" => Glyph::Headset,
        "Keyboard" => Glyph::Keyboard,
        "Mouse" => Glyph::Mouse,
        _ => Glyph::Monitor,
    }
}

/// Small line glyphs; rust-glass has no mouse, headset or monitor icon.
fn draw_glyph(p: &mut rust_glass::Painter, c: Vec2, g: Glyph, color: Color) {
    use std::f32::consts::PI;
    match g {
        Glyph::Home => p.icon(c, 17.0, Icon::Home, color),
        Glyph::Keyboard => p.icon(c, 17.0, Icon::Keyboard, color),
        Glyph::Mouse => {
            p.stroke(
                Rect::from_center_size(c, vec2(11.0, 16.0)),
                Corner::Capsule,
                1.5,
                color,
            );
            p.line(c + vec2(0.0, -6.0), c + vec2(0.0, -2.5), 1.5, color);
        }
        Glyph::Headset => {
            p.arc(c + vec2(0.0, 1.0), 7.0, 1.5, PI, PI, color, color);
            for x in [-7.0, 7.0] {
                p.fill(
                    Rect::from_center_size(c + vec2(x, 3.5), vec2(3.5, 7.0)),
                    Corner::Radius(1.5),
                    color,
                );
            }
        }
        Glyph::Monitor => {
            p.stroke(
                Rect::from_center_size(c + vec2(0.0, -2.0), vec2(16.0, 11.0)),
                Corner::Radius(2.5),
                1.5,
                color,
            );
            p.line(c + vec2(0.0, 3.5), c + vec2(0.0, 6.5), 1.5, color);
            p.line(c + vec2(-4.0, 6.5), c + vec2(4.0, 6.5), 1.5, color);
        }
    }
}

/// The icon rail: Home, then one round icon per device with a battery ring
/// on wireless ones, and Settings at the bottom. Names show on hover.
fn rail(ui: &mut Ui, side: Rect, accent: Color, nav: &mut usize) {
    use std::f32::consts::{FRAC_PI_2, TAU};
    let cx = side.center().x;
    let logo = Rect::from_center_size(vec2(cx, side.min.y + 30.0), vec2(20.0, 20.0));
    ui.painter()
        .shadow(logo, Corner::Radius(6.0), 10.0, accent.alpha(0.8));
    ui.painter().fill(logo, Corner::Radius(6.0), accent);

    let entries: Vec<(Glyph, &str, Option<f32>)> = [
        (Glyph::Home, "Home", None),
        (Glyph::Mouse, "Basilisk V3 Pro", Some(0.82)),
    ]
    .into_iter()
    .chain(
        OTHERS
            .iter()
            .map(|d| (glyph_for(d.kind), d.name, d.battery)),
    )
    .collect();

    let mut y = side.min.y + 74.0;
    for (i, (glyph, name, battery)) in entries.iter().enumerate() {
        let tile = Rect::from_center_size(vec2(cx, y), vec2(56.0, 56.0));
        let c = tile.center();
        let id = ui.make_id(("rail", i));
        let r = ui.interact(id, tile, Sense::Click);
        ui.ctx.focusable(r.id);
        if let Some(n) = ui.access(r.id, rust_glass::accessibility::Role::Button, tile) {
            n.label(name.to_string());
        }
        let on = *nav == i;
        let mut p = ui.painter();
        if on {
            p.fill(tile, Corner::Radius(16.0), Color::white(0.09));
            p.stroke(tile, Corner::Radius(16.0), 1.0, Color::white(0.08));
        } else if r.hovered {
            p.fill(tile, Corner::Radius(16.0), Color::white(0.05));
        }
        if i > 0 {
            p.arc(
                c,
                19.0,
                2.0,
                0.0,
                TAU,
                Color::white(0.12),
                Color::white(0.12),
            );
        }
        if let Some(level) = battery {
            let ring = if *level < 0.2 {
                Color::hex(0xF59E0B)
            } else {
                Color::hex(0x22C55E)
            };
            p.arc(c, 19.0, 3.0, -FRAC_PI_2, level * TAU, ring, ring);
        }
        let ink = if on || r.hovered { TEXT } else { DIM };
        draw_glyph(&mut p, c, *glyph, ink);
        if r.hovered {
            let tip = match battery {
                Some(l) => format!("{name} · {:.0} %", l * 100.0),
                None => name.to_string(),
            };
            rust_glass::widgets::popup::tooltip(ui.ctx, id, tile, &tip);
        }
        if r.clicked() {
            *nav = i;
        }
        y += if i == 0 { 72.0 } else { 64.0 };
    }

    let gear = Rect::from_center_size(vec2(cx, side.max.y - 36.0), vec2(48.0, 48.0));
    let id = ui.make_id("rail-settings");
    let r = ui.interact(id, gear, Sense::Click);
    if r.hovered {
        ui.painter()
            .fill(gear, Corner::Radius(14.0), Color::white(0.05));
        rust_glass::widgets::popup::tooltip(ui.ctx, id, gear, "Settings");
    }
    ui.painter().icon(
        gear.center(),
        18.0,
        Icon::Gear,
        if r.hovered { TEXT } else { DIM },
    );
}

/// A dark backdrop lit in the profile's colour, for the glass to bend.
fn backdrop(ctx: &mut Context, screen: Rect, accent: Color) {
    let mut bg = ctx.background();
    bg.fill(screen.expand(64.0), 0.0, BG);
    let a = Rect::from_center_size(
        vec2(screen.width() * 0.7, screen.height() * 0.12),
        vec2(420.0, 260.0),
    );
    bg.shadow(a, Corner::Capsule, 280.0, accent.alpha(0.5));
    let b = Rect::from_center_size(
        vec2(screen.width() * 0.08, screen.height() * 0.95),
        vec2(320.0, 240.0),
    );
    bg.shadow(b, Corner::Capsule, 240.0, Color::hex(0x4F5BD5).alpha(0.4));
    let c = Rect::from_center_size(
        vec2(screen.width() * 0.45, screen.height() * 0.62),
        vec2(300.0, 260.0),
    );
    bg.shadow(c, Corner::Capsule, 260.0, accent.alpha(0.18));
}

fn decode_png(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut dec = png::Decoder::new(bytes);
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    if info.color_type != png::ColorType::Rgba {
        return None;
    }
    Some((info.width, info.height, buf))
}

// ---------------------------------------------------------------- shots

/// Renders the main states to PNG in `dir`.
pub fn shots(mut app: Window, dir: &str) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let (w, h) = (1280u32, 800u32);
    let had_import = app.import_open;
    app.import_open = false;
    let mut hl = Headless::new(w, h, 1.0)?;
    app.setup(&mut hl.ctx);

    let shot = |hl: &mut Headless, app: &mut Window, name: &str| -> Result<(), String> {
        hl.settle(app, 2.0);
        save(hl, &format!("{dir}/{name}.png"), w, h)
    };

    shot(&mut hl, &mut app, "1-buttons")?;

    // Pick an action the way a person would: the clutch label, Keyboard,
    // Left Ctrl, then Save.
    let click = |hl: &mut Headless, app: &mut Window, at: Vec2| {
        hl.step(app, 1.0 / 60.0, &[Event::PointerMoved(at)]);
        hl.step(app, 1.0 / 60.0, &[Event::PointerDown]);
        hl.step(app, 1.0 / 60.0, &[Event::PointerUp]);
        hl.settle(app, 1.0);
    };
    click(&mut hl, &mut app, vec2(342.0, 334.0));
    click(&mut hl, &mut app, vec2(1000.0, 358.0));
    click(&mut hl, &mut app, vec2(1150.0, 296.0));
    shot(&mut hl, &mut app, "2-picker")?;
    click(&mut hl, &mut app, vec2(1176.0, 750.0));
    shot(&mut hl, &mut app, "2b-saved")?;
    let spot = &BASILISK[4];
    if app.profile().action(spot, false) != "Left Ctrl" {
        return Err("picking Left Ctrl for the clutch didn't stick".into());
    }
    app.profiles[0].map.clear();

    // The profile menu, opened with a click.
    let c = app.menu_at.center();
    hl.step(&mut app, 1.0 / 60.0, &[Event::PointerMoved(c)]);
    hl.step(&mut app, 1.0 / 60.0, &[Event::PointerDown]);
    hl.step(&mut app, 1.0 / 60.0, &[Event::PointerUp]);
    shot(&mut hl, &mut app, "3-profile-menu")?;
    hl.step(
        &mut app,
        1.0 / 60.0,
        &[Event::Key(rust_glass::input::Key::Escape)],
    );
    hl.step(&mut app, 1.0 / 60.0, &[Event::PointerMoved(vec2(5.0, 5.0))]);

    if had_import {
        app.import_open = true;
        shot(&mut hl, &mut app, "4-import")?;
        app.finish_import(&mut hl.ctx);
        app.import_open = false;
        shot(&mut hl, &mut app, "5-imported")?;
    }

    app.tab = 1;
    shot(&mut hl, &mut app, "6-performance")?;
    app.tab = 2;
    shot(&mut hl, &mut app, "7-lighting")?;
    app.tab = 4;
    shot(&mut hl, &mut app, "8-device")?;
    app.tab = 0;
    app.nav = 0;
    shot(&mut hl, &mut app, "9-home")?;
    Ok(())
}

fn save(hl: &Headless, path: &str, w: u32, h: u32) -> Result<(), String> {
    let px = hl.pixels();
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&px).map_err(|e| e.to_string())?;
    println!("{path}");
    Ok(())
}
