//! Home: every device at a glance, the page the window opens on (canvas ›
//! Clear/Glass · Home). One card per device with its battery, its state
//! and one quick control: the module's first quick setting, else the
//! device's first main setting. Values come from each device's settings,
//! read when Home opens and kept in the window's cache.

use std::collections::HashSet;

use openperiph_ipc::{DeviceSummary, Reply, Request, SettingKind, SettingState, Value};
use slint::{Color, Model, VecModel};

use crate::model::{self, RowState};
use crate::{backend, lighting, model_of, ss, window, HomeCard, HomeSection, STATE};

/// Settings that make a good quick control on a card.
fn fits(s: &SettingState) -> bool {
    let st = &s.setting;
    matches!(
        st.kind,
        SettingKind::Range { .. } | SettingKind::Choice(_) | SettingKind::Toggle
    ) && st.lighting.is_none()
        && st.shown_when.is_none()
        && !st.advanced
}

/// The card's quick setting: the module's first quick one, else the first
/// main setting the device can read back.
pub fn pick<'a>(d: &DeviceSummary, states: &'a [SettingState]) -> Option<&'a SettingState> {
    d.quick
        .iter()
        .find_map(|q| states.iter().find(|s| s.setting.id == q.id && fits(s)))
        .or_else(|| {
            states
                .iter()
                .find(|s| fits(s) && !s.setting.write_only && s.value.is_some())
        })
        // Keyboards with nothing else: a way into the keymap editor.
        .or_else(|| {
            states.iter().find(|s| {
                matches!(
                    s.setting.kind,
                    SettingKind::Keymap(_) | SettingKind::Macro(_)
                )
            })
        })
}

/// The line under the title: how many devices, and which need charging.
pub fn summary(devices: &[DeviceSummary], crit_at: u8) -> String {
    let n = devices.len();
    let mut out = if n == 1 {
        "1 device connected.".to_owned()
    } else {
        format!("{n} devices connected.")
    };
    let low: Vec<&DeviceSummary> = devices
        .iter()
        .filter(|d| {
            d.battery
                .is_some_and(|b| !b.charging && b.percent <= crit_at)
        })
        .collect();
    match low.as_slice() {
        [] => {}
        [d] => {
            let p = d.battery.map(|b| b.percent).unwrap_or(0);
            out.push_str(&format!(" {} is at {p} %, so charge it soon.", d.name));
        }
        many => {
            let names: Vec<&str> = many.iter().map(|d| d.name.as_str()).collect();
            let (last, rest) = names.split_last().unwrap();
            out.push_str(&format!(
                " {} and {last} need charging soon.",
                rest.join(", ")
            ));
        }
    }
    out
}

fn card(
    index: usize,
    d: &DeviceSummary,
    states: Option<&Vec<SettingState>>,
    reading: bool,
    rs: &RowState,
) -> HomeCard {
    let mut c = HomeCard {
        index: index as i32,
        device: model::device_data(d),
        ..Default::default()
    };
    match states {
        Some(states) => {
            if let Some(st) = pick(d, states) {
                c.has_quick = true;
                c.quick = model::setting_data(&d.id, st, !d.offline, rs);
            } else {
                c.note = ss("Nothing to change here yet.");
            }
            if let Some([r, g, b]) = lighting::glow(states) {
                c.has_color = true;
                c.color = Color::from_rgb_u8(r, g, b);
            }
        }
        // Not read yet: the module's quick setting, waiting for its value.
        None => {
            if let Some(q) = d.quick.first() {
                let st = SettingState {
                    setting: q.clone(),
                    value: None,
                    error: None,
                };
                c.has_quick = true;
                c.reading = reading;
                c.quick = model::setting_data(&d.id, &st, false, rs);
            } else if d.offline {
                c.note = ss("Its settings show once it's on.");
            }
        }
    }
    c
}

