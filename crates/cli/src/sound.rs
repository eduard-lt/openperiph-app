//! `openperiph sound`: Windows sound devices, straight from Windows (no
//! service needed).

use anyhow::{bail, Result};
use openperiph_audio::{self as audio, eq, Endpoint, Flow, Panel};

pub const USAGE: &str = "usage: sound [list]
       sound default <device>          make it the default (apps, media and calls)
       sound volume <device> [0-100]
       sound mute <device> on|off
       sound enable|disable <device>   turn a device on or off
       sound info <device>             balance, format, formats it takes, enhancements
       sound balance <device> <-100..100>
       sound format <device> <bits> <hz>   e.g. `format realtek 24 48000`
       sound enhancements <device> on|off
       sound eq <device> [<preset> | g1,g2,...,g10]   (needs Equalizer APO)
            presets: flat, bass, treble, loudness, voice, night; gains in dB, 31 Hz … 16 kHz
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
        ["info", what] => {
            let list = all()?;
            let e = audio::find(&list, what)?;
            let d = audio::details(&e.id)?;
            println!("{}", e.name);
            if let Some(v) = d.volume {
                println!(
                    "  volume       {} %{}",
                    v.percent,
                    if v.muted { ", muted" } else { "" }
                );
            }
            if let Some(b) = d.balance {
                println!("  balance      {b} (-100 left … 100 right)");
            }
            if let Some(f) = d.format {
                println!("  format       {f}, {} channels", f.channels);
            }
            let fs: Vec<String> = d.formats.iter().map(|f| f.to_string()).collect();
            if !fs.is_empty() {
                println!("  takes        {}", fs.join("; "));
            }
            match d.enhancements {
                Some(on) => println!("  enhancements {}", if on { "on" } else { "off" }),
                None => println!("  enhancements (driver doesn't say)"),
            }
            Ok(())
        }
        ["balance", what, b] => {
            let list = all()?;
            audio::set_balance(&audio::find(&list, what)?.id, b.parse()?)
        }
        ["format", what, bits, rate] => {
            let list = all()?;
            let e = audio::find(&list, what)?;
            let channels = audio::details(&e.id)?.format.map_or(2, |f| f.channels);
            audio::set_format(
                &e.id,
                audio::Format {
                    rate: rate.parse()?,
                    bits: bits.parse()?,
                    channels,
                },
            )
        }
        ["enhancements", what, on] => {
            let list = all()?;
            audio::set_enhancements(&audio::find(&list, what)?.id, on_off(on)?)
        }
        ["eq", what, rest @ ..] => {
            let list = all()?;
            let e = audio::find(&list, what)?;
            let Some(apo) = audio::equalizer_apo() else {
                bail!("Equalizer APO isn't installed (https://sourceforge.net/projects/equalizerapo/)");
            };
            match rest {
                [] => {
                    let g = apo.get(&e.id);
                    let name = eq::preset_of(&g).map_or("Custom", |i| eq::PRESETS[i].0);
                    let bands: Vec<String> = eq::BANDS
                        .iter()
                        .zip(g)
                        .map(|(f, v)| format!("{f}:{v}"))
                        .collect();
                    println!("{}: {name}  {}", e.name, bands.join(" "));
                    if audio::apo_attached(&e.id) == Some(false) {
                        println!("  (Equalizer APO isn't set up on this device: add it in its Configurator)");
                    }
                }
                [arg] => {
                    let g = match eq::PRESETS
                        .iter()
                        .find(|(n, _)| n.to_lowercase().starts_with(&arg.to_lowercase()))
                    {
                        Some((_, g)) => *g,
                        None => {
                            let v: Vec<i8> = arg
                                .split(',')
                                .map(|x| x.trim().parse::<i8>())
                                .collect::<Result<_, _>>()?;
                            let g: eq::Gains =
                                v.try_into().map_err(|_| anyhow::anyhow!("give 10 gains"))?;
                            g.map(|x| x.clamp(-eq::MAX_DB, eq::MAX_DB))
                        }
                    };
                    apo.set(&e.id, g)?;
                }
                _ => bail!(USAGE),
            }
            Ok(())
        }
        ["panel"] => audio::open_panel(Panel::Playback),
        ["panel", "recording"] => audio::open_panel(Panel::Recording),
        ["realtek"] => audio::open_realtek_console(),
        _ => bail!(USAGE),
    }
}
