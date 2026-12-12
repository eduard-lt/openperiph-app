//! Windows Core Audio: IMMDeviceEnumerator for the list, IAudioEndpointVolume
//! for volume and mute, IPolicyConfig for the default device and on/off.

use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::process::Command;

use crate::{Details, Endpoint, Flow, Format, Panel, Volume};
use anyhow::{Context, Result};
use windows::core::{GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eMultimedia, eRender, EDataFlow, ERole, IAudioClient,
    IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_SHAREMODE_EXCLUSIVE, DEVICE_STATE,
    DEVICE_STATE_ACTIVE, DEVICE_STATE_DISABLED, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
    WAVEFORMATEXTENSIBLE_0,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
};

/// The Sound control panel's policy object (CPolicyConfigClient).
const POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

#[allow(non_snake_case)]
mod policy_config {
    use std::ffi::c_void;

    use windows::core::{HRESULT, PCWSTR};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::ERole;
    use windows_core::{IUnknown, IUnknown_Vtbl};

    /// IPolicyConfig (Windows 7 and later). Undocumented; the method order is
    /// the vtable layout and must not change. Only the last two are called.
    #[windows_core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    pub unsafe trait IPolicyConfig: IUnknown {
        fn GetMixFormat(&self, id: PCWSTR, format: *mut *mut c_void) -> HRESULT;
        fn GetDeviceFormat(&self, id: PCWSTR, default: i32, format: *mut *mut c_void) -> HRESULT;
        fn ResetDeviceFormat(&self, id: PCWSTR) -> HRESULT;
        fn SetDeviceFormat(&self, id: PCWSTR, endpoint: *mut c_void, mix: *mut c_void) -> HRESULT;
        fn GetProcessingPeriod(
            &self,
            id: PCWSTR,
            default: i32,
            def: *mut i64,
            min: *mut i64,
        ) -> HRESULT;
        fn SetProcessingPeriod(&self, id: PCWSTR, period: *mut i64) -> HRESULT;
        fn GetShareMode(&self, id: PCWSTR, mode: *mut c_void) -> HRESULT;
        fn SetShareMode(&self, id: PCWSTR, mode: *mut c_void) -> HRESULT;
        // `fx`: the endpoint's FxProperties store (enhancement settings)
        // rather than its Properties.
        fn GetPropertyValue(
            &self,
            id: PCWSTR,
            fx: i32,
            key: *const PROPERTYKEY,
            value: *mut c_void,
        ) -> HRESULT;
        fn SetPropertyValue(
            &self,
            id: PCWSTR,
            fx: i32,
            key: *const PROPERTYKEY,
            value: *mut c_void,
        ) -> HRESULT;
        fn SetDefaultEndpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
        fn SetEndpointVisibility(&self, id: PCWSTR, visible: i32) -> HRESULT;
    }

    // The generated methods are private to this module.
    pub fn set_default(p: &IPolicyConfig, id: &[u16], role: ERole) -> HRESULT {
        unsafe { p.SetDefaultEndpoint(PCWSTR(id.as_ptr()), role) }
    }
    pub fn set_visible(p: &IPolicyConfig, id: &[u16], on: bool) -> HRESULT {
        unsafe { p.SetEndpointVisibility(PCWSTR(id.as_ptr()), on as i32) }
    }
    /// The format set in the panel's Advanced tab (CoTaskMem; caller frees).
    pub fn device_format(p: &IPolicyConfig, id: &[u16], out: *mut *mut c_void) -> HRESULT {
        unsafe { p.GetDeviceFormat(PCWSTR(id.as_ptr()), 0, out) }
    }
    pub fn set_device_format(
        p: &IPolicyConfig,
        id: &[u16],
        endpoint: *mut c_void,
        mix: *mut c_void,
    ) -> HRESULT {
        unsafe { p.SetDeviceFormat(PCWSTR(id.as_ptr()), endpoint, mix) }
    }
    pub fn get_fx(p: &IPolicyConfig, id: &[u16], key: &PROPERTYKEY, v: *mut c_void) -> HRESULT {
        unsafe { p.GetPropertyValue(PCWSTR(id.as_ptr()), 1, key, v) }
    }
    pub fn set_fx(p: &IPolicyConfig, id: &[u16], key: &PROPERTYKEY, v: *mut c_void) -> HRESULT {
        unsafe { p.SetPropertyValue(PCWSTR(id.as_ptr()), 1, key, v) }
    }
}
use policy_config::IPolicyConfig;

