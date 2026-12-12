//! Lighting across zones and devices (DESIGN.md › Lighting).
//!
//! Modules mark their lighting settings with a role (effect, colour,
//! brightness); the zone is the setting's section. From that alone:
//!
//! - a device with several zones gets one "Lighting" section whose
//!   "All zones" rows write to every zone, with today's per-zone rows under
//!   "Customise each zone" ([`combine`]);
//! - the sidebar's "Lighting" page sets one effect and colour on every device
//!   that follows it ([`page`], [`set_all`]). Effects are matched by their
//!   common names ([`lighting::common_effect`]), never by vendor.
//!
//! Rows are still the generic `SettingKind` rows from [`model::setting_data`].

use openperiph_ipc::lighting::{common_effect, option_for, Effect};
use openperiph_ipc::{
    AllLighting, DeviceSummary, LightingRole, Request, Setting, SettingKind, SettingState, Value,
};
use slint::{ModelRc, SharedString, VecModel};

use crate::model::{self, RowState};
use crate::{SectionData, SettingData, ZoneData};

/// Device id of the rows on the Lighting page.
pub const ALL_DEVICES: &str = "@all-lighting";
/// Setting ids of the Lighting page's Effect and Colour rows.
pub const ALL_EFFECT: &str = "effect";
pub const ALL_COLOR: &str = "color";

/// Setting id of an "All zones" row.
pub fn all_id(role: LightingRole) -> &'static str {
    match role {
        LightingRole::Effect => "@lighting:effect",
        LightingRole::Color => "@lighting:color",
        LightingRole::Brightness => "@lighting:brightness",
    }
}

/// The role an "All zones" row id stands for.
pub fn all_role(id: &str) -> Option<LightingRole> {
    [
        LightingRole::Effect,
        LightingRole::Color,
        LightingRole::Brightness,
    ]
    .into_iter()
    .find(|r| all_id(*r) == id)
}

fn ss(s: impl AsRef<str>) -> SharedString {
    SharedString::from(s.as_ref())
}

/// One zone: its section and its role settings.
#[derive(Debug)]
pub struct Zone<'a> {
    pub section: &'a str,
    pub parts: Vec<(LightingRole, &'a SettingState)>,
}

/// The device's lighting zones, in the order their sections appear.
pub fn zones(states: &[SettingState]) -> Vec<Zone<'_>> {
    let mut out: Vec<Zone> = Vec::new();
    for st in states {
        let Some(role) = st.setting.lighting else {
            continue;
        };
        let section = st.setting.section.as_str();
        match out.iter_mut().find(|z| z.section == section) {
            Some(z) => z.parts.push((role, st)),
            None => out.push(Zone {
                section,
                parts: vec![(role, st)],
            }),
        }
    }
    out
}

/// The colour the device's lighting shows (the Glass backdrop): its first
/// lit zone's colour. `None` when no zone is lit with a colour.
pub fn glow(states: &[SettingState]) -> Option<[u8; 3]> {
    zones(states).iter().find_map(|z| glow_of(&z.parts))
}

/// The lit zones with their colours (the hero's chips and the backdrop's
/// glows), in section order.
pub fn lit_zones(states: &[SettingState]) -> Vec<(String, [u8; 3])> {
    zones(states)
        .iter()
        .filter_map(|z| glow_of(&z.parts).map(|c| (z.section.to_string(), c)))
        .collect()
}

/// One zone's colour, unless its effect is Off.
fn glow_of(parts: &[(LightingRole, &SettingState)]) -> Option<[u8; 3]> {
    let off = parts.iter().any(|(role, st)| {
        *role == LightingRole::Effect
            && matches!(&st.value, Some(Value::Text(t)) if t.eq_ignore_ascii_case("off"))
    });
    if off {
        return None;
    }
    parts.iter().find_map(|(role, st)| match (role, &st.value) {
        (LightingRole::Color, Some(Value::Color(c))) => Some(*c),
        _ => None,
    })
}

