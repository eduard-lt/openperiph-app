//! The Keymap and Macros pages of a VIA keyboard, and its definition
//! (DESIGN.md › Keymaps and macros).
//!
//! The editor keeps the whole keymap and sends it back after every change;
//! the service writes only the keys that differ and reads them back. One
//! write is out at a time: changes made meanwhile go with the next one.

use std::cell::RefCell;

use openperiph_ipc::keycodes::{Category, LayerKey, Table};
use openperiph_ipc::macros::{self, MacroStep};
use openperiph_ipc::{
    BackupInfo, KeycodeSet, KeymapSpec, MacroSpec, Reply, Request, SettingKind, Value,
};
use slint::{ComponentHandle, Model};

use crate::{
    backend, reload_devices, ss, window, BackupData, KeyData, KeymapActions, KeymapData, MacroSlot,
    MacrosData, PickData, STATE,
};

/// One tab of the keycode picker.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Tab {
    Named(Category),
    Layers,
    Macros,
    Keyboard,
    Any,
}

impl Tab {
    fn name(self) -> &'static str {
        match self {
            Tab::Named(Category::Media) => "Media",
            Tab::Named(c) => c.name(),
            Tab::Layers => "Layers",
            Tab::Macros => "Macros",
            Tab::Keyboard => "Keyboard",
            Tab::Any => "Any",
        }
    }
}

/// One change, for Undo.
#[derive(Debug, Clone, Copy)]
struct Change {
    layer: usize,
    key: usize,
    old: u16,
    new: u16,
}

#[derive(Default)]
struct Keymap {
    spec: Option<KeymapSpec>,
    table: Option<Table>,
    custom: Vec<String>,
    macro_count: u8,
    /// What the page shows, with changes not yet confirmed.
    map: Vec<Vec<u16>>,
    /// What the keyboard confirmed last.
    saved: Vec<Vec<u16>>,
    /// As the editor found it (the "changed" dots).
    opened: Vec<Vec<u16>>,
    layer: usize,
    selected: usize,
    undo: Vec<Change>,
    /// A write is out; `true` in `again` = more changes wait for it.
    writing: bool,
    again: bool,
    status: String,
    status_text: String,
    tabs: Vec<Tab>,
    tab: usize,
    search: String,
    /// Codes behind the shown picks.
    picks: Vec<u16>,
    layer_kind: usize,
    target_layer: usize,
    any_text: String,
    any_error: String,
    backups_shown: bool,
    backups: Vec<BackupInfo>,
    confirm: String,
    backups_error: String,
    show_older: bool,
    show_code: bool,
    /// The keymap in the backup being confirmed: (backup, keymap or why
    /// not; `None` while it's read).
    preview: Option<(String, Option<Peek>)>,
}

/// A backup's keymap, or why it couldn't be read.
type Peek = Result<Vec<Vec<u16>>, String>;

#[derive(Default)]
struct Macros {
    spec: Option<MacroSpec>,
    table: Option<Table>,
    /// Confirmed by the keyboard.
    saved: Vec<Vec<MacroStep>>,
    /// Saves waiting for the one in flight: slot and text.
    queue: Vec<(usize, String)>,
    writing: bool,
}

#[derive(Default)]
struct Editor {
    device: String,
    name: String,
    /// "keymap" | "macros"
    page: String,
    /// "loading" | "ready" | "error"
    state: String,
    message: String,
    keymap: Keymap,
    macros: Macros,
}

thread_local! {
    static ED: RefCell<Editor> = RefCell::new(Editor::default());
}

fn with<R>(f: impl FnOnce(&mut Editor) -> R) -> R {
    ED.with(|e| f(&mut e.borrow_mut()))
}

// ---------------------------------------------------------------------------
// Opening
// ---------------------------------------------------------------------------

/// Show the Keymap or Macros page of the device at `index`.
pub fn open(index: usize, page: &str) {
    let Some(d) = STATE.with(|s| s.borrow().devices.get(index).cloned()) else {
        return;
    };
    let keep = with(|e| e.device == d.id && e.page == page && e.state == "ready");
    with(|e| {
        if !keep {
            *e = Editor::default();
        }
        e.device = d.id.clone();
        e.name = d.name.clone();
        e.page = page.to_owned();
        if !keep {
            e.state = "loading".into();
        }
    });
    render();
    load();
}

/// Read the device's keymap and macros (again).
fn load() {
    let Some(b) = backend() else { return };
    let device = with(|e| e.device.clone());
    b.call(Request::GetSettings { device: device.clone() }, move |r| {
        if with(|e| e.device != device) {
            return;
        }
        match r {
            Ok(Reply::Settings { settings }) => {
                let mut found = false;
                with(|e| {
                    for st in settings {
                        match (st.setting.kind, st.value) {
                            (SettingKind::Keymap(spec), Some(Value::Keymap(map))) => {
                                found |= e.page == "keymap";
                                set_keymap(&mut e.keymap, spec, map);
                            }
                            (SettingKind::Macro(spec), Some(Value::Macros(m))) => {
                                found |= e.page == "macros";
                                e.macros.table = Table::for_protocol(spec.protocol);
                                e.macros.spec = Some(spec);
                                e.macros.saved = m;
                            }
                            (SettingKind::Keymap(_) | SettingKind::Macro(_), None) => {
                                e.message = st.error.clone().unwrap_or_else(|| {
                                    "The keyboard didn't answer.".into()
                                });
                            }
                            _ => {}
                        }
                    }
                    if found {
                        e.state = "ready".into();
                        e.message.clear();
                    } else {
                        e.state = "error".into();
                        if e.message.is_empty() {
                            e.message = if e.page == "keymap" {
                                "This keyboard has no keymap OpenPeriph can edit. Load its VIA definition first.".into()
                            } else {
                                "This keyboard has no macros OpenPeriph can edit.".into()
                            };
                        }
                    }
                    if e.page == "keymap" && e.keymap.table.is_none() && found {
                        e.state = "error".into();
                        e.message = "This keyboard speaks a VIA version too old to edit.".into();
                    }
                });
                if with(|e| e.page == "macros") {
                    render_macros(true);
                } else {
                    render();
                }
            }
            Ok(other) => fail(format!("unexpected reply {other:?}")),
            Err(err) => fail(err),
        }
    });
}

