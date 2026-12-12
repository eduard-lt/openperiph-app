//! Windows Core Audio: IMMDeviceEnumerator for the list, IAudioEndpointVolume
//! for volume and mute, IPolicyConfig for the default device and on/off.

use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::process::Command;

use crate::{Endpoint, Flow, Panel, Volume};
use anyhow::{Context, Result};
use windows::core::{GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eMultimedia, eRender, EDataFlow, ERole, IMMDevice,
    IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE, DEVICE_STATE_ACTIVE,
    DEVICE_STATE_DISABLED,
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
        fn GetPropertyValue(
            &self,
            id: PCWSTR,
            key: *const PROPERTYKEY,
            value: *mut c_void,
        ) -> HRESULT;
        fn SetPropertyValue(
            &self,
            id: PCWSTR,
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
        let adapter = text(&d, &PKEY_INTERFACE_FRIENDLY_NAME);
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