const fn key(fmtid: u128, pid: u32) -> PROPERTYKEY {
    PROPERTYKEY {
        fmtid: GUID::from_u128(fmtid),
        pid,
    }
}
/// "Speakers (Realtek(R) Audio)"
const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = key(0xa45c254e_df1c_4efd_8020_67d146a850e0, 14);
/// "Speakers"
const PKEY_DEVICE_DESC: PROPERTYKEY = key(0xa45c254e_df1c_4efd_8020_67d146a850e0, 2);
/// "Realtek(R) Audio"
const PKEY_INTERFACE_FRIENDLY_NAME: PROPERTYKEY = key(0x026e516e_b814_414b_83cd_856d6fef4822, 2);

/// Initialise COM on this thread (multithreaded). Harmless if it already
/// is, in either model: the audio interfaces work in both.
pub fn com_init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

fn enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        .context("Windows' audio service didn't answer")
}

fn policy() -> Result<IPolicyConfig> {
    unsafe { CoCreateInstance(&POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) }
        .context("Windows didn't allow changing sound devices")
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Take a COM-allocated string.
unsafe fn take(p: PWSTR) -> String {
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as *const c_void));
    s
}

fn data_flow(f: Flow) -> EDataFlow {
    match f {
        Flow::Output => eRender,
        Flow::Input => eCapture,
    }
}

fn device_id(d: &IMMDevice) -> Result<String> {
    Ok(unsafe { take(d.GetId()?) })
}

fn text(d: &IMMDevice, k: &PROPERTYKEY) -> String {
    unsafe {
        let Ok(store) = d.OpenPropertyStore(STGM_READ) else {
            return String::new();
        };
        let Ok(mut v) = store.GetValue(k) else {
            return String::new();
        };
        let s = PropVariantToStringAlloc(&v)
            .map(|p| take(p))
            .unwrap_or_default();
        let _ = PropVariantClear(&mut v);
        s
    }
}

fn default_id(en: &IMMDeviceEnumerator, f: Flow, role: ERole) -> Option<String> {
    unsafe { en.GetDefaultAudioEndpoint(data_flow(f), role) }
        .ok()
        .and_then(|d| device_id(&d).ok())
}

/// The working and the turned-off devices of one direction. Unplugged and
/// absent ones (old HDMI monitors, a headset not connected) are left out,
/// as Windows' own pickers do.
pub fn endpoints(f: Flow) -> Result<Vec<Endpoint>> {
    let en = enumerator()?;
    let def = default_id(&en, f, eConsole);
    let comms = default_id(&en, f, eCommunications);
    let mask = DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_DISABLED.0);
    let all = unsafe { en.EnumAudioEndpoints(data_flow(f), mask) }
        .context("couldn't list sound devices")?;
    let mut out = Vec::new();
    for i in 0..unsafe { all.GetCount()? } {
        let d = unsafe { all.Item(i)? };
        let id = device_id(&d)?;
        let state = unsafe { d.GetState() }.unwrap_or(DEVICE_STATE_ACTIVE);
        let short = text(&d, &PKEY_DEVICE_DESC);
        let adapter = crate::clean_adapter(&text(&d, &PKEY_INTERFACE_FRIENDLY_NAME));
        let mut name = text(&d, &PKEY_DEVICE_FRIENDLY_NAME);
        if name.is_empty() {
            name = short.clone();
        }
        out.push(Endpoint {
            default: def.as_deref() == Some(id.as_str()),
            default_comms: comms.as_deref() == Some(id.as_str()),
            id,
            name,
            short,
            adapter,
            flow: f,
            enabled: state.0 & DEVICE_STATE_ACTIVE.0 != 0,
        });
    }
    Ok(out)
}

/// Make this the default device for everything: apps, media and calls,
/// like picking it in Windows' quick settings.
pub fn set_default(id: &str) -> Result<()> {
    let p = policy()?;
    let w = wide(id);
    for role in [eConsole, eMultimedia, eCommunications] {
        policy_config::set_default(&p, &w, role)
            .ok()
            .context("Windows didn't switch the default sound device")?;
    }
    Ok(())
}

/// Turn a device off or back on (Disable / Enable in the Sound control
/// panel). A turned-off device disappears from every app until enabled.
pub fn set_enabled(id: &str, on: bool) -> Result<()> {
    let p = policy()?;
    let w = wide(id);
    policy_config::set_visible(&p, &w, on)
        .ok()
        .with_context(|| {
            if on {
                "Windows didn't turn the sound device on"
            } else {
                "Windows didn't turn the sound device off"
            }
        })
}

