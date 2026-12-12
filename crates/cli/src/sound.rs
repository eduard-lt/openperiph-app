//! `openperiph sound`: Windows sound devices, straight from Windows (no
//! service needed).

use anyhow::{bail, Result};
use openperiph_audio::{self as audio, Endpoint, Flow, Panel};

pub const USAGE: &str = "usage: sound [list]
       sound default <device>          make it the default (apps, media and calls)
       sound volume <device> [0-100]
       sound mute <device> on|off
       sound enable|disable <device>   turn a device on or off
       sound panel [recording]         open the Sound control panel
       sound realtek                   open Realtek Audio Console
  <device> = a piece of its name (`realtek`, `arctis`) or its id";

fn all() -> Result<Vec<Endpoint>> {
    let mut v = audio::endpoints(Flow::Output)?;
    v.extend(audio::endpoints(Flow::Input)?);
    Ok(audio::sorted(v))
}

fn on_off(s: &str) -> Result<bool> {
    match s {
        "on" | "true" | "1" => Ok(true),
        "off" | "false" | "0" => Ok(false),
        _ => bail!("expected on or off, got '{s}'"),
    }
}

pub fn run(args: &[String]) -> Result<()> {
    audio::com_init();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        [] | ["list"] => {
            let list = all()?;
            let mut last = None;
            for e in &list {
                if last != Some(e.flow) {
                    println!(
                        "{}",
                        if e.flow == Flow::Output {
                            "Outputs"
                        } else {
                            "Inputs"
                        }
                    );
                    last = Some(e.flow);
                }
                let mut tags = vec![];
                if e.default {
                    tags.push("default".to_owned());
                }
                if e.default_comms && !e.default {
                    tags.push("default for calls".to_owned());
                }
                if !e.enabled {
                    tags.push("off".to_owned());
                } else if let Ok(v) = audio::volume(&e.id) {
                    tags.push(format!(
                        "{} %{}",
                        v.percent,
                        if v.muted { " muted" } else { "" }
                    ));
                }
                println!("  {:<44} {}", e.name, tags.join(", "));
            }
            Ok(())
        }
        ["default", what] => {
            let list = all()?;
            let e = audio::find(&list, what)?;
            if !e.enabled {
                bail!("{} is turned off; `sound enable` it first", e.name);
            }
            audio::set_default(&e.id)?;
            println!("{} is now the default.", e.name);
            Ok(())
        }
        ["volume", what] => {
            let list = all()?;
            let e = audio::find(&list, what)?;
            let v = audio::volume(&e.id)?;
            println!(
                "{}: {} %{}",
                e.name,
                v.percent,
                if v.muted { ", muted" } else { "" }
            );
            Ok(())
        }
        ["volume", what, pct] => {
            let list = all()?;
            let e = audio::find(&list, what)?;
            let p: u8 = pct.trim_end_matches('%').parse()?;
            audio::set_volume(&e.id, p.min(100))?;
            Ok(())
        }
        ["mute", what, on] => {
            let list = all()?;
            audio::set_muted(&audio::find(&list, what)?.id, on_off(on)?)
        }
        [cmd @ ("enable" | "disable"), what] => {
            let list = all()?;
            let e = audio::find(&list, what)?;
            audio::set_enabled(&e.id, *cmd == "enable")?;
            println!(
                "{} is now {}.",
                e.name,
                if *cmd == "enable" { "on" } else { "off" }
            );
            Ok(())
        }
        ["panel"] => audio::open_panel(Panel::Playback),
        ["panel", "recording"] => audio::open_panel(Panel::Recording),
        ["realtek"] => audio::open_realtek_console(),
        _ => bail!(USAGE),
    }
}
