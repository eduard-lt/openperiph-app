//! Sound: Windows' sound devices on Home's Sound card and the Sound page.
//! Straight from Windows (`openperiph-audio`), not through the service:
//! the window reads them when Home or the Sound page opens and after each
//! change. Calls run on one worker thread, so a slow switch never stalls
//! the window; volume drags send only the newest value.

use std::cell::RefCell;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};

use openperiph_audio::{self as audio, Endpoint, Flow, Panel, Volume};

use crate::{model_of, ss, window, SoundDevice, SoundState};

/// What Windows said last.
#[derive(Default, Clone)]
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
    let job: Job = Box::new(move || {
        let r = f();
        let _ = slint::invoke_from_event_loop(move || done(r));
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
        SOUND.with(|s| {
            let mut s = s.borrow_mut();
            s.available = snap.error.is_none();
            s.snap = snap;
        });
        render();
        if crate::home::on_home() {
            crate::home::render();
        }
    });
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
    let r = match what {
        "recording" => audio::open_panel(Panel::Recording),
        "realtek" => audio::open_realtek_console(),
        _ => audio::open_panel(Panel::Playback),
    };
    if let Err(e) = r {
        failed(e);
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
