//! Sound: Windows' sound devices on Home's Sound card and the Sound page.
//! Straight from Windows (`openperiph-audio`), not through the service:
//! the window reads them when Home or the Sound page opens and after each
//! change. Calls run on one worker thread, so a slow switch never stalls
//! the window; volume drags send only the newest value.

use std::cell::RefCell;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};

use openperiph_audio::{self as audio, eq, Details, Endpoint, Flow, Panel, Volume};

use crate::{model_of, ss, window, SoundDetail, SoundDevice, SoundState};

/// What Windows said last.
#[derive(Default, Clone, PartialEq)]
struct Snapshot {
    outputs: Vec<Endpoint>,
    inputs: Vec<Endpoint>,
    volume: Option<Volume>,
    realtek: bool,
    error: Option<String>,
}

#[derive(Default)]
struct Sound {
    snap: Snapshot,
    /// Read at least once and Windows answered.
    available: bool,
    /// `--demo`: sample devices, nothing sent to Windows.
    demo: bool,
    /// The device whose options are open on the Sound page.
    open: Option<Open>,
    /// Jobs on the sound thread not answered yet (the poll waits for them).
    busy: u32,
}

/// The open device's options.
#[derive(Default)]
struct Open {
    id: String,
    output: bool,
    realtek: bool,
    loading: bool,
    details: Details,
    eq: Eq,
    error: Option<String>,
}

#[derive(Default, Clone, PartialEq)]
enum Eq {
    /// Inputs: no equalizer.
    #[default]
    None,
    /// Equalizer APO isn't installed.
    Missing,
    Ready {
        apo: eq::Apo,
        gains: eq::Gains,
        /// Equalizer APO isn't set up on this device.
        unattached: bool,
    },
}

thread_local! {
    static SOUND: RefCell<Sound> = RefCell::new(Sound::default());
}

type Job = Box<dyn FnOnce() + Send>;

fn worker() -> &'static Mutex<Sender<Job>> {
    static W: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
    W.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        std::thread::Builder::new()
            .name("sound".into())
            .spawn(move || {
                audio::com_init();
                for job in rx {
                    job();
                }
            })
            .expect("sound thread");
        Mutex::new(tx)
    })
}

/// Run `f` on the sound thread, then `done` with its result on the UI thread.
fn run<R: Send + 'static>(
    f: impl FnOnce() -> R + Send + 'static,
    done: impl FnOnce(R) + Send + 'static,
) {
    SOUND.with(|s| s.borrow_mut().busy += 1);
    let job: Job = Box::new(move || {
        let r = f();
        let _ = slint::invoke_from_event_loop(move || {
            SOUND.with(|s| {
                let mut s = s.borrow_mut();
                s.busy = s.busy.saturating_sub(1);
            });
            done(r)
        });
    });
    if let Ok(tx) = worker().lock() {
        let _ = tx.send(job);
    }
}

fn read() -> Snapshot {
    let (outputs, inputs) = match (
        audio::endpoints(Flow::Output),
        audio::endpoints(Flow::Input),
    ) {
        (Ok(o), Ok(i)) => (audio::sorted(o), audio::sorted(i)),
        (Err(e), _) | (_, Err(e)) => {
            return Snapshot {
                error: Some(format!("{e:#}")),
                ..Default::default()
            }
        }
    };
    let volume = outputs
        .iter()
        .find(|e| e.default)
        .and_then(|e| audio::volume(&e.id).ok());
    let realtek = audio::realtek_console_installed()
        && outputs.iter().chain(&inputs).any(Endpoint::is_realtek);
    Snapshot {
        outputs,
        inputs,
        volume,
        realtek,
        error: None,
    }
}

/// Read the devices again (Home or the Sound page opened, or after a change).
pub fn refresh() {
    if SOUND.with(|s| s.borrow().demo) {
        render();
        return;
    }
    run(read, |snap| {
        let changed = SOUND.with(|s| {
            let mut s = s.borrow_mut();
            let was = s.available;
            s.available = snap.error.is_none();
            let changed = s.snap != snap || was != s.available;
            s.snap = snap;
            changed
        });
        if changed {
            render();
            if crate::home::on_home() {
                crate::home::render();
            }
        }
    });
}