fn with_role<'a>(zones: &[Zone<'a>], role: LightingRole) -> Vec<&'a SettingState> {
    zones
        .iter()
        .flat_map(|z| z.parts.iter().filter(|p| p.0 == role).map(|p| p.1))
        .collect()
}

/// The same value everywhere, or `None` (mixed or unknown).
fn uniform(states: &[&SettingState]) -> Option<Value> {
    let first = states.first()?.value.clone()?;
    states
        .iter()
        .all(|s| s.value.as_ref() == Some(&first))
        .then_some(first)
}

/// One "All zones" row: a synthetic setting and whether the zones differ.
#[derive(Debug, Clone)]
pub struct AllRow {
    pub state: SettingState,
    pub mixed: bool,
    /// The zone settings it writes to.
    pub targets: Vec<String>,
}

/// The "All zones" rows of a device with two or more zones: Effect (the
/// effects every zone has), Colour (while a zone shows its colour) and
/// Brightness (when every zone has the same range).
pub fn all_rows(states: &[SettingState]) -> Vec<AllRow> {
    let zs = zones(states);
    if zs.len() < 2 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let ids = |v: &[&SettingState]| v.iter().map(|s| s.setting.id.clone()).collect();

    let effects = with_role(&zs, LightingRole::Effect);
    let mut options: Option<Vec<String>> = None;
    for e in &effects {
        let SettingKind::Choice(o) = &e.setting.kind else {
            options = None;
            break;
        };
        options = Some(match options {
            None => o.clone(),
            Some(prev) => prev.into_iter().filter(|x| o.contains(x)).collect(),
        });
    }
    if let Some(options) = options.filter(|o| !o.is_empty()) {
        let value = uniform(&effects);
        out.push(AllRow {
            mixed: value.is_none(),
            state: synthetic(
                LightingRole::Effect,
                "Effect",
                SettingKind::Choice(options),
                value,
                effects[0],
            ),
            targets: ids(&effects),
        });
    }

    let colors = with_role(&zs, LightingRole::Color);
    if !colors.is_empty()
        && colors.iter().any(|c| model::shown(states, c))
        && colors.iter().all(|c| c.setting.kind == SettingKind::Color)
    {
        // Hidden colours (under Off, Spectrum) don't make it "Mixed".
        let shown: Vec<&SettingState> = colors
            .iter()
            .copied()
            .filter(|c| model::shown(states, c))
            .collect();
        let value = uniform(&shown);
        out.push(AllRow {
            mixed: value.is_none(),
            state: synthetic(
                LightingRole::Color,
                "Colour",
                SettingKind::Color,
                value,
                colors[0],
            ),
            targets: ids(&colors),
        });
    }

    let lights = with_role(&zs, LightingRole::Brightness);
    let same_range = lights
        .windows(2)
        .all(|w| w[0].setting.kind == w[1].setting.kind);
    if !lights.is_empty()
        && same_range
        && matches!(lights[0].setting.kind, SettingKind::Range { .. })
    {
        let value = uniform(&lights);
        let shown = value.clone().or_else(|| lights[0].value.clone());
        let mut row = AllRow {
            mixed: value.is_none(),
            state: synthetic(
                LightingRole::Brightness,
                "Brightness",
                lights[0].setting.kind.clone(),
                shown,
                lights[0],
            ),
            targets: ids(&lights),
        };
        row.state.setting.unit = lights[0].setting.unit.clone();
        out.push(row);
    }
    out
}

fn synthetic(
    role: LightingRole,
    label: &str,
    kind: SettingKind,
    value: Option<Value>,
    like: &SettingState,
) -> SettingState {
    SettingState {
        setting: Setting {
            icon: like.setting.icon.clone(),
            lighting: Some(role),
            // A mixed value isn't a failed read.
            write_only: true,
            ..Setting::new(all_id(role), label, kind)
        },
        value,
        error: None,
    }
}