fn fail(message: String) {
    with(|e| {
        e.state = "error".into();
        e.message = message;
    });
    render();
}

fn set_keymap(k: &mut Keymap, spec: KeymapSpec, map: Vec<Vec<u16>>) {
    let fresh = k.spec.is_none();
    if let KeycodeSet::Qmk {
        protocol,
        custom,
        macros,
        lighting,
    } = &spec.keycodes
    {
        k.table = Table::for_protocol(*protocol);
        k.custom = custom.iter().map(|c| c.name.clone()).collect();
        k.macro_count = *macros;
        let mut tabs = vec![
            Tab::Named(Category::Basic),
            Tab::Named(Category::Modifiers),
            Tab::Named(Category::Media),
            Tab::Named(Category::Mouse),
            Tab::Layers,
        ];
        if *lighting {
            tabs.push(Tab::Named(Category::Lighting));
        }
        if *macros > 0 {
            tabs.push(Tab::Macros);
        }
        if !custom.is_empty() {
            tabs.push(Tab::Keyboard);
        }
        tabs.push(Tab::Named(Category::Special));
        tabs.push(Tab::Any);
        k.tabs = tabs;
    }
    if fresh || k.opened.len() != map.len() {
        k.opened = map.clone();
        k.undo.clear();
    }
    k.layer = k.layer.min(map.len().saturating_sub(1));
    k.selected = k.selected.min(spec.keys.len().saturating_sub(1));
    k.tab = k.tab.min(k.tabs.len().saturating_sub(1));
    k.saved = map.clone();
    k.map = map;
    k.spec = Some(spec);
    k.writing = false;
    k.again = false;
    fill_picks(k);
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

fn render() {
    if with(|e| e.page == "macros") {
        return render_macros(false);
    }
    let Some(ui) = window() else { return };
    let data = with(|e| keymap_data(e));
    ui.set_keymap(data);
}

fn label_of(k: &Keymap, code: u16) -> String {
    match k.table {
        Some(t) => {
            let l = t.label(code, &k.custom);
            if l.is_empty() {
                "—".into()
            } else {
                l
            }
        }
        None => format!("0x{code:04X}"),
    }
}

/// A key cap's text: a label of two or more words on two lines ("Page
/// Down" → "Page\nDown"), split where the lines come out most even; and
/// the characters in its longest line.
fn cap_label(label: &str) -> (String, usize) {
    let n = label.chars().count();
    let best = label
        .char_indices()
        .filter(|(_, c)| *c == ' ')
        .map(|(i, _)| {
            let left = label[..i].chars().count();
            (left.max(n - left - 1), i)
        })
        .min();
    match best {
        Some((longest, i)) if n > 5 => (format!("{}\n{}", &label[..i], &label[i + 1..]), longest),
        _ => (label.to_owned(), n),
    }
}

/// In words: "Space when tapped, layer 1 while held".
fn explain(k: &Keymap, code: u16) -> String {
    let Some(t) = k.table else {
        return format!("0x{code:04X}");
    };
    if code == 0 {
        return "Nothing (KC_NO)".into();
    }
    if code == 1 {
        return "Falls through to the layer below (KC_TRNS)".into();
    }
    let f = t.format(code);
    let label = t.label(code, &k.custom);
    if (0x4000..=0x4FFF).contains(&code) {
        return format!(
            "{} when tapped, layer {} while held",
            label_of(k, code & 0xFF),
            (code >> 8) & 0x0F
        );
    }
    if f.starts_with("MT(") {
        if let Some((key, mods)) = label.split_once(" / ") {
            return format!("{key} when tapped, {mods} while held");
        }
    }
    if let Some((head, rest)) = f.split_once('(') {
        if let Some(lk) = LayerKey::ALL.iter().find(|l| l.name() == head) {
            return format!("{} {} ({f})", lk.describe(), rest.trim_end_matches(')'));
        }
    }
    if label.is_empty() || label == f {
        f
    } else {
        format!("{label} ({f})")
    }
}

fn keymap_data(e: &Editor) -> KeymapData {
    let k = &e.keymap;
    let mut d = KeymapData {
        device: ss(&e.device),
        device_name: ss(&e.name),
        state: ss(&e.state),
        message: ss(&e.message),
        selected: k.selected as i32,
        layer: k.layer as i32,
        ..Default::default()
    };
    let Some(spec) = &k.spec else { return d };
    let codes = k.map.get(k.layer).cloned().unwrap_or_default();
    let backup = preview_map(k).and_then(|m| m.get(k.layer));
    let opened = k.opened.get(k.layer);
    // Keys are named by what they did on layer 0 when the editor opened.
    let base = k.opened.first();
    let mut width = 0f32;
    let mut height = 0f32;
    let keys: Vec<KeyData> = spec
        .keys
        .iter()
        .enumerate()
        .map(|(i, key)| {
            width = width.max(key.x + key.w);
            height = height.max(key.y + key.h);
            let code = codes.get(i).copied().unwrap_or(0);
            let what = base
                .and_then(|b| b.get(i))
                .map(|c| label_of(k, *c))
                .unwrap_or_default();
            let (label, fit) = cap_label(&label_of(k, code));
            KeyData {
                x: key.x,
                y: key.y,
                w: key.w,
                h: key.h,
                label: ss(label),
                fit: fit as i32,
                restore: backup.and_then(|b| b.get(i)).is_some_and(|c| *c != code),
                name: ss(format!(
                    "Layer {}, {} key, {}",
                    k.layer,
                    what,
                    explain(k, code)
                )),
                transparent: code == 1,
                changed: opened.and_then(|o| o.get(i)) != Some(&code),
            }
        })
        .collect();
    d.keys = crate::model_of(keys);
    d.width = width;
    d.height = height;
    d.layers = crate::model_of((0..k.map.len()).map(|l| ss(format!("Layer {l}"))).collect());
    if let Some(code) = codes.get(k.selected) {
        let key = &spec.keys[k.selected];
        let what = base
            .and_then(|b| b.get(k.selected))
            .map(|c| label_of(k, *c))
            .unwrap_or_default();
        let does = explain(k, *code);
        d.summary = ss(format!(
            "{what} key (row {}, column {}) on layer {}: {does}",
            key.row, key.col, k.layer,
        ));
        d.selected_name = ss(if what.is_empty() {
            format!("Key at row {}, column {}", key.row, key.col)
        } else {
            what
        });
        d.selected_does = ss(does);
    }
    d.status = ss(&k.status);
    d.status_text = ss(&k.status_text);
    d.categories = crate::model_of(k.tabs.iter().map(|t| ss(t.name())).collect());
    d.category = k.tab as i32;
    d.search = ss(&k.search);
    let tab = k.tabs.get(k.tab).copied().unwrap_or(Tab::Any);
    d.picker = ss(if !k.search.is_empty() {
        "keys"
    } else {
        match tab {
            Tab::Layers => "layers",
            Tab::Any => "any",
            _ => "keys",
        }
    });
    d.picks = crate::model_of(
        k.picks
            .iter()
            .enumerate()
            .map(|(i, c)| PickData {
                label: ss(label_of(k, *c)),
                name: ss(k.table.map(|t| t.format(*c)).unwrap_or_default()),
                index: i as i32,
            })
            .collect(),
    );
    d.layer_kinds = crate::model_of(LayerKey::ALL.iter().map(|l| ss(l.name())).collect());
    d.layer_kind = k.layer_kind as i32;
    d.layer_kind_text = ss(LayerKey::ALL[k.layer_kind.min(5)].describe());
    d.target_layer = k.target_layer as i32;
    d.any_text = ss(&k.any_text);
    d.any_error = ss(&k.any_error);
    d.can_undo = !k.undo.is_empty();
    d.backups_shown = k.backups_shown;
    let now = now_secs();
    let (shown, older) = visible_backups(&k.backups, k.show_older);
    d.backups = crate::model_of(
        shown
            .iter()
            .map(|b| BackupData {
                name: ss(&b.name),
                title: ss(backup_title(b)),
                when: ss(when(b.taken, now)),
            })
            .collect(),
    );
    d.older = older as i32;
    d.show_older = k.show_older;
    d.confirm = ss(&k.confirm);
    if let Some(b) = k.backups.iter().find(|b| b.name == k.confirm) {
        d.confirm_title = ss(format!(
            "Restore “{}” from {}?",
            backup_title(b),
            when(b.taken, now)
        ));
        d.confirm_text = ss(
            "Only what differs is written back, macros too. The current keymap is backed up first, so you can undo this.",
        );
    }
    d.show_code = k.show_code;
    match &k.preview {
        Some((name, None)) if *name == k.confirm => d.preview = ss("loading"),
        Some((name, Some(Err(e)))) if *name == k.confirm => {
            d.preview = ss("error");
            d.preview_text = ss(format!("Couldn't read what it holds: {e}"));
        }
        Some((name, Some(Ok(backup)))) if *name == k.confirm => {
            let changes = differences(&k.map, backup);
            d.preview = ss("ready");
            d.preview_text = ss(differences_text(&changes, k.map.len()));
            d.preview_code = ss(differences_code(k, &changes));
        }
        _ => {}
    }
    d.backups_error = ss(&k.backups_error);
    d
}

/// The keymap of the backup being confirmed, once read.
fn preview_map(k: &Keymap) -> Option<&Vec<Vec<u16>>> {
    match &k.preview {
        Some((name, Some(Ok(m)))) if *name == k.confirm => Some(m),
        _ => None,
    }
}

/// Newest first: the first-found keymap and the ones the user made, and
/// only the 3 newest "Before editing" copies unless the older ones are
/// asked for. Also how many were folded away.
fn visible_backups(all: &[BackupInfo], show_older: bool) -> (Vec<&BackupInfo>, usize) {
    let mut before = 0;
    let mut older = 0;
    let shown = all
        .iter()
        .filter(|b| {
            if b.kind != "before-edit" {
                return true;
            }
            before += 1;
            if before <= 3 || show_older {
                true
            } else {
                older += 1;
                false
            }
        })
        .collect();
    (shown, older)
}

/// (layer, key, now, in the backup) for each key that would change.
fn differences(now: &[Vec<u16>], backup: &[Vec<u16>]) -> Vec<(usize, usize, u16, u16)> {
    let mut out = Vec::new();
    for (l, layer) in backup.iter().enumerate() {
        for (i, code) in layer.iter().enumerate() {
            let cur = now.get(l).and_then(|x| x.get(i)).copied().unwrap_or(*code);
            if cur != *code {
                out.push((l, i, cur, *code));
            }
        }
    }
    out
}

/// "3 keys go back: 2 on Layer 0, 1 on Layer 1".
fn differences_text(changes: &[(usize, usize, u16, u16)], layers: usize) -> String {
    if changes.is_empty() {
        return "The keymap already matches this backup.".into();
    }
    let per: Vec<String> = (0..layers)
        .filter_map(|l| {
            let n = changes.iter().filter(|c| c.0 == l).count();
            (n > 0).then(|| format!("{n} on Layer {l}"))
        })
        .collect();
    let n = changes.len();
    format!(
        "{} go back: {}. Changed keys are outlined on the keyboard.",
        if n == 1 {
            "1 key".to_owned()
        } else {
            format!("{n} keys")
        },
        per.join(", ")
    )
}

/// A line per key: "Layer 0  Esc: KC_B -> KC_ESC".
fn differences_code(k: &Keymap, changes: &[(usize, usize, u16, u16)]) -> String {
    let base = k.opened.first();
    let name = |c: u16| match k.table {
        Some(t) => t.format(c),
        None => format!("0x{c:04X}"),
    };
    changes
        .iter()
        .take(200)
        .map(|&(l, i, now, then)| {
            let key = base
                .and_then(|b| b.get(i))
                .map(|c| label_of(k, *c))
                .unwrap_or_else(|| format!("key {i}"));
            format!("Layer {l}  {key}: {} -> {}", name(now), name(then))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn backup_title(b: &BackupInfo) -> &'static str {
    match b.kind.as_str() {
        "original" => "As first found",
        "before-edit" => "Before editing",
        "manual" => "Made by you",
        _ => "Backup",
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// When a backup was taken, in local time: "Today, 14:05",
/// "Yesterday, 09:12", "3 Dec, 14:05", "3 Dec 2025, 14:05".
fn when(secs: u64, now: u64) -> String {
    let s = when_local(to_local(secs), to_local(now));
    if cfg!(windows) {
        s
    } else {
        s + " UTC"
    }
}

fn when_local(at: u64, now: u64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let t = at % 86400;
    let clock = format!("{:02}:{:02}", t / 3600, t % 3600 / 60);
    let (day, today) = (at / 86400, now / 86400);
    if day == today {
        return format!("Today, {clock}");
    }
    if day + 1 == today {
        return format!("Yesterday, {clock}");
    }
    let (y, m, d) = civil(day);
    let month = MONTHS[(m as usize).clamp(1, 12) - 1];
    if y == civil(today).0 {
        format!("{d} {month}, {clock}")
    } else {
        format!("{d} {month} {y}, {clock}")
    }
}

/// Seconds since 1970 in UTC → the same moment on the local clock (as if
/// it were UTC), daylight saving included. UTC where there's no zone.
#[cfg(windows)]
fn to_local(secs: u64) -> u64 {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::Time::SystemTimeToTzSpecificLocalTime;
    let (y, m, d) = civil(secs / 86400);
    let t = secs % 86400;
    let utc = SYSTEMTIME {
        wYear: y as u16,
        wMonth: m as u16,
        wDayOfWeek: 0,
        wDay: d as u16,
        wHour: (t / 3600) as u16,
        wMinute: (t % 3600 / 60) as u16,
        wSecond: (t % 60) as u16,
        wMilliseconds: 0,
    };
    // SAFETY: plain structs in and out; a null zone means the current one.
    let mut local: SYSTEMTIME = unsafe { std::mem::zeroed() };
    if unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) } == 0 {
        return secs;
    }
    let days = days_from_civil(local.wYear.into(), local.wMonth.into(), local.wDay.into());
    days * 86400
        + u64::from(local.wHour) * 3600
        + u64::from(local.wMinute) * 60
        + u64::from(local.wSecond)
}

#[cfg(not(windows))]
fn to_local(secs: u64) -> u64 {
    secs
}

/// (year, month, day) → days since 1970-01-01; [`civil`] backwards.
#[cfg_attr(not(windows), allow(dead_code))]
fn days_from_civil(y: i64, m: u32, d: u32) -> u64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146_097 + doe - 719_468).max(0) as u64
}

/// `YYYY-MM-DD` today, in UTC.
pub fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (y, m, d) = civil(secs / 86400);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Days since 1970-01-01 → (year, month, day).
fn civil(days: u64) -> (i64, u32, u32) {
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// The picks of the current tab, or of the search.
fn fill_picks(k: &mut Keymap) {
    let Some(t) = k.table else {
        k.picks.clear();
        return;
    };
    let tab = k.tabs.get(k.tab).copied().unwrap_or(Tab::Any);
    let q = k.search.trim().to_lowercase();
    let lighting = k.tabs.contains(&Tab::Named(Category::Lighting));
    let macros: Vec<u16> = (0..k.macro_count)
        .filter_map(|n| t.macro_key(n).ok())
        .collect();
    let custom: Vec<u16> = (0..k.custom.len())
        .filter_map(|n| t.custom_key(n))
        .collect();
    let mut picks: Vec<u16> = if q.is_empty() {
        match tab {
            Tab::Named(c) => t
                .named()
                .filter(|n| n.category == c)
                .map(|n| n.code)
                .collect(),
            Tab::Macros => macros,
            Tab::Keyboard => custom,
            Tab::Layers | Tab::Any => vec![],
        }
    } else {
        t.named()
            .filter(|n| lighting || n.category != Category::Lighting)
            .filter(|n| n.name.to_lowercase().contains(&q) || n.label.to_lowercase().contains(&q))
            .map(|n| n.code)
            .chain(macros.into_iter().chain(custom).filter(|c| {
                label_of(k, *c).to_lowercase().contains(&q)
                    || t.format(*c).to_lowercase().contains(&q)
            }))
            .take(200)
            .collect()
    };
    picks.retain(|c| !t.is_forbidden(*c));
    picks.dedup();
    k.picks = picks;
}

// ---------------------------------------------------------------------------
// Changing keys
// ---------------------------------------------------------------------------

fn assign(code: u16) {
    let ok = with(|e| {
        let k = &mut e.keymap;
        let Some(t) = k.table else { return false };
        if t.is_forbidden(code) {
            k.status = "error".into();
            k.status_text = "That key restarts the keyboard or clears its memory, so OpenPeriph doesn't assign it.".into();
            return false;
        }
        let (layer, key) = (k.layer, k.selected);
        let Some(slot) = k.map.get_mut(layer).and_then(|l| l.get_mut(key)) else {
            return false;
        };
        if *slot == code {
            return false;
        }
        k.undo.push(Change {
            layer,
            key,
            old: *slot,
            new: code,
        });
        if k.undo.len() > 50 {
            k.undo.remove(0);
        }
        *slot = code;
        true
    });
    if ok {
        write();
    } else {
        render();
    }
}

/// Send the keymap as it is now; one write at a time.
fn write() {
    let Some(b) = backend() else { return };
    let (device, map) = with(|e| {
        let k = &mut e.keymap;
        k.status = "busy".into();
        k.status_text = "Saving to the keyboard…".into();
        if k.writing {
            k.again = true;
            return (String::new(), vec![]);
        }
        k.writing = true;
        (e.device.clone(), k.map.clone())
    });
    render();
    if device.is_empty() {
        return;
    }
    let sent = map.clone();
    b.call(
        Request::Set {
            device: device.clone(),
            setting: "keymap".into(),
            value: Value::Keymap(map),
        },
        move |r| {
            let again = with(|e| {
                if e.device != device {
                    return false;
                }
                let k = &mut e.keymap;
                k.writing = false;
                match r {
                    Ok(_) => {
                        k.saved = sent;
                        if std::mem::take(&mut k.again) {
                            return true;
                        }
                        k.status = "saved".into();
                        k.status_text = "Saved on the keyboard".into();
                    }
                    Err(err) => {
                        k.again = false;
                        k.map = k.saved.clone();
                        let map = &k.map;
                        k.undo.retain(|c| map[c.layer][c.key] == c.new);
                        k.status = "error".into();
                        k.status_text = format!("The keyboard didn't keep the change: {err}");
                    }
                }
                false
            });
            if again {
                write();
            } else {
                render();
            }
        },
    );
}

fn undo() {
    let ok = with(|e| {
        let k = &mut e.keymap;
        let Some(c) = k.undo.pop() else { return false };
        if let Some(slot) = k.map.get_mut(c.layer).and_then(|l| l.get_mut(c.key)) {
            *slot = c.old;
        }
        k.layer = c.layer;
        k.selected = c.key;
        true
    });
    if ok {
        write();
    }
}

/// Arrow keys: the nearest key in that direction.
fn move_selection(dx: i32, dy: i32) {
    with(|e| {
        let k = &mut e.keymap;
        let Some(spec) = &k.spec else { return };
        let Some(cur) = spec.keys.get(k.selected) else {
            return;
        };
        let center = |key: &openperiph_ipc::KeySpec| (key.x + key.w / 2.0, key.y + key.h / 2.0);
        let (cx, cy) = center(cur);
        let best = spec
            .keys
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != k.selected)
            .filter_map(|(i, key)| {
                let (x, y) = center(key);
                let (along, across) = if dx != 0 {
                    ((x - cx) * dx as f32, (y - cy).abs())
                } else {
                    ((y - cy) * dy as f32, (x - cx).abs())
                };
                (along > 0.1).then_some((i, along + across * 2.0))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, _)) = best {
            k.selected = i;
        }
    });
    render();
}

// ---------------------------------------------------------------------------
// Backups
// ---------------------------------------------------------------------------

fn backups_reply(r: Result<Reply, String>) {
    with(|e| {
        let k = &mut e.keymap;
        match r {
            Ok(Reply::Backups { backups }) => {
                k.backups = backups;
                k.backups_error.clear();
            }
            Ok(_) => {}
            Err(err) => k.backups_error = err,
        }
    });
    render();
}

fn show_backups(show: bool) {
    let device = with(|e| {
        e.keymap.backups_shown = show;
        e.keymap.confirm.clear();
        e.device.clone()
    });
    render();
    if show {
        if let Some(b) = backend() {
            b.call(Request::ListBackups { device }, backups_reply);
        }
    }
}

fn restore(name: String, confirmed: bool) {
    if !confirmed {
        // Ask in the row, and read what the backup holds to show it.
        let device = with(|e| {
            e.keymap.confirm = name.clone();
            e.keymap.preview = Some((name.clone(), None));
            e.device.clone()
        });
        render();
        if let Some(b) = backend() {
            let n = name.clone();
            b.call(
                Request::BackupValue {
                    device,
                    name,
                    id: "keymap".into(),
                },
                move |r| {
                    let got = match r {
                        Ok(Reply::Value {
                            value: Value::Keymap(m),
                        }) => Ok(m),
                        Ok(_) => Err("the service answered something else".into()),
                        Err(e) => Err(e),
                    };
                    with(|e| {
                        if e.keymap.preview.as_ref().is_some_and(|p| p.0 == n) {
                            e.keymap.preview = Some((n, Some(got)));
                        }
                    });
                    render();
                },
            );
        }
        return;
    }
    let Some(b) = backend() else { return };
    let device = with(|e| {
        e.keymap.confirm.clear();
        e.keymap.status = "busy".into();
        e.keymap.status_text = "Restoring…".into();
        e.device.clone()
    });
    render();
    b.call(
        Request::RestoreBackup {
            device: device.clone(),
            name,
        },
        move |r| {
            with(|e| match &r {
                Ok(_) => {
                    e.keymap.status = "saved".into();
                    e.keymap.status_text = "Restored".into();
                    e.keymap.undo.clear();
                }
                Err(err) => {
                    e.keymap.status = "error".into();
                    e.keymap.status_text = format!("Couldn't restore: {err}");
                }
            });
            load();
            if let Some(b) = backend() {
                b.call(Request::ListBackups { device }, backups_reply);
            }
        },
    );
}

// ---------------------------------------------------------------------------
// Macros
// ---------------------------------------------------------------------------

fn macro_texts(m: &Macros) -> Vec<String> {
    let Some(t) = m.table else { return vec![] };
    m.saved.iter().map(|s| macros::to_text(s, t, &[])).collect()
}

fn used(m: &Macros, steps: &[Vec<MacroStep>]) -> (usize, usize) {
    let Some(spec) = &m.spec else { return (0, 0) };
    let used = macros::encode(steps, spec.protocol).map_or(0, |b| b.len());
    (used, spec.bytes as usize)
}

/// The Macros page. `slots` = rebuild the fields too (they lose what was
/// typed); otherwise only the header.
fn render_macros(slots: bool) {
    let Some(ui) = window() else { return };
    let (data, texts) = with(|e| {
        let (u, size) = used(&e.macros, &e.macros.saved);
        let state = if e.state == "ready" && e.macros.table.is_none() {
            "error"
        } else {
            e.state.as_str()
        };
        let data = MacrosData {
            device: ss(&e.device),
            device_name: ss(&e.name),
            state: ss(state),
            message: ss(if state == "error" && e.message.is_empty() {
                "This keyboard speaks a VIA version too old to edit."
            } else {
                &e.message
            }),
            used: u as i32,
            size: size as i32,
            used_text: ss(format!("{u} of {size} bytes used")),
            ..Default::default()
        };
        (data, macro_texts(&e.macros))
    });
    ui.set_macros(data);
    if slots {
        ui.set_macro_slots(crate::model_of(
            texts
                .into_iter()
                .enumerate()
                .map(|(i, t)| MacroSlot {
                    name: ss(format!("M{i}")),
                    text: ss(t),
                    ..Default::default()
                })
                .collect(),
        ));
    }
}

fn update_slot(i: usize, f: impl FnOnce(&mut MacroSlot)) {
    let Some(ui) = window() else { return };
    let m = ui.get_macro_slots();
    if let Some(mut s) = m.row_data(i) {
        f(&mut s);
        m.set_row_data(i, s);
    }
}

/// As it's typed: is it a macro, and does it fit?
fn macro_check(i: usize, text: &str) {
    let r = with(|e| {
        let m = &e.macros;
        let t = m.table.ok_or_else(|| "too old to edit".to_owned())?;
        let steps = macros::from_text(text, t, &[]).map_err(|err| format!("{err:#}"))?;
        let mut all = m.saved.clone();
        if let Some(s) = all.get_mut(i) {
            *s = steps;
        }
        let (u, size) = used(m, &all);
        if u > size {
            return Err(format!(
                "The macros would take {u} bytes; the keyboard has room for {size}."
            ));
        }
        Ok(())
    });
    let error = r.err().unwrap_or_default();
    update_slot(i, |s| s.error = ss(error));
}

fn macro_save(i: usize, text: String) {
    let busy = with(|e| {
        if e.macros.writing {
            e.macros.queue.retain(|(n, _)| *n != i);
            e.macros.queue.push((i, text.clone()));
            true
        } else {
            false
        }
    });
    if busy {
        return;
    }
    let prepared = with(|e| {
        let m = &e.macros;
        let t = m.table.ok_or_else(|| "too old to edit".to_owned())?;
        if macro_texts(m).get(i) == Some(&text) {
            return Ok(None);
        }
        let steps = macros::from_text(&text, t, &[]).map_err(|err| format!("{err:#}"))?;
        let mut all = m.saved.clone();
        match all.get_mut(i) {
            Some(s) => *s = steps,
            None => return Ok(None),
        }
        let (u, size) = used(m, &all);
        if u > size {
            return Err(format!(
                "The macros would take {u} bytes; the keyboard has room for {size}."
            ));
        }
        Ok(Some((e.device.clone(), all)))
    });
    let (device, all) = match prepared {
        Ok(Some(x)) => x,
        Ok(None) => return next_macro(),
        Err(err) => {
            update_slot(i, |s| s.error = ss(err));
            return next_macro();
        }
    };
    let Some(b) = backend() else { return };
    with(|e| e.macros.writing = true);
    update_slot(i, |s| {
        s.pending = true;
        s.error = ss("");
    });
    let sent = all.clone();
    b.call(
        Request::Set {
            device: device.clone(),
            setting: "macros".into(),
            value: Value::Macros(all),
        },
        move |r| {
            if with(|e| e.device != device) {
                return;
            }
            with(|e| {
                e.macros.writing = false;
                if r.is_ok() {
                    e.macros.saved = sent;
                }
            });
            update_slot(i, |s| {
                s.pending = false;
                if let Err(err) = &r {
                    s.error = ss(format!("The keyboard didn't keep this macro: {err}"));
                }
            });
            render_macros(false);
            next_macro();
        },
    );
}

fn next_macro() {
    let next = with(|e| {
        if e.macros.queue.is_empty() {
            None
        } else {
            Some(e.macros.queue.remove(0))
        }
    });
    if let Some((i, text)) = next {
        macro_save(i, text);
    }
}

// ---------------------------------------------------------------------------
// The keyboard definition (device page)
// ---------------------------------------------------------------------------

/// "file qk75.json 2026-12-03" → "from file qk75.json, 2026-12-03".
pub fn source_text(source: &str) -> String {
    match source.rsplit_once(' ') {
        Some((what, date)) if date.len() == 10 && date.as_bytes()[4] == b'-' => {
            format!("from {what}, {date}")
        }
        _ => source.to_owned(),
    }
}

fn definition_state(busy: bool, missing: Option<bool>, note: &str) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.definition.busy = busy;
        if let Some(m) = missing {
            s.definition.missing = m;
        }
        s.definition.note = note.to_owned();
    });
    crate::render_definition();
}