/// Every 2 s while the window shows Home or Sound: notice changes made
/// elsewhere (volume keys, the default switched in Windows, a headset
/// plugged in). Skipped while a change of ours is on its way.
pub fn tick() {
    let page = crate::current_page();
    if page != "home" && page != "sound" {
        return;
    }
    let (busy, demo) = SOUND.with(|s| (s.borrow().busy, s.borrow().demo));
    if busy > 0 || demo || PENDING.load(Ordering::SeqCst) != -1 {
        return;
    }
    refresh();
}

/// Whether Home shows the Sound card.
pub fn available() -> bool {
    SOUND.with(|s| s.borrow().available)
}

fn row(e: &Endpoint) -> SoundDevice {
    SoundDevice {
        id: ss(&e.id),
        name: ss(if e.short.is_empty() {
            &e.name
        } else {
            &e.short
        }),
        detail: ss(&e.adapter),
        is_default: e.default,
        enabled: e.enabled,
    }
}

/// The outputs the card's menu offers: the working ones.
fn working(outputs: &[Endpoint]) -> Vec<&Endpoint> {
    outputs.iter().filter(|e| e.enabled).collect()
}

/// A name for the menu and the card: "Speakers · Realtek(R) Audio" reads
/// better than Windows' "Speakers (Realtek(R) Audio)", and the monitors'
/// "2 - Odyssey G73SH" keep theirs.
fn label(e: &Endpoint) -> String {
    match (e.short.as_str(), e.adapter.as_str()) {
        ("", _) => e.name.clone(),
        (s, "") => s.to_owned(),
        (s, a) if e.name.contains(a) && s != a => format!("{s} · {a}"),
        _ => e.name.clone(),
    }
}

fn state(s: &Sound) -> SoundState {
    let snap = &s.snap;
    let on = working(&snap.outputs);
    let names: Vec<_> = on.iter().map(|e| ss(label(e))).collect();
    let selected = on.iter().position(|e| e.default).map_or(-1, |i| i as i32);
    let output = snap
        .outputs
        .iter()
        .find(|e| e.default)
        .map(label)
        .unwrap_or_default();
    SoundState {
        available: s.available,
        output: ss(output),
        has_volume: snap.volume.is_some(),
        volume: snap.volume.map_or(0, |v| i32::from(v.percent)),
        muted: snap.volume.is_some_and(|v| v.muted),
        output_names: model_of(names),
        selected,
        outputs: model_of(snap.outputs.iter().map(row).collect()),
        inputs: model_of(snap.inputs.iter().map(row).collect()),
        realtek: snap.realtek,
        error: ss(snap.error.as_deref().map(friendly).unwrap_or_default()),
        open_id: ss(s.open.as_ref().map(|o| o.id.as_str()).unwrap_or_default()),
        detail: s.open.as_ref().map(detail).unwrap_or_default(),
    }
}

fn detail(o: &Open) -> SoundDetail {
    let d = &o.details;
    let formats: Vec<_> = d.formats.iter().map(|f| ss(f.to_string())).collect();
    let format = d
        .format
        .and_then(|f| d.formats.iter().position(|x| *x == f))
        .map_or(-1, |i| i as i32);
    let (eq_name, gains, preset, hint) = match &o.eq {
        Eq::None => ("none", eq::FLAT, -1, ""),
        Eq::Missing => ("missing", eq::FLAT, -1, ""),
        Eq::Ready {
            gains, unattached, ..
        } => (
            "ready",
            *gains,
            eq::preset_of(gains).map_or(eq::PRESETS.len() as i32, |i| i as i32),
            if *unattached {
                "Equalizer APO isn't set up on this device yet: tick it in Equalizer APO's Configurator, then restart."
            } else {
                "Through Equalizer APO. Applies to this device only."
            },
        ),
    };
    let mut presets: Vec<_> = eq::PRESETS.iter().map(|(n, _)| ss(*n)).collect();
    if preset == eq::PRESETS.len() as i32 {
        presets.push(ss("Custom"));
    }
    SoundDetail {
        loading: o.loading,
        output: o.output,
        realtek: o.realtek,
        has_volume: d.volume.is_some(),
        volume: d.volume.map_or(0, |v| i32::from(v.percent)),
        muted: d.volume.is_some_and(|v| v.muted),
        has_balance: d.balance.is_some(),
        balance: d.balance.map_or(0, i32::from),
        formats: model_of(formats),
        format,
        has_enhancements: d.enhancements.is_some(),
        enhancements: d.enhancements.unwrap_or(true),
        eq: ss(eq_name),
        eq_gains: model_of(gains.iter().map(|g| i32::from(*g)).collect()),
        eq_bands: model_of(
            eq::BANDS
                .iter()
                .map(|b| {
                    ss(if *b >= 1000 {
                        format!("{}k", b / 1000)
                    } else {
                        b.to_string()
                    })
                })
                .collect(),
        ),
        eq_presets: model_of(presets),
        eq_preset: preset,
        eq_hint: ss(hint),
        error: ss(o.error.as_deref().map(friendly).unwrap_or_default()),
    }
}