fn endpoint_volume(id: &str) -> Result<IAudioEndpointVolume> {
    let en = enumerator()?;
    let w = wide(id);
    let d = unsafe { en.GetDevice(PCWSTR(w.as_ptr())) }.context("that sound device is gone")?;
    unsafe { d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }
        .context("that sound device has no volume control")
}

pub fn volume(id: &str) -> Result<Volume> {
    let v = endpoint_volume(id)?;
    unsafe {
        let level = v.GetMasterVolumeLevelScalar()?;
        let muted = v.GetMute()?.as_bool();
        Ok(Volume {
            percent: (level * 100.0).round().clamp(0.0, 100.0) as u8,
            muted,
        })
    }
}

pub fn set_volume(id: &str, percent: u8) -> Result<()> {
    let v = endpoint_volume(id)?;
    let level = f32::from(percent.min(100)) / 100.0;
    unsafe { v.SetMasterVolumeLevelScalar(level, std::ptr::null()) }?;
    Ok(())
}

pub fn set_muted(id: &str, muted: bool) -> Result<()> {
    let v = endpoint_volume(id)?;
    unsafe { v.SetMute(muted, std::ptr::null()) }?;
    Ok(())
}

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The classic Sound control panel, on its Playback or Recording page.
pub fn open_panel(p: Panel) -> Result<()> {
    let page = match p {
        Panel::Playback => "mmsys.cpl,,0",
        Panel::Recording => "mmsys.cpl,,1",
    };
    Command::new("control.exe")
        .arg(page)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .context("couldn't open the Sound control panel")?;
    Ok(())
}

/// Realtek's own app (the Microsoft Store "Realtek Audio Console"), for the
/// EQ, room and jack settings only its driver knows.
const REALTEK_CONSOLE: &str = "RealtekSemiconductorCorp.RealtekAudioControl_dt26b99r8h8gj";

/// Whether Realtek Audio Console is installed for this user.
pub fn realtek_console_installed() -> bool {
    std::env::var_os("LOCALAPPDATA")
        .map(|d| {
            std::path::Path::new(&d)
                .join("Packages")
                .join(REALTEK_CONSOLE)
                .is_dir()
        })
        .unwrap_or(false)
}

pub fn open_realtek_console() -> Result<()> {
    Command::new("explorer.exe")
        .arg(format!("shell:AppsFolder\\{REALTEK_CONSOLE}!App"))
        .spawn()
        .context("couldn't open Realtek Audio Console")?;
    Ok(())
}

// ---------------------------------------------------------------------------
// One device's details: balance, format, enhancements
// ---------------------------------------------------------------------------

/// PKEY_AudioEndpoint_Disable_SysFx: 1 = "Disable all enhancements".
const PKEY_DISABLE_SYSFX: PROPERTYKEY = key(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e, 5);
const VT_EMPTY: u16 = 0;
const VT_UI4: u16 = 19;

/// PROPVARIANT's layout for the plain numbers used here (24 bytes on x64,
/// 16 on x86): type tag, three reserved words, the value.
#[repr(C)]
struct RawVariant {
    vt: u16,
    reserved: [u16; 3],
    value: u64,
    pad: usize,
}

const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
const IEEE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

fn wave(f: Format, float: bool, mask: u32) -> WAVEFORMATEXTENSIBLE {
    let container = if f.bits == 24 && !float { 32 } else { f.bits };
    let block = f.channels * container / 8;
    WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_EXTENSIBLE,
            nChannels: f.channels,
            nSamplesPerSec: f.rate,
            nAvgBytesPerSec: f.rate * u32::from(block),
            nBlockAlign: block,
            wBitsPerSample: container,
            cbSize: 22,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 {
            wValidBitsPerSample: f.bits,
        },
        dwChannelMask: mask,
        SubFormat: if float { IEEE_FLOAT } else { PCM },
    }
}

/// Read a WAVEFORMATEX(TENSIBLE) Windows handed us, then free it.
unsafe fn take_format(p: *mut WAVEFORMATEX) -> Option<(Format, u32)> {
    if p.is_null() {
        return None;
    }
    let w = std::ptr::read_unaligned(p);
    let mut bits = w.wBitsPerSample;
    let mut mask = 0;
    if w.wFormatTag == WAVE_FORMAT_EXTENSIBLE && w.cbSize >= 22 {
        let x = std::ptr::read_unaligned(p as *const WAVEFORMATEXTENSIBLE);
        let valid = x.Samples.wValidBitsPerSample;
        if valid != 0 {
            bits = valid;
        }
        mask = x.dwChannelMask;
    }
    CoTaskMemFree(Some(p as *const c_void));
    Some((
        Format {
            rate: w.nSamplesPerSec,
            bits,
            channels: w.nChannels,
        },
        mask,
    ))
}