/// The zone settings an "All zones" row writes to (empty for other ids).
pub fn targets(states: &[SettingState], id: &str) -> Vec<String> {
    all_rows(states)
        .into_iter()
        .find(|r| r.state.setting.id == id)
        .map(|r| r.targets)
        .unwrap_or_default()
}

/// The option at `index` of the "All zones" effect.
pub fn all_choice(states: &[SettingState], id: &str, index: usize) -> Option<String> {
    let row = all_rows(states)
        .into_iter()
        .find(|r| r.state.setting.id == id)?;
    match row.state.setting.kind {
        SettingKind::Choice(o) => o.get(index).cloned(),
        _ => None,
    }
}

/// The "All zones" rows as the UI shows them.
pub fn all_data(
    device: &str,
    states: &[SettingState],
    enabled: bool,
    rs: &RowState,
) -> Vec<SettingData> {
    all_rows(states)
        .into_iter()
        .map(|r| {
            let mut d = model::setting_data(device, &r.state, enabled, &RowState::default());
            d.pending = r.targets.iter().any(|t| rs.pending.contains(t));
            d.failed = ss(r
                .targets
                .iter()
                .find_map(|t| rs.failed.get(t))
                .map(String::as_str)
                .unwrap_or(""));
            d.description = ss(if r.mixed {
                "Mixed: the zones differ"
            } else {
                "All zones"
            });
            if r.mixed && d.kind == "color" {
                d.text = ss("Mixed");
                d.color = slint::Color::from_argb_u8(0, 0, 0, 0);
            }
            d
        })
        .collect()
}

/// "Logo lighting" → "Logo".
fn short(section: &str) -> &str {
    let lower = section.to_ascii_lowercase();
    match lower.strip_suffix(" lighting") {
        Some(rest) if !rest.trim().is_empty() => &section[..rest.len()],
        _ => section,
    }
}