fn friendly(e: &str) -> String {
    let first = e.split(": ").next().unwrap_or(e);
    let mut s = first.to_owned();
    if let Some(c) = s.get_mut(0..1) {
        c.make_ascii_uppercase();
    }
    if !s.ends_with('.') {
        s.push('.');
    }
    s
}

pub fn render() {
    let Some(ui) = window() else { return };
    let st = SOUND.with(|s| state(&s.borrow()));
    ui.set_sound(st);
}

fn failed(e: anyhow::Error) {
    SOUND.with(|s| s.borrow_mut().snap.error = Some(format!("{e:#}")));
    render();
}

/// Do `f` on the sound thread, then read everything again.
fn change(f: impl FnOnce() -> anyhow::Result<()> + Send + 'static) {
    if SOUND.with(|s| s.borrow().demo) {
        render();
        return;
    }
    run(f, |r| {
        if let Err(e) = r {
            failed(e);
        }
        refresh();
    });
}

pub fn make_default(id: &str) {
    SOUND.with(|s| {
        let mut s = s.borrow_mut();
        let snap = &mut s.snap;
        let flow = snap
            .outputs
            .iter()
            .chain(&snap.inputs)
            .find(|e| e.id == id)
            .map(|e| e.flow);
        let list = match flow {
            Some(Flow::Output) => &mut snap.outputs,
            Some(Flow::Input) => &mut snap.inputs,
            None => return,
        };
        for e in list.iter_mut() {
            e.default = e.id == id;
        }
        snap.error = None;
    });
    render();
    let id = id.to_owned();
    change(move || audio::set_default(&id));
}

pub fn pick_output(index: usize) {
    let id = SOUND.with(|s| {
        working(&s.borrow().snap.outputs)
            .get(index)
            .map(|e| e.id.clone())
    });
    if let Some(id) = id {
        make_default(&id);
    }
}

pub fn set_enabled(id: &str, on: bool) {
    SOUND.with(|s| {
        let mut s = s.borrow_mut();
        let snap = &mut s.snap;
        for e in snap.outputs.iter_mut().chain(snap.inputs.iter_mut()) {
            if e.id == id {
                e.enabled = on;
            }
        }
        snap.error = None;
    });
    render();
    let id = id.to_owned();
    change(move || audio::set_enabled(&id, on));
}

/// The newest volume asked for while one is on its way (-1: none).
static PENDING: AtomicI32 = AtomicI32::new(-1);

pub fn set_volume(percent: i32) {
    let p = percent.clamp(0, 100);
    let id = SOUND.with(|s| {
        let mut s = s.borrow_mut();
        let id = s.snap.outputs.iter().find(|e| e.default)?.id.clone();
        if let Some(v) = s.snap.volume.as_mut() {
            v.percent = p as u8;
        }
        Some(id)
    });
    let Some(id) = id else { return };
    if SOUND.with(|s| s.borrow().demo) {
        return;
    }
    // Only one job at a time; it sends whatever is newest when it runs.
    if PENDING.swap(p, Ordering::SeqCst) == -1 {
        run(
            move || {
                let v = PENDING.swap(-1, Ordering::SeqCst);
                if v >= 0 {
                    audio::set_volume(&id, v as u8)
                } else {
                    Ok(())
                }
            },
            |r| {
                if let Err(e) = r {
                    failed(e);
                }
            },
        );
    }
}

