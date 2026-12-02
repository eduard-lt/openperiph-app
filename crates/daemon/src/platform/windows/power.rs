//! Sleep and hibernation: `PowerRegisterSuspendResumeNotification` calls us
//! on a system thread when the PC resumes. Devices often lose their settings
//! while the PC sleeps (USB power is cut), so the service reopens them and
//! puts their profiles back.

use std::ffi::c_void;
use std::sync::mpsc::Sender;

use anyhow::{bail, Result};
use windows_sys::Win32::System::Power::{
    PowerRegisterSuspendResumeNotification, PowerUnregisterSuspendResumeNotification,
    DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, HPOWERNOTIFY,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{DEVICE_NOTIFY_CALLBACK, PBT_APMRESUMEAUTOMATIC};

use crate::service::{Event, Waker};

struct Context {
    events: Sender<Event>,
    waker: Waker,
}

/// Unregisters on drop.
pub struct Registration {
    handle: HPOWERNOTIFY,
    // Boxed so the address given to Windows stays fixed; freed after
    // unregistering.
    _context: Box<Context>,
    _params: Box<DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful registration.
        unsafe { PowerUnregisterSuspendResumeNotification(self.handle) };
    }
}

unsafe extern "system" fn callback(
    context: *const c_void,
    kind: u32,
    _setting: *const c_void,
) -> u32 {
    // Every resume sends PBT_APMRESUMEAUTOMATIC (PBT_APMRESUMESUSPEND only
    // follows when a user is there), so this one is enough.
    if kind == PBT_APMRESUMEAUTOMATIC {
        // SAFETY: `context` is the `Context` owned by the live registration.
        let ctx = unsafe { &*(context as *const Context) };
        let _ = ctx.events.send(Event::Resumed);
        ctx.waker.wake();
    }
    0 // ERROR_SUCCESS
}

pub fn register(events: Sender<Event>, waker: Waker) -> Result<Registration> {
    let context = Box::new(Context { events, waker });
    let params = Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
        Callback: Some(callback),
        Context: &*context as *const Context as *mut c_void,
    });
    let mut handle: *mut c_void = std::ptr::null_mut();
    // SAFETY: with DEVICE_NOTIFY_CALLBACK the recipient is a pointer to the
    // subscribe parameters, which (and the context) outlive the registration.
    let r = unsafe {
        PowerRegisterSuspendResumeNotification(
            DEVICE_NOTIFY_CALLBACK,
            &*params as *const DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS as *mut c_void,
            &mut handle,
        )
    };
    if r != 0 {
        bail!("PowerRegisterSuspendResumeNotification failed (error {r})");
    }
    Ok(Registration {
        handle: handle as HPOWERNOTIFY,
        _context: context,
        _params: params,
    })
}