fn send_definition(device: String, json: String, source: String) {
    let Some(b) = backend() else { return };
    definition_state(true, None, "");
    b.call(
        Request::SetDefinition {
            device,
            json,
            source,
        },
        |r| match r {
            Ok(_) => {
                definition_state(false, Some(false), "");
                reopen_device();
            }
            Err(e) => definition_state(false, None, &e),
        },
    );
}

/// The device was opened again with another definition: read its
/// settings again (they changed), even though its id didn't.
fn reopen_device() {
    STATE.with(|s| s.borrow_mut().settings = None);
    reload_devices(false);
}

pub fn definition_file(device: String) {
    std::thread::spawn(move || {
        let Some(path) = crate::system::pick_definition_file() else {
            return;
        };
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .to_owned();
        let read = std::fs::metadata(&path)
            .map_err(|e| e.to_string())
            .and_then(|m| {
                if m.len() > 1 << 20 {
                    Err("The file is larger than 1 MB, so it isn't a keyboard definition.".into())
                } else {
                    std::fs::read_to_string(&path).map_err(|e| e.to_string())
                }
            });
        let _ = slint::invoke_from_event_loop(move || match read {
            Ok(json) => send_definition(device, json, format!("file {name} {}", today())),
            Err(e) => definition_state(false, None, &format!("Couldn't read {name}: {e}")),
        });
    });
}