pub fn set_muted(muted: bool) {
    let id = SOUND.with(|s| {
        let mut s = s.borrow_mut();
        if let Some(v) = s.snap.volume.as_mut() {
            v.muted = muted;
        }
        s.snap
            .outputs
            .iter()
            .find(|e| e.default)
            .map(|e| e.id.clone())
    });
    render();
    if let Some(id) = id {
        change(move || audio::set_muted(&id, muted));
    }
}

pub fn open(what: &str) {
    if SOUND.with(|s| s.borrow().demo) {
        return;
    }
    if what == "equalizer-apo" {
        crate::system::open(APO_URL);
        return;
    }
    let r = match what {
        "recording" => audio::open_panel(Panel::Recording),
        "realtek" => audio::open_realtek_console(),
        _ => audio::open_panel(Panel::Playback),
    };
    if let Err(e) = r {
        failed(e);
    }
}

pub const APO_URL: &str = "https://sourceforge.net/projects/equalizerapo/";

// ---------------------------------------------------------------------------
// One device's options (Sound page)
// ---------------------------------------------------------------------------

fn read_open(id: String, output: bool) -> (Result<Details, String>, Eq) {
    let d = audio::details(&id).map_err(|e| format!("{e:#}"));
    let eq = if !output {
        Eq::None
    } else {
        match audio::equalizer_apo() {
            None => Eq::Missing,
            Some(apo) => Eq::Ready {
                gains: apo.get(&id),
                unattached: audio::apo_attached(&id) == Some(false),
                apo,
            },
        }
    };
    (d, eq)
}

/// Read the open device's options again (after opening it or a change).
fn load_open() {
    let Some((id, output)) = SOUND.with(|s| {
        let s = s.borrow();
        s.open.as_ref().map(|o| (o.id.clone(), o.output))
    }) else {
        return;
    };
    if SOUND.with(|s| s.borrow().demo) {
        SOUND.with(|s| {
            if let Some(o) = s.borrow_mut().open.as_mut() {
                o.loading = false;
                o.details = demo_details();
                o.eq = if output {
                    Eq::Ready {
                        apo: eq::Apo {
                            config_dir: std::env::temp_dir(),
                        },
                        gains: eq::PRESETS[3].1,
                        unattached: false,
                    }
                } else {
                    Eq::None
                };
            }
        });
        render();
        return;
    }
    let want = id.clone();
    run(
        move || read_open(id, output),
        move |(d, eq)| {
            SOUND.with(|s| {
                let mut s = s.borrow_mut();
                let Some(o) = s.open.as_mut().filter(|o| o.id == want) else {
                    return;
                };
                o.loading = false;
                match d {
                    Ok(d) => o.details = d,
                    Err(e) => o.error = Some(e),
                }
                o.eq = eq;
            });
            render();
        },
    );
}

pub fn toggle(id: &str) {
    let same = SOUND.with(|s| s.borrow().open.as_ref().is_some_and(|o| o.id == id));
    SOUND.with(|s| {
        let mut s = s.borrow_mut();
        if same {
            s.open = None;
            return;
        }
        let e = s
            .snap
            .outputs
            .iter()
            .chain(&s.snap.inputs)
            .find(|e| e.id == id);
        let (output, realtek) = e.map_or((true, false), |e| {
            (e.flow == Flow::Output, e.is_realtek() && s.snap.realtek)
        });
        s.open = Some(Open {
            id: id.to_owned(),
            output,
            realtek,
            loading: true,
            ..Default::default()
        });
    });
    render();
    if !same {
        load_open();
    }
}

fn open_id() -> Option<String> {
    SOUND.with(|s| s.borrow().open.as_ref().map(|o| o.id.clone()))
}

fn open_failed(e: anyhow::Error) {
    SOUND.with(|s| {
        if let Some(o) = s.borrow_mut().open.as_mut() {
            o.error = Some(format!("{e:#}"));
        }
    });
    render();
}