/// "Logo, scroll wheel, underglow".
pub fn summary(sections: &[&str]) -> String {
    sections
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let s = short(s);
            if i == 0 {
                s.to_owned()
            } else {
                let mut c = s.chars();
                match c.next() {
                    // Keep acronyms ("RGB strip").
                    Some(f) if !c.clone().next().is_some_and(|n| n.is_uppercase()) => {
                        f.to_lowercase().chain(c).collect()
                    }
                    _ => s.to_owned(),
                }
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Replace a device's zone sections by one "Lighting" section, at the place
/// of the first. Devices with one zone keep it as it is.
pub fn combine(
    device: &DeviceSummary,
    states: &[SettingState],
    sections: Vec<SectionData>,
    enabled: bool,
    rs: &RowState,
) -> Vec<SectionData> {
    let zs = zones(states);
    if zs.len() < 2 {
        return sections;
    }
    let names: Vec<&str> = zs.iter().map(|z| z.section).collect();
    let rows = all_data(&device.id, states, enabled, rs);
    let mixed = all_rows(states).iter().any(|r| r.mixed);
    let mut out = Vec::new();
    let mut zones_data = Vec::new();
    let mut at = None;
    let mut foot = SharedString::default();
    for s in sections {
        if names.contains(&s.title.as_str()) {
            at.get_or_insert(out.len());
            if foot.is_empty() {
                foot = s.foot.clone();
            }
            let dot = zs
                .iter()
                .find(|z| z.section == s.title.as_str())
                .and_then(|z| glow_of(&z.parts));
            zones_data.push(ZoneData {
                title: ss(short(&s.title)),
                rows: s.rows,
                more: s.more,
                has_color: dot.is_some(),
                color: dot
                    .map(|[r, g, b]| slint::Color::from_rgb_u8(r, g, b))
                    .unwrap_or_default(),
            });
        } else {
            out.push(s);
        }
    }
    let lighting = SectionData {
        title: ss("Lighting"),
        rows: ModelRc::new(VecModel::from(rows)),
        more: ModelRc::new(VecModel::from(Vec::<SettingData>::new())),
        foot,
        zones: ModelRc::new(VecModel::from(zones_data)),
        zones_open: rs.advanced.get(&device.id).copied().unwrap_or(mixed),
        zones_mixed: mixed,
        zones_summary: ss(summary(&names)),
        ..Default::default()
    };
    out.insert(at.unwrap_or(out.len()), lighting);
    out
}

// ---------------------------------------------------------------------------
// One lighting for every device
// ---------------------------------------------------------------------------

/// The common effects, in the order the page lists them.
const EFFECTS: [Effect; 4] = [
    Effect::Off,
    Effect::Static,
    Effect::Breathing,
    Effect::Spectrum,
];

fn effect_options(d: &DeviceSummary) -> Vec<&[String]> {
    d.lighting
        .iter()
        .filter(|s| s.lighting == Some(LightingRole::Effect))
        .filter_map(|s| match &s.kind {
            SettingKind::Choice(o) => Some(o.as_slice()),
            _ => None,
        })
        .collect()
}

/// Whether every effect setting of `d` offers `e`.
fn offers(d: &DeviceSummary, e: Effect) -> bool {
    let opts = effect_options(d);
    !opts.is_empty() && opts.iter().all(|o| option_for(o, e).is_some())
}

/// Devices the Lighting page lists: those with lighting roles.
pub fn lit(devices: &[DeviceSummary]) -> Vec<&DeviceSummary> {
    devices.iter().filter(|d| !d.lighting.is_empty()).collect()
}

/// Common effects at least one listed device has.
pub fn page_effects(devices: &[DeviceSummary]) -> Vec<Effect> {
    EFFECTS
        .into_iter()
        .filter(|e| lit(devices).iter().any(|d| offers(d, *e)))
        .collect()
}

fn chosen_effect(c: &AllLighting) -> Option<Effect> {
    EFFECTS.into_iter().find(|e| e.name() == c.effect)
}

fn chosen_color(c: &AllLighting) -> [u8; 3] {
    openperiph_ipc::parse_color(&c.color).unwrap_or([255, 255, 255])
}

/// The Lighting page: its Effect and Colour rows, one switch per device,
/// and a note naming followers that lack the chosen effect.
pub fn page(
    c: &AllLighting,
    devices: &[DeviceSummary],
    rs: &RowState,
) -> (Vec<SettingData>, Vec<SettingData>, String) {
    let effects = page_effects(devices);
    let effect = chosen_effect(c);
    let mut all = Vec::new();
    if !effects.is_empty() {
        let names: Vec<String> = effects.iter().map(|e| e.name().to_owned()).collect();
        let st = SettingState {
            setting: Setting {
                write_only: true,
                icon: Some("zap".into()),
                ..Setting::new(ALL_EFFECT, "Effect", SettingKind::Choice(names))
            },
            value: effect.map(|e| Value::Text(e.name().into())),
            error: None,
        };
        let mut d = model::setting_data(ALL_DEVICES, &st, true, rs);
        if effect.is_none() {
            d.description = ss("Choose one to light every device the same way");
        }
        all.push(d);
    }
    if effect.is_none_or(|e| e.uses_color()) {
        let st = SettingState {
            setting: Setting {
                write_only: true,
                icon: Some("contrast".into()),
                ..Setting::new(ALL_COLOR, "Colour", SettingKind::Color)
            },
            value: Some(Value::Color(chosen_color(c))),
            error: None,
        };
        let mut d = model::setting_data(ALL_DEVICES, &st, true, rs);
        // Nothing chosen yet: don't pretend the devices are white.
        if c.color.is_empty() {
            d.text = ss("Not set");
            d.color = slint::Color::from_argb_u8(0, 0, 0, 0);
            d.has_value = false;
        }
        all.push(d);
    }
    let mut missing = Vec::new();
    let rows = lit(devices)
        .into_iter()
        .map(|d| {
            let follows = c.follows(&d.id);
            if let Some(e) = effect {
                if follows && !offers(d, e) {
                    missing.push(d.name.clone());
                }
            }
            let st = SettingState {
                setting: Setting {
                    write_only: true,
                    description: Some(
                        if follows {
                            "Follows all-device lighting"
                        } else {
                            "Own lighting"
                        }
                        .into(),
                    ),
                    ..Setting::new(&d.id, &d.name, SettingKind::Toggle)
                },
                value: Some(Value::Bool(follows)),
                error: None,
            };
            model::setting_data(ALL_DEVICES, &st, !d.offline, rs)
        })
        .collect();
    let note = match (effect, missing.len()) {
        (_, 0) => String::new(),
        (Some(e), 1) => format!(
            "{} has no {} effect, so it keeps its own.",
            missing[0],
            e.name()
        ),
        (Some(e), _) => format!(
            "{} have no {} effect, so they keep their own.",
            missing.join(", "),
            e.name()
        ),
        _ => String::new(),
    };
    (all, rows, note)
}

/// The writes that give `d` the all-device lighting: each effect setting
/// gets the option naming the chosen effect, each colour the colour (when
/// the effect shows one). Brightness is left alone.
pub fn writes(c: &AllLighting, d: &DeviceSummary) -> Vec<(String, Value)> {
    let effect = chosen_effect(c);
    let mut out = Vec::new();
    if let Some(e) = effect {
        if !offers(d, e) {
            return out;
        }
        for s in &d.lighting {
            if let (Some(LightingRole::Effect), SettingKind::Choice(o)) = (s.lighting, &s.kind) {
                if let Some(opt) = option_for(o, e) {
                    out.push((s.id.clone(), Value::Text(opt.clone())));
                }
            }
        }
    }
    if !c.color.is_empty() && effect.is_none_or(|e| e.uses_color()) {
        for s in &d.lighting {
            if s.lighting == Some(LightingRole::Color) && s.kind == SettingKind::Color {
                out.push((s.id.clone(), Value::Color(chosen_color(c))));
            }
        }
    }
    out
}

/// Apply a change on the Lighting page to the config: `id` is the Effect or
/// Colour row, or a device id (its switch). Returns the devices to write to.
pub fn change(
    c: &mut AllLighting,
    devices: &[DeviceSummary],
    id: &str,
    value: &Value,
) -> Vec<String> {
    match (id, value) {
        (ALL_EFFECT, Value::Text(t)) => {
            c.effect = common_effect(t)
                .map(|e| e.name().to_owned())
                .unwrap_or_default();
            followers(c, devices)
        }
        (ALL_COLOR, Value::Color(rgb)) => {
            c.color = model::hex(*rgb);
            followers(c, devices)
        }
        (device, Value::Bool(on)) => {
            c.follow.insert(device.to_owned(), *on);
            if *on {
                vec![device.to_owned()]
            } else {
                vec![]
            }
        }
        _ => vec![],
    }
}

fn followers(c: &AllLighting, devices: &[DeviceSummary]) -> Vec<String> {
    lit(devices)
        .into_iter()
        .filter(|d| c.follows(&d.id))
        .map(|d| d.id.clone())
        .collect()
}

/// The option at `index` of the Lighting page's Effect row.
pub fn page_choice(devices: &[DeviceSummary], index: usize) -> Option<String> {
    page_effects(devices)
        .get(index)
        .map(|e| e.name().to_owned())
}

/// A change made on a device page to its own lighting: the device stops
/// following the all-device lighting. Returns whether the config changed.
pub fn own_change(c: &mut AllLighting, device: &str) -> bool {
    if c.follows(device) && (!c.effect.is_empty() || !c.color.is_empty()) {
        c.follow.insert(device.to_owned(), false);
        true
    } else {
        false
    }
}

/// Whether setting `id` of the loaded states is lighting.
pub fn is_lighting(states: &[SettingState], id: &str) -> bool {
    all_role(id).is_some()
        || states
            .iter()
            .any(|s| s.setting.id == id && s.setting.lighting.is_some())
}

/// `Request::Set` for each write.
pub fn requests(device: &str, writes: Vec<(String, Value)>) -> Vec<Request> {
    writes
        .into_iter()
        .map(|(setting, value)| Request::Set {
            device: device.to_owned(),
            setting,
            value,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use openperiph_ipc::{DeviceKind, ShownWhen};
    use slint::Model;

    fn st(
        id: &str,
        section: &str,
        role: LightingRole,
        kind: SettingKind,
        v: Value,
    ) -> SettingState {
        SettingState {
            setting: Setting {
                section: section.into(),
                lighting: Some(role),
                ..Setting::new(id, id, kind)
            },
            value: Some(v),
            error: None,
        }
    }

    fn effects() -> SettingKind {
        SettingKind::Choice(
            ["Off", "Static", "Breathing", "Spectrum"]
                .map(String::from)
                .into(),
        )
    }

    /// Three zones like the Basilisk V3 Pro, each Static purple at 100 %.
    fn basilisk() -> Vec<SettingState> {
        let mut v = Vec::new();
        for z in ["logo", "scroll_wheel", "underglow"] {
            let sec = format!("{} lighting", z.replace('_', " "));
            let sec = sec[..1].to_uppercase() + &sec[1..];
            v.push(st(
                &format!("{z}_effect"),
                &sec,
                LightingRole::Effect,
                effects(),
                Value::Text("Static".into()),
            ));
            let mut c = st(
                &format!("{z}_color"),
                &sec,
                LightingRole::Color,
                SettingKind::Color,
                Value::Color([0xBF, 0x5A, 0xF2]),
            );
            c.setting.shown_when = Some(ShownWhen {
                setting: format!("{z}_effect"),
                values: vec!["Static".into(), "Breathing".into()],
            });
            v.push(c);
            v.push(st(
                &format!("{z}_brightness"),
                &sec,
                LightingRole::Brightness,
                SettingKind::Range {
                    min: 0,
                    max: 100,
                    step: 1,
                },
                Value::Int(100),
            ));
        }
        v
    }

    fn device(id: &str, lighting: Vec<Setting>) -> DeviceSummary {
        serde_json::from_value::<DeviceSummary>(serde_json::json!({
            "id": id, "name": id, "kind": "Mouse", "module": "m",
        }))
        .map(|mut d| {
            d.kind = DeviceKind::Mouse;
            d.lighting = lighting;
            d
        })
        .unwrap()
    }

    #[test]
    fn zones_follow_sections_in_order() {
        let s = basilisk();
        let z = zones(&s);
        let names: Vec<_> = z.iter().map(|z| z.section).collect();
        assert_eq!(
            names,
            [
                "Logo lighting",
                "Scroll wheel lighting",
                "Underglow lighting"
            ]
        );
        assert!(z.iter().all(|z| z.parts.len() == 3));
        assert_eq!(summary(&names), "Logo, scroll wheel, underglow");
    }

    #[test]
    fn all_zones_agree_when_every_zone_does() {
        let rows = all_rows(&basilisk());
        let ids: Vec<_> = rows.iter().map(|r| r.state.setting.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "@lighting:effect",
                "@lighting:color",
                "@lighting:brightness"
            ]
        );
        assert!(rows.iter().all(|r| !r.mixed));
        assert_eq!(rows[0].state.value, Some(Value::Text("Static".into())));
        assert_eq!(
            rows[2].targets,
            [
                "logo_brightness",
                "scroll_wheel_brightness",
                "underglow_brightness"
            ]
        );
    }

    #[test]
    fn differing_zones_are_mixed() {
        let mut s = basilisk();
        s[3].value = Some(Value::Text("Spectrum".into())); // scroll wheel
        s[1].value = Some(Value::Color([255, 0, 0])); // logo colour
        let rows = all_rows(&s);
        assert!(rows[0].mixed && rows[0].state.value.is_none());
        assert!(rows[1].mixed, "colour differs");
        assert!(!rows[2].mixed, "brightness agrees");
        let d = all_data("m", &s, true, &RowState::default());
        assert_eq!(d[0].selected, -1);
        assert_eq!(d[0].description, "Mixed: the zones differ");
        assert_eq!(d[1].text, "Mixed");
        assert_eq!(d[1].failed, "", "mixed isn't a failed read");
    }

    #[test]
    fn colour_hides_when_no_zone_shows_it() {
        let mut s = basilisk();
        for i in [0, 3, 6] {
            s[i].value = Some(Value::Text("Spectrum".into()));
        }
        let ids: Vec<_> = all_rows(&s)
            .into_iter()
            .map(|r| r.state.setting.id)
            .collect();
        assert_eq!(ids, ["@lighting:effect", "@lighting:brightness"]);
    }

    #[test]
    fn effects_are_those_every_zone_has_and_ranges_must_match() {
        let mut s = basilisk();
        s[0].setting.kind = SettingKind::Choice(vec!["Off".into(), "Static".into()]);
        s[8].setting.kind = SettingKind::Range {
            min: 0,
            max: 9,
            step: 1,
        };
        let rows = all_rows(&s);
        assert_eq!(
            rows[0].state.setting.kind,
            SettingKind::Choice(vec!["Off".into(), "Static".into()])
        );
        assert!(rows
            .iter()
            .all(|r| r.state.setting.id != "@lighting:brightness"));
        assert_eq!(
            all_choice(&s, "@lighting:effect", 1).as_deref(),
            Some("Static")
        );
        assert_eq!(
            targets(&s, "@lighting:color"),
            ["logo_color", "scroll_wheel_color", "underglow_color"]
        );
    }

    #[test]
    fn one_zone_stays_as_it_is() {
        let s: Vec<_> = basilisk().into_iter().take(3).collect();
        assert!(all_rows(&s).is_empty());
        let d = device("m", vec![]);
        let secs = model::sections(&d, &s, true, &RowState::default());
        assert_eq!(secs.len(), 1);
        assert_eq!(secs[0].title, "Logo lighting");
        assert_eq!(secs[0].zones.row_count(), 0);
    }

    #[test]
    fn several_zones_become_one_section_in_place() {
        let mut s = vec![SettingState {
            setting: Setting {
                section: "Sensor".into(),
                ..Setting::new(
                    "dpi",
                    "DPI",
                    SettingKind::Range {
                        min: 100,
                        max: 30000,
                        step: 50,
                    },
                )
            },
            value: Some(Value::Int(1600)),
            error: None,
        }];
        s.extend(basilisk());
        let d = device("m", vec![]);
        let secs = model::sections(&d, &s, true, &RowState::default());
        let titles: Vec<_> = secs.iter().map(|s| s.title.to_string()).collect();
        assert_eq!(titles, ["Sensor", "Lighting"]);
        let l = &secs[1];
        assert_eq!(l.rows.row_count(), 3);
        assert_eq!(l.zones.row_count(), 3);
        assert_eq!(l.zones.row_data(1).unwrap().title, "Scroll wheel");
        assert!(!l.zones_open);
        s[1].value = Some(Value::Text("Off".into()));
        let secs = model::sections(&d, &s, true, &RowState::default());
        assert!(secs[1].zones_open, "mixed zones start in Advanced");
        assert!(secs[1].zones_mixed);
        // A mode the user picked wins over the zones.
        let mut rs = RowState::default();
        rs.advanced.insert(d.id.clone(), false);
        let secs = model::sections(&d, &s, true, &rs);
        assert!(!secs[1].zones_open);
    }

    fn keyboard() -> DeviceSummary {
        let opts = ["Off", "Wave", "Breathe", "Solid"].map(String::from).into();
        let mut e = Setting::new("ch3_2", "Effect", SettingKind::Choice(opts));
        e.lighting = Some(LightingRole::Effect);
        let mut c = Setting::new("ch3_4", "Colour", SettingKind::Color);
        c.lighting = Some(LightingRole::Color);
        device("kb", vec![e, c])
    }

    fn mouse() -> DeviceSummary {
        let lighting = basilisk().into_iter().map(|s| s.setting).collect();
        device("mouse", lighting)
    }

    #[test]
    fn all_devices_map_effects_by_their_common_names() {
        let devices = [mouse(), keyboard()];
        assert_eq!(
            page_effects(&devices),
            [
                Effect::Off,
                Effect::Static,
                Effect::Breathing,
                Effect::Spectrum
            ]
        );
        let mut c = AllLighting::default();
        let to = change(&mut c, &devices, ALL_EFFECT, &Value::Text("Static".into()));
        assert_eq!(to, ["mouse", "kb"]);
        change(
            &mut c,
            &devices,
            ALL_COLOR,
            &Value::Color([0xBF, 0x5A, 0xF2]),
        );
        assert_eq!(c.color, "#BF5AF2");
        let kb = writes(&c, &devices[1]);
        assert_eq!(
            kb,
            [
                ("ch3_2".to_owned(), Value::Text("Solid".into())),
                ("ch3_4".to_owned(), Value::Color([0xBF, 0x5A, 0xF2]))
            ]
        );
        assert_eq!(
            writes(&c, &devices[0]).len(),
            6,
            "three effects, three colours"
        );
    }

    #[test]
    fn an_unchosen_colour_is_not_shown_as_white() {
        let devices = [mouse(), keyboard()];
        let rs = RowState::default();
        let mut c = AllLighting::default();
        let (all, _, _) = page(&c, &devices, &rs);
        assert_eq!(all[1].text, "Not set");
        c.color = "#BF5AF2".into();
        let (all, _, _) = page(&c, &devices, &rs);
        assert_eq!(all[1].text, "#BF5AF2");
    }

    #[test]
    fn devices_without_the_effect_keep_their_own_and_are_named() {
        let devices = [mouse(), keyboard()];
        let mut c = AllLighting::default();
        change(
            &mut c,
            &devices,
            ALL_EFFECT,
            &Value::Text("Spectrum".into()),
        );
        assert!(writes(&c, &devices[1]).is_empty());
        let (all, rows, note) = page(&c, &devices, &RowState::default());
        assert_eq!(all.len(), 1, "Spectrum shows no colour");
        assert_eq!(rows.len(), 2);
        assert_eq!(note, "kb has no Spectrum effect, so it keeps its own.");
    }

    #[test]
    fn follow_switches_and_own_changes() {
        let devices = [mouse(), keyboard()];
        let mut c = AllLighting::default();
        assert!(!own_change(&mut c, "kb"), "nothing chosen yet");
        change(&mut c, &devices, ALL_COLOR, &Value::Color([1, 2, 3]));
        assert!(own_change(&mut c, "kb"));
        assert!(!c.follows("kb"));
        let (_, rows, _) = page(&c, &devices, &RowState::default());
        assert!(!rows[1].on);
        assert_eq!(rows[1].description, "Own lighting");
        assert_eq!(change(&mut c, &devices, "kb", &Value::Bool(true)), ["kb"]);
        assert_eq!(
            change(&mut c, &devices, ALL_COLOR, &Value::Color([1, 2, 3])),
            ["mouse", "kb"]
        );
    }

    #[test]
    fn all_zone_ids_round_trip() {
        for r in [
            LightingRole::Effect,
            LightingRole::Color,
            LightingRole::Brightness,
        ] {
            assert_eq!(all_role(all_id(r)), Some(r));
        }
        assert_eq!(all_role("logo_effect"), None);
    }
}