/// Home's sections, by kind: input devices, audio (where more sound
/// controls will go), displays, then the rest. (rank, title)
pub fn group(kind: &str) -> (u8, &'static str) {
    match kind {
        "Mouse" | "Keyboard" => (0, "Mouse and keyboard"),
        "Headset" => (1, "Audio"),
        "Monitor" => (2, "Monitors"),
        _ => (3, "Other"),
    }
}

/// The sections over cards already sorted by [`group`]. With `sound`
/// (Windows answered), the Audio section opens with the Sound card, so it
/// is there even without a headset.
fn sections(cards: &[HomeCard], sound: bool) -> Vec<HomeSection> {
    let mut out: Vec<HomeSection> = Vec::new();
    for (i, c) in cards.iter().enumerate() {
        let title = group(&c.device.kind).1;
        match out.last_mut() {
            Some(s) if s.title == title => s.count += 1,
            _ => out.push(HomeSection {
                title: title.into(),
                start: i as i32,
                count: 1,
                sound: false,
            }),
        }
    }
    if sound {
        let audio = group("Headset");
        match out.iter_mut().find(|s| s.title == audio.1) {
            Some(s) => s.sound = true,
            None => {
                // After the sections ranked before it.
                let at = out
                    .iter()
                    .position(|s| {
                        let k = &cards[s.start as usize].device.kind;
                        group(k).0 > audio.0
                    })
                    .unwrap_or(out.len());
                let start = out.get(at).map_or(cards.len() as i32, |s| s.start);
                out.insert(
                    at,
                    HomeSection {
                        title: audio.1.into(),
                        start,
                        count: 0,
                        sound: true,
                    },
                );
            }
        }
    }
    out
}

/// Rebuild the cards, in place where the count is the same (a slider being
/// dragged keeps its grip).
pub fn render() {
    let Some(ui) = window() else { return };
    let (cards, summary) = STATE.with(|s| {
        let s = s.borrow();
        let empty = RowState::default();
        let cards: Vec<HomeCard> = s
            .devices
            .iter()
            .enumerate()
            .map(|(i, d)| {
                card(
                    i,
                    d,
                    s.cache.get(&d.id),
                    s.home_reading.contains(&d.id),
                    s.home_rows.get(&d.id).unwrap_or(&empty),
                )
            })
            .collect();
        let mut cards = cards;
        cards.sort_by_key(|c| group(&c.device.kind).0);
        let crit = match s.config.low_battery_percent {
            0 => 15,
            t => t,
        };
        (cards, summary(&s.devices, crit))
    });
    ui.set_home_summary(ss(summary));
    crate::update_backdrop();
    let sections = sections(&cards, crate::sound::available());
    if ui.get_home_sections().iter().ne(sections.iter().cloned()) {
        ui.set_home_sections(model_of(sections));
    }
    let m = ui.get_home_cards();
    match m.as_any().downcast_ref::<VecModel<HomeCard>>() {
        Some(v) if v.row_count() == cards.len() => {
            for (i, c) in cards.into_iter().enumerate() {
                if v.row_data(i).as_ref() != Some(&c) {
                    v.set_row_data(i, c);
                }
            }
        }
        _ => ui.set_home_cards(model_of(cards)),
    }
}

/// Home opened: show what's known and read each device's settings again.
/// `all` false (the device list changed): only devices not read yet.
pub fn open(all: bool) {
    render();
    let Some(b) = backend() else { return };
    let ids: Vec<String> = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let ids: Vec<String> = s
            .devices
            .iter()
            .filter(|d| !d.offline && !s.home_reading.contains(&d.id))
            .filter(|d| all || !s.cache.contains_key(&d.id))
            .map(|d| d.id.clone())
            .collect();
        s.home_reading.extend(ids.iter().cloned());
        ids
    });
    for id in ids {
        b.call(Request::GetSettings { device: id.clone() }, move |r| {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.home_reading.remove(&id);
                if let Ok(Reply::Settings { settings }) = r {
                    // A write on its way wins over the value just read.
                    let mine: HashSet<String> = s
                        .inflight
                        .keys()
                        .filter(|k| k.0 == id)
                        .map(|k| k.1.clone())
                        .collect();
                    let old = s.cache.get(&id).cloned().unwrap_or_default();
                    let merged = settings
                        .into_iter()
                        .map(|mut st| {
                            if mine.contains(&st.setting.id) {
                                if let Some(o) = old.iter().find(|o| o.setting.id == st.setting.id)
                                {
                                    st.value = o.value.clone();
                                }
                            }
                            st
                        })
                        .collect();
                    s.cache.insert(id.clone(), merged);
                }
            });
            if on_home() {
                render();
            }
        });
    }
}