fn device(id: &str) -> Result<IMMDevice> {
    let en = enumerator()?;
    let w = wide(id);
    unsafe { en.GetDevice(PCWSTR(w.as_ptr())) }.context("that sound device is gone")
}

/// The configured format and its speaker mask.
fn current_format(p: &IPolicyConfig, id: &str) -> Option<(Format, u32)> {
    let mut out: *mut c_void = std::ptr::null_mut();
    let w = wide(id);
    if policy_config::device_format(p, &w, &mut out).is_err() {
        return None;
    }
    unsafe { take_format(out as *mut WAVEFORMATEX) }
}

/// The formats the hardware takes, as the panel's Default Format list.
fn supported(d: &IMMDevice, channels: u16, mask: u32) -> Vec<Format> {
    let Ok(client) = (unsafe { d.Activate::<IAudioClient>(CLSCTX_ALL, None) }) else {
        return vec![];
    };
    let mut out = vec![];
    for bits in crate::BITS {
        for rate in crate::RATES {
            let f = Format {
                rate,
                bits,
                channels,
            };
            let wf = wave(f, false, mask);
            let hr = unsafe {
                client.IsFormatSupported(
                    AUDCLNT_SHAREMODE_EXCLUSIVE,
                    &wf as *const WAVEFORMATEXTENSIBLE as *const WAVEFORMATEX,
                    None,
                )
            };
            if hr.0 == 0 {
                out.push(f);
            }
        }
    }
    out
}

fn sysfx_disabled(p: &IPolicyConfig, id: &str) -> Option<bool> {
    let w = wide(id);
    let mut v = RawVariant {
        vt: VT_EMPTY,
        reserved: [0; 3],
        value: 0,
        pad: 0,
    };
    let hr = policy_config::get_fx(p, &w, &PKEY_DISABLE_SYSFX, &mut v as *mut _ as *mut c_void);
    if hr.is_err() {
        return None;
    }
    Some(v.vt == VT_UI4 && v.value as u32 != 0)
}

/// Balance from the two channel levels: -100 all left … 100 all right.
fn balance_of(l: f32, r: f32) -> i8 {
    let b = if l >= r { -(1.0 - r) } else { 1.0 - l };
    (b * 100.0).round().clamp(-100.0, 100.0) as i8
}

pub fn details(id: &str) -> Result<Details> {
    let d = device(id)?;
    let p = policy()?;
    let vol = unsafe { d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }.ok();
    let volume = vol.as_ref().and_then(|v| unsafe {
        Some(Volume {
            percent: (v.GetMasterVolumeLevelScalar().ok()? * 100.0).round() as u8,
            muted: v.GetMute().ok()?.as_bool(),
        })
    });
    let balance = vol.as_ref().and_then(|v| unsafe {
        if v.GetChannelCount().ok()? != 2 {
            return None;
        }
        let l = v.GetChannelVolumeLevelScalar(0).ok()?;
        let r = v.GetChannelVolumeLevelScalar(1).ok()?;
        Some(balance_of(l, r))
    });
    let cur = current_format(&p, id);
    let formats = match cur {
        Some((f, mask)) => supported(&d, f.channels, mask),
        None => vec![],
    };
    Ok(Details {
        volume,
        balance,
        format: cur.map(|c| c.0),
        formats,
        enhancements: sysfx_disabled(&p, id).map(|off| !off),
    })
}

pub fn set_balance(id: &str, balance: i8) -> Result<()> {
    let d = device(id)?;
    let v = unsafe { d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }
        .context("that sound device has no volume control")?;
    if unsafe { v.GetChannelCount()? } != 2 {
        anyhow::bail!("balance needs a stereo device");
    }
    let b = f32::from(balance.clamp(-100, 100)) / 100.0;
    let (l, r) = if b > 0.0 {
        (1.0 - b, 1.0)
    } else {
        (1.0, 1.0 + b)
    };
    unsafe {
        v.SetChannelVolumeLevelScalar(0, l, std::ptr::null())?;
        v.SetChannelVolumeLevelScalar(1, r, std::ptr::null())?;
    }
    Ok(())
}