pub fn definition_download(device: String) {
    let Some((vid, pid)) = STATE.with(|s| {
        s.borrow()
            .devices
            .iter()
            .find(|d| d.id == device)
            .and_then(|d| d.usb_id)
    }) else {
        return;
    };
    definition_state(true, None, "");
    let id = u32::from(vid) << 16 | u32::from(pid);
    let url = format!("https://www.usevia.app/definitions/v3/{id}.json");
    std::thread::spawn(move || {
        let r = openperiph_registry::fetch::fetch_https(&url, 1 << 20);
        let _ = slint::invoke_from_event_loop(move || match r {
            Ok(bytes) => match String::from_utf8(bytes) {
                // A board the library doesn't have gets the VIA app's own
                // page (200, HTML), not a 404.
                Ok(json) if !json.trim_start().starts_with('{') => {
                    definition_state(false, Some(true), "")
                }
                Ok(json) => send_definition(device, json, format!("usevia.app {}", today())),
                Err(_) => definition_state(
                    false,
                    None,
                    "The VIA library sent something that isn't text.",
                ),
            },
            Err(e) => {
                let e = format!("{e:#}");
                if e.contains("404") {
                    definition_state(false, Some(true), "");
                } else {
                    definition_state(
                        false,
                        None,
                        &format!("Couldn't download the definition: {e}"),
                    );
                }
            }
        });
    });
}