pub fn on_home() -> bool {
    STATE.with(|s| s.borrow().page == "home")
}

/// A choice on a card: the option's text.
pub fn choice(device: &str, id: &str, index: usize) -> Option<String> {
    STATE.with(|s| {
        let s = s.borrow();
        let st = s.cache.get(device)?.iter().find(|x| x.setting.id == id)?;
        match &st.setting.kind {
            SettingKind::Choice(o) => o.get(index).cloned(),
            _ => None,
        }
    })
}

/// A change on a card: show it, send it (one write at a time per setting,
/// the newest value kept meanwhile), put it back if the device refuses.
pub fn set(device: &str, id: &str, value: Value) {
    let key = (device.to_owned(), id.to_owned());
    let (previous, busy) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let prev = s
            .cache
            .get_mut(device)
            .and_then(|v| v.iter_mut().find(|x| x.setting.id == id))
            .map(|st| st.value.replace(value.clone()));
        let rs = s.home_rows.entry(device.to_owned()).or_default();
        rs.failed.remove(id);
        let busy = match s.inflight.get_mut(&key) {
            Some(q) => {
                *q = Some(value.clone());
                true
            }
            None => {
                s.inflight.insert(key.clone(), None);
                false
            }
        };
        (prev.flatten(), busy)
    });
    render();
    if !busy {
        send(key, value, previous);
    }
}