/// The panel's Default Format: what the device runs at in shared mode.
/// Apps playing on it restart their stream (a short gap).
pub fn set_format(id: &str, f: Format) -> Result<()> {
    let p = policy()?;
    let mask = current_format(&p, id).map(|c| c.1).unwrap_or(0);
    let mut endpoint = wave(f, false, mask);
    let mut mix = wave(Format { bits: 32, ..f }, true, mask);
    let w = wide(id);
    policy_config::set_device_format(
        &p,
        &w,
        &mut endpoint as *mut _ as *mut c_void,
        &mut mix as *mut _ as *mut c_void,
    )
    .ok()
    .context("Windows didn't take that format")
}

/// "Audio enhancements" on or off (the driver's effects: Realtek's,
/// Windows' loudness and bass boost). Takes effect when playback restarts.
pub fn set_enhancements(id: &str, on: bool) -> Result<()> {
    let p = policy()?;
    let w = wide(id);
    let mut v = RawVariant {
        vt: VT_UI4,
        reserved: [0; 3],
        value: u64::from(!on),
        pad: 0,
    };
    policy_config::set_fx(&p, &w, &PKEY_DISABLE_SYSFX, &mut v as *mut _ as *mut c_void)
        .ok()
        .context("Windows didn't change audio enhancements")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balance_reads_from_channel_levels() {
        assert_eq!(balance_of(1.0, 1.0), 0);
        assert_eq!(balance_of(1.0, 0.5), -50);
        assert_eq!(balance_of(0.25, 1.0), 75);
    }

    #[test]
    fn a_24_bit_format_sits_in_32_bit_containers() {
        let w = wave(
            Format {
                rate: 48000,
                bits: 24,
                channels: 2,
            },
            false,
            3,
        );
        let (bits, block, valid) = (w.Format.wBitsPerSample, w.Format.nBlockAlign, unsafe {
            w.Samples.wValidBitsPerSample
        });
        assert_eq!((bits, block, valid), (32, 8, 24));
        let w = wave(
            Format {
                rate: 44100,
                bits: 16,
                channels: 2,
            },
            false,
            3,
        );
        let avg = w.Format.nAvgBytesPerSec;
        assert_eq!(avg, 44100 * 4);
    }
}

// ---------------------------------------------------------------------------
// Equalizer APO
// ---------------------------------------------------------------------------

mod apo_reg {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ,
    };

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// A string value under HKLM.
    pub fn string(key: &str, value: &str) -> Option<String> {
        let (k, v) = (w(key), w(value));
        let mut buf = vec![0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        let r = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(k.as_ptr()),
                PCWSTR(v.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut len),
            )
        };
        if r.is_err() {
            return None;
        }
        let n = (len as usize / 2).saturating_sub(1);
        Some(String::from_utf16_lossy(&buf[..n.min(buf.len())]))
    }

    pub fn exists(key: &str) -> bool {
        let k = w(key);
        let mut h = HKEY::default();
        let r = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(k.as_ptr()),
                None,
                KEY_READ,
                &mut h,
            )
        };
        if r.is_ok() {
            unsafe {
                let _ = RegCloseKey(h);
            }
            true
        } else {
            false
        }
    }
}

const APO_KEY: &str = r"SOFTWARE\EqualizerAPO";

/// Equalizer APO, when installed: its config folder.
pub fn equalizer_apo() -> Option<crate::eq::Apo> {
    let dir = apo_reg::string(APO_KEY, "ConfigPath")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            apo_reg::string(APO_KEY, "InstallPath")
                .map(|p| std::path::PathBuf::from(p).join("config"))
        })
        .or_else(|| {
            std::env::var_os("ProgramFiles").map(|p| {
                std::path::PathBuf::from(p)
                    .join("EqualizerAPO")
                    .join("config")
            })
        })?;
    dir.join("config.txt")
        .is_file()
        .then_some(crate::eq::Apo { config_dir: dir })
}

/// Whether Equalizer APO's Configurator set it up on this device (it keeps
/// one "Child APOs" key per device it took over). None: can't tell.
pub fn apo_attached(endpoint_id: &str) -> Option<bool> {
    let base = format!(r"{APO_KEY}\Child APOs");
    if !apo_reg::exists(&base) {
        return None;
    }
    let g = crate::eq::guid(endpoint_id);
    Some(apo_reg::exists(&format!(r"{base}\{g}")))
}