pub fn definition_remove(device: String) {
    let Some(b) = backend() else { return };
    b.call(Request::RemoveDefinition { device }, |r| match r {
        Ok(_) => reopen_device(),
        Err(e) => definition_state(false, None, &e),
    });
}

// ---------------------------------------------------------------------------
// Wiring
// ---------------------------------------------------------------------------

pub fn wire(ui: &crate::MainWindow) {
    let a = ui.global::<KeymapActions>();
    a.on_back(|| {
        if let Some(ui) = window() {
            let cur = ui.get_current();
            ui.invoke_go(ss("device"), cur);
        }
    });
    a.on_layer(|l| {
        with(|e| e.keymap.layer = l.max(0) as usize);
        render();
    });
    a.on_select(|i| {
        with(|e| e.keymap.selected = i.max(0) as usize);
        render();
    });
    a.on_move(move_selection);
    a.on_category(|i| {
        with(|e| {
            e.keymap.tab = i.max(0) as usize;
            fill_picks(&mut e.keymap);
        });
        render();
    });
    a.on_search(|q| {
        with(|e| {
            e.keymap.search = q.to_string();
            fill_picks(&mut e.keymap);
        });
        render();
    });
    a.on_pick(|i| {
        if let Some(code) = with(|e| e.keymap.picks.get(i.max(0) as usize).copied()) {
            assign(code);
        }
    });
    a.on_layer_kind(|i| {
        with(|e| e.keymap.layer_kind = (i.max(0) as usize).min(LayerKey::ALL.len() - 1));
        render();
    });
    a.on_target_layer(|i| {
        with(|e| e.keymap.target_layer = i.max(0) as usize);
        render();
    });
    a.on_assign_layer(|| {
        let code = with(|e| {
            let k = &e.keymap;
            k.table?
                .layer_key(LayerKey::ALL[k.layer_kind], k.target_layer as u8)
                .ok()
        });
        if let Some(code) = code {
            assign(code);
        }
    });
    a.on_any_changed(|text| {
        with(|e| {
            let k = &mut e.keymap;
            k.any_text.clear();
            k.any_error.clear();
            if text.trim().is_empty() {
                return;
            }
            let Some(t) = k.table else { return };
            match t.parse(&text, &k.custom) {
                Ok(code) if t.is_forbidden(code) => {
                    k.any_error = "That key restarts the keyboard or clears its memory, so OpenPeriph doesn't assign it.".into();
                }
                Ok(code) => k.any_text = explain(k, code),
                Err(err) => k.any_error = format!("{err:#}"),
            }
        });
        render();
    });
    a.on_assign_any(|text| {
        let code = with(|e| {
            let k = &e.keymap;
            k.table?.parse(&text, &k.custom).ok()
        });
        if let Some(code) = code {
            assign(code);
        }
    });
    a.on_undo(undo);
    a.on_show_backups(show_backups);
    a.on_backup_now(|| {
        let Some(b) = backend() else { return };
        let device = with(|e| e.device.clone());
        b.call(Request::Backup { device }, backups_reply);
    });
    a.on_restore(|name, confirmed| restore(name.to_string(), confirmed));
    a.on_restore_cancel(|| {
        with(|e| {
            e.keymap.confirm.clear();
            e.keymap.preview = None;
        });
        render();
    });
    a.on_show_older(|show| {
        with(|e| e.keymap.show_older = show);
        render();
    });
    a.on_show_code(|show| {
        with(|e| e.keymap.show_code = show);
        render();
    });
    a.on_macro_check(|i, text| macro_check(i.max(0) as usize, &text));
    a.on_macro_save(|i, text| macro_save(i.max(0) as usize, text.to_string()));
}