fn send(key: (String, String), value: Value, previous: Option<Value>) {
    let Some(b) = backend() else { return };
    let req = Request::Set {
        device: key.0.clone(),
        setting: key.1.clone(),
        value: value.clone(),
    };
    b.call(req, move |r| {
        let next = STATE.with(|s| {
            let mut s = s.borrow_mut();
            let next = s.inflight.get_mut(&key).and_then(Option::take);
            if next.is_none() {
                s.inflight.remove(&key);
            }
            if r.is_err() && next.is_none() {
                let word = s
                    .devices
                    .iter()
                    .find(|d| d.id == key.0)
                    .map(|d| model::kind_word(d.kind))
                    .unwrap_or("device");
                if let Some(st) = s
                    .cache
                    .get_mut(&key.0)
                    .and_then(|v| v.iter_mut().find(|x| x.setting.id == key.1))
                {
                    st.value = previous.clone();
                }
                s.home_rows.entry(key.0.clone()).or_default().failed.insert(
                    key.1.clone(),
                    format!("The {word} didn't accept the change. Try again."),
                );
            }
            next
        });
        match next {
            Some(v) => send(key, v, if r.is_ok() { Some(value) } else { previous }),
            None => {
                if on_home() {
                    render();
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use openperiph_ipc::{Battery, DeviceKind, Setting};

    fn dev(name: &str, battery: Option<(u8, bool)>) -> DeviceSummary {
        DeviceSummary {
            id: name.to_lowercase(),
            name: name.into(),
            manufacturer: None,
            kind: DeviceKind::Mouse,
            module: "m".into(),
            battery: battery.map(|(percent, charging)| Battery { percent, charging }),
            offline: false,
            usb_id: None,
            quick: vec![],
            profiles: None,
            definition: None,
            busy: false,
            lighting: vec![],
        }
    }

    fn st(id: &str, kind: SettingKind, value: Option<Value>) -> SettingState {
        SettingState {
            setting: Setting::new(id, id, kind),
            value,
            error: None,
        }
    }

    #[test]
    fn the_modules_quick_setting_comes_first() {
        let mut d = dev("Arctis", None);
        let states = vec![
            st(
                "mic",
                SettingKind::Range {
                    min: 0,
                    max: 100,
                    step: 1,
                },
                Some(Value::Int(5)),
            ),
            st("sidetone", SettingKind::Toggle, Some(Value::Bool(true))),
        ];
        assert_eq!(pick(&d, &states).unwrap().setting.id, "mic");
        d.quick = vec![states[1].setting.clone()];
        assert_eq!(pick(&d, &states).unwrap().setting.id, "sidetone");
    }

    #[test]
    fn colours_info_and_unread_settings_are_skipped() {
        let d = dev("Mouse", None);
        let states = vec![
            st("name", SettingKind::Info, Some(Value::Text("x".into()))),
            st("color", SettingKind::Color, Some(Value::Color([1, 2, 3]))),
            st("never", SettingKind::Toggle, None),
            st(
                "dpi",
                SettingKind::Range {
                    min: 100,
                    max: 3200,
                    step: 50,
                },
                Some(Value::Int(800)),
            ),
        ];
        assert_eq!(pick(&d, &states).unwrap().setting.id, "dpi");
        assert!(pick(&d, &states[..3]).is_none());
    }

    #[test]
    fn the_summary_names_devices_to_charge() {
        let ds = vec![
            dev("Mouse", Some((71, true))),
            dev("Headset", Some((14, false))),
        ];
        assert_eq!(
            summary(&ds, 15),
            "2 devices connected. Headset is at 14 %, so charge it soon."
        );
        let ds = vec![
            dev("A", Some((5, false))),
            dev("B", Some((9, false))),
            dev("C", None),
        ];
        assert_eq!(
            summary(&ds, 15),
            "3 devices connected. A and B need charging soon."
        );
        assert_eq!(summary(&ds[2..], 15), "1 device connected.");
    }
}

#[cfg(test)]
mod section_tests {
    use super::{group, sections};
    use crate::HomeCard;

    fn cards(kinds: &[&str]) -> Vec<HomeCard> {
        kinds
            .iter()
            .map(|k| {
                let mut c = HomeCard::default();
                c.device.kind = (*k).into();
                c
            })
            .collect()
    }

    fn shape(kinds: &[&str], sound: bool) -> Vec<(String, i32, i32, bool)> {
        sections(&cards(kinds), sound)
            .into_iter()
            .map(|s| (s.title.to_string(), s.start, s.count, s.sound))
            .collect()
    }

    #[test]
    fn the_sound_card_opens_the_audio_section() {
        let t = |t: &str, a, b, c| (t.to_string(), a, b, c);
        // With a headset: its section gets the card.
        assert_eq!(
            shape(&["Mouse", "Headset", "Monitor"], true),
            [
                t("Mouse and keyboard", 0, 1, false),
                t("Audio", 1, 1, true),
                t("Monitors", 2, 1, false)
            ]
        );
        // Without one: an Audio section of its own, in its place.
        assert_eq!(
            shape(&["Mouse", "Keyboard", "Monitor"], true),
            [
                t("Mouse and keyboard", 0, 2, false),
                t("Audio", 2, 0, true),
                t("Monitors", 2, 1, false)
            ]
        );
        assert_eq!(
            shape(&["Mouse"], true),
            [t("Mouse and keyboard", 0, 1, false), t("Audio", 1, 0, true)]
        );
        assert_eq!(shape(&["Monitor"], true)[0], t("Audio", 0, 0, true));
        // Windows didn't answer: as before.
        assert_eq!(
            shape(&["Mouse"], false),
            [t("Mouse and keyboard", 0, 1, false)]
        );
    }

    #[test]
    fn kinds_fall_into_sections() {
        assert_eq!(group("Mouse").1, group("Keyboard").1);
        assert_eq!(group("Headset").1, "Audio");
        assert_eq!(group("Monitor").1, "Monitors");
        assert!(group("Mouse").0 < group("Headset").0);
        assert!(group("Headset").0 < group("Monitor").0);
        assert_eq!(group("Receiver").1, "Other");
    }
}