/// Run a change to the open device, then read its options (and the list) again.
fn change_open(f: impl FnOnce(&str) -> anyhow::Result<()> + Send + 'static) {
    let Some(id) = open_id() else { return };
    if SOUND.with(|s| s.borrow().demo) {
        return;
    }
    SOUND.with(|s| {
        if let Some(o) = s.borrow_mut().open.as_mut() {
            o.error = None;
        }
    });
    run(
        move || f(&id),
        |r| {
            if let Err(e) = r {
                open_failed(e);
            }
            load_open();
            refresh();
        },
    );
}

/// Slider drags on the open device: only the newest value is sent.
type Latest = Mutex<Option<Box<dyn FnOnce() -> anyhow::Result<()> + Send>>>;

fn latest(slot: &'static Latest, f: impl FnOnce() -> anyhow::Result<()> + Send + 'static) {
    if SOUND.with(|s| s.borrow().demo) {
        return;
    }
    let was_empty = {
        let mut g = slot.lock().unwrap();
        let empty = g.is_none();
        *g = Some(Box::new(f));
        empty
    };
    if was_empty {
        run(
            move || match slot.lock().unwrap().take() {
                Some(f) => f(),
                None => Ok(()),
            },
            |r| {
                if let Err(e) = r {
                    open_failed(e);
                }
            },
        );
    }
}

static DEVICE_VOLUME: Latest = Mutex::new(None);
static BALANCE: Latest = Mutex::new(None);
static EQ_WRITE: Latest = Mutex::new(None);

fn with_open(f: impl FnOnce(&mut Open)) {
    SOUND.with(|s| {
        if let Some(o) = s.borrow_mut().open.as_mut() {
            f(o);
        }
    });
}

pub fn set_device_volume(v: i32) {
    let Some(id) = open_id() else { return };
    let p = v.clamp(0, 100) as u8;
    with_open(|o| {
        if let Some(vol) = o.details.volume.as_mut() {
            vol.percent = p;
        }
    });
    latest(&DEVICE_VOLUME, move || audio::set_volume(&id, p));
}

pub fn set_device_muted(m: bool) {
    with_open(|o| {
        if let Some(vol) = o.details.volume.as_mut() {
            vol.muted = m;
        }
    });
    render();
    change_open(move |id| audio::set_muted(id, m));
}

pub fn set_balance(b: i32) {
    let Some(id) = open_id() else { return };
    let b = b.clamp(-100, 100) as i8;
    with_open(|o| o.details.balance = Some(b));
    latest(&BALANCE, move || audio::set_balance(&id, b));
}

pub fn pick_format(i: usize) {
    let Some(f) = SOUND.with(|s| {
        let s = s.borrow();
        s.open
            .as_ref()
            .and_then(|o| o.details.formats.get(i).copied())
    }) else {
        return;
    };
    with_open(|o| o.details.format = Some(f));
    render();
    change_open(move |id| audio::set_format(id, f));
}

pub fn set_enhancements(on: bool) {
    with_open(|o| o.details.enhancements = Some(on));
    render();
    change_open(move |id| audio::set_enhancements(id, on));
}

fn write_eq(gains: eq::Gains) {
    let Some(id) = open_id() else { return };
    let mut apo = None;
    with_open(|o| {
        if let Eq::Ready {
            gains: g, apo: a, ..
        } = &mut o.eq
        {
            *g = gains;
            apo = Some(a.clone());
        }
    });
    render();
    if let Some(apo) = apo {
        latest(&EQ_WRITE, move || apo.set(&id, gains));
    }
}

pub fn eq_preset(i: usize) {
    if let Some((_, g)) = eq::PRESETS.get(i) {
        write_eq(*g);
    }
}

pub fn eq_band(band: usize, db: i32) {
    let mut gains = None;
    with_open(|o| {
        if let Eq::Ready { gains: g, .. } = &o.eq {
            gains = Some(*g);
        }
    });
    if let (Some(mut g), true) = (gains, band < eq::BANDS.len()) {
        g[band] = db.clamp(-i32::from(eq::MAX_DB), i32::from(eq::MAX_DB)) as i8;
        write_eq(g);
    }
}