/// Summary for the device page's Keymap and Macros rows.
pub fn row_summary(kind: &SettingKind, value: Option<&Value>) -> String {
    match (kind, value) {
        (SettingKind::Keymap(spec), _) => {
            format!("{} layers · {} keys", spec.layers, spec.keys.len())
        }
        (SettingKind::Macro(spec), Some(Value::Macros(m))) => {
            let n = m.iter().filter(|s| !s.is_empty()).count();
            format!("{n} of {} in use", spec.count)
        }
        (SettingKind::Macro(spec), _) => format!("{} macros", spec.count),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_caps_put_two_words_on_two_lines() {
        assert_eq!(cap_label("Page Down"), ("Page\nDown".into(), 4));
        assert_eq!(cap_label("Right Shift"), ("Right\nShift".into(), 5));
        assert_eq!(cap_label("Delete"), ("Delete".into(), 6));
        assert_eq!(cap_label("MO 1"), ("MO 1".into(), 4));
        assert_eq!(cap_label("Vol Up Big"), ("Vol\nUp Big".into(), 6));
    }

    #[test]
    fn sources_read_as_words() {
        assert_eq!(
            source_text("file qk75.json 2026-12-03"),
            "from file qk75.json, 2026-12-03"
        );
        assert_eq!(
            source_text("usevia.app 2026-12-04"),
            "from usevia.app, 2026-12-04"
        );
        assert_eq!(source_text("odd"), "odd");
    }

    #[test]
    fn times_read_as_days() {
        let now = 1_764_790_000; // 2025-12-03 19:26
        assert_eq!(when_local(now - 3600, now), "Today, 18:26");
        assert_eq!(when_local(now - 86400, now), "Yesterday, 19:26");
        assert_eq!(when_local(now - 5 * 86400, now), "28 Nov, 19:26");
        assert_eq!(when_local(0, now), "1 Jan 1970, 00:00");
        for days in [0, 59, 60, 365, 20_425] {
            let (y, m, d) = civil(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
    }

    #[test]
    fn older_copies_before_editing_fold_away() {
        let b = |kind: &str, name: &str| BackupInfo {
            name: name.into(),
            kind: kind.into(),
            taken: 0,
        };
        let all = [
            b("before-edit", "b5"),
            b("manual", "m1"),
            b("before-edit", "b4"),
            b("before-edit", "b3"),
            b("before-edit", "b2"),
            b("before-edit", "b1"),
            b("original", "original"),
        ];
        let (shown, older) = visible_backups(&all, false);
        let names: Vec<&str> = shown.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["b5", "m1", "b4", "b3", "original"]);
        assert_eq!(older, 2);
        assert_eq!(visible_backups(&all, true).0.len(), 7);
    }

    #[test]
    fn a_restore_says_what_goes_back() {
        let now = vec![vec![1, 2, 3], vec![4, 5, 6]];
        let backup = vec![vec![1, 9, 3], vec![7, 5, 8]];
        let d = differences(&now, &backup);
        assert_eq!(d, [(0, 1, 2, 9), (1, 0, 4, 7), (1, 2, 6, 8)]);
        assert_eq!(
            differences_text(&d, 2),
            "3 keys go back: 1 on Layer 0, 2 on Layer 1. Changed keys are outlined on the keyboard."
        );
        assert_eq!(
            differences_text(&[], 2),
            "The keymap already matches this backup."
        );
    }
}