fn demo_details() -> Details {
    let f = |rate, bits| audio::Format {
        rate,
        bits,
        channels: 2,
    };
    Details {
        volume: Some(Volume {
            percent: 32,
            muted: false,
        }),
        balance: Some(0),
        format: Some(f(48_000, 24)),
        formats: vec![
            f(44_100, 16),
            f(48_000, 16),
            f(44_100, 24),
            f(48_000, 24),
            f(96_000, 24),
            f(192_000, 24),
        ],
        enhancements: Some(true),
    }
}

/// `--demo`: devices like the ones on a desk with a Realtek board.
pub fn demo() {
    fn ep(name: &str, short: &str, adapter: &str, flow: Flow, on: bool, def: bool) -> Endpoint {
        Endpoint {
            id: name.to_lowercase(),
            name: name.into(),
            short: short.into(),
            adapter: adapter.into(),
            flow,
            enabled: on,
            default: def,
            default_comms: def,
        }
    }
    let out = Flow::Output;
    let inp = Flow::Input;
    SOUND.with(|s| {
        *s.borrow_mut() = Sound {
            snap: Snapshot {
                outputs: vec![
                    ep(
                        "Headphones (Arctis Nova 7)",
                        "Headphones",
                        "Arctis Nova 7",
                        out,
                        true,
                        true,
                    ),
                    ep(
                        "Speakers (Realtek(R) Audio)",
                        "Speakers",
                        "Realtek(R) Audio",
                        out,
                        true,
                        false,
                    ),
                    ep(
                        "2 - Odyssey G73SH (AMD High Definition Audio Device)",
                        "2 - Odyssey G73SH",
                        "AMD High Definition Audio Device",
                        out,
                        true,
                        false,
                    ),
                    ep(
                        "SteelSeries Sonar - Gaming (SteelSeries Sonar Virtual Audio Device)",
                        "SteelSeries Sonar - Gaming",
                        "SteelSeries Sonar Virtual Audio Device",
                        out,
                        false,
                        false,
                    ),
                ],
                inputs: vec![
                    ep(
                        "Microphone (Arctis Nova 7)",
                        "Microphone",
                        "Arctis Nova 7",
                        inp,
                        true,
                        true,
                    ),
                    ep(
                        "Stereo Mix (Realtek(R) Audio)",
                        "Stereo Mix",
                        "Realtek(R) Audio",
                        inp,
                        false,
                        false,
                    ),
                ],
                volume: Some(Volume {
                    percent: 32,
                    muted: false,
                }),
                realtek: true,
                error: None,
            },
            available: true,
            demo: true,
            ..Default::default()
        };
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ep(name: &str, short: &str, adapter: &str) -> Endpoint {
        Endpoint {
            id: name.into(),
            name: name.into(),
            short: short.into(),
            adapter: adapter.into(),
            flow: Flow::Output,
            enabled: true,
            default: false,
            default_comms: false,
        }
    }

    #[test]
    fn labels_read_as_device_then_hardware() {
        let e = ep(
            "Speakers (Realtek(R) Audio)",
            "Speakers",
            "Realtek(R) Audio",
        );
        assert_eq!(label(&e), "Speakers · Realtek(R) Audio");
        // Windows' own name when it isn't "short (adapter)".
        let m = ep(
            "2 - Odyssey G73SH (AMD High Definition Audio Device)",
            "2 - Odyssey G73SH",
            "AMD High Definition Audio Device",
        );
        assert_eq!(
            label(&m),
            "2 - Odyssey G73SH · AMD High Definition Audio Device"
        );
        let odd = ep("Thing", "", "");
        assert_eq!(label(&odd), "Thing");
    }

    #[test]
    fn errors_read_as_a_sentence() {
        assert_eq!(
            friendly("Windows didn't switch the default sound device: 0x80070005"),
            "Windows didn't switch the default sound device."
        );
        assert_eq!(
            friendly("sound devices are only supported on Windows for now"),
            "Sound devices are only supported on Windows for now."
        );
    }

    #[test]
    fn the_menu_offers_working_outputs_only() {
        let mut off = ep("Off", "Off", "");
        off.enabled = false;
        let list = vec![ep("A", "A", ""), off, ep("B", "B", "")];
        let names: Vec<&str> = working(&list).iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["A", "B"]);
    }
}
