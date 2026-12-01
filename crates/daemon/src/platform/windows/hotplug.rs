//! Device arrival/removal through `CM_Register_Notification`. Windows calls
//! us on a thread-pool thread only when something changes: no polling.

use std::ffi::c_void;
use std::sync::mpsc::Sender;

use anyhow::{bail, Result};
use windows_sys::core::GUID;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Register_Notification, CM_Unregister_Notification, CM_NOTIFY_ACTION,
    CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL, CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL,
    CM_NOTIFY_EVENT_DATA, CM_NOTIFY_FILTER, CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, CR_SUCCESS,
    HCMNOTIFICATION,
};

use crate::service::{DeviceClass, Event, Waker};

const GUID_DEVINTERFACE_HID: GUID = GUID::from_u128(0x4d1e55b2_f16f_11cf_88cb_001111000030);
const GUID_DEVINTERFACE_MONITOR: GUID = GUID::from_u128(0xe6f07b5f_ee97_4a90_b076_33f57bf4eaa7);

struct Context {
    class: DeviceClass,
    events: Sender<Event>,
    waker: Waker,
}

/// Unregisters on drop.
pub struct Registration {
    handles: Vec<HCMNOTIFICATION>,
    // Boxed so the address passed to Windows stays fixed while the Vec grows;
    // freed after unregistering.
    #[allow(clippy::vec_box)]
    _contexts: Vec<Box<Context>>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        for &h in &self.handles {
            // SAFETY: `h` came from a successful CM_Register_Notification.
            // Unregistering waits for running callbacks, so the contexts
            // are dropped only afterwards.
            unsafe { CM_Unregister_Notification(h) };
        }
    }
}

unsafe extern "system" fn callback(
    _notify: HCMNOTIFICATION,
    context: *const c_void,
    action: CM_NOTIFY_ACTION,
    _data: *const CM_NOTIFY_EVENT_DATA,
    _size: u32,
) -> u32 {
    if action == CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL
        || action == CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL
    {
        // SAFETY: `context` is a `Context` owned by the live `Registration`.
        let ctx = unsafe { &*(context as *const Context) };
        let _ = ctx.events.send(Event::Hotplug(ctx.class));
        ctx.waker.wake();
    }
    0 // ERROR_SUCCESS
}

pub fn register(events: Sender<Event>, waker: Waker) -> Result<Registration> {
    let mut reg = Registration {
        handles: Vec::new(),
        _contexts: Vec::new(),
    };
    for (guid, class) in [
        (GUID_DEVINTERFACE_HID, DeviceClass::Hid),
        (GUID_DEVINTERFACE_MONITOR, DeviceClass::Monitor),
    ] {
        let ctx = Box::new(Context {
            class,
            events: events.clone(),
            waker: waker.clone(),
        });
        let mut filter = CM_NOTIFY_FILTER {
            cbSize: size_of::<CM_NOTIFY_FILTER>() as u32,
            FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
            ..Default::default()
        };
        filter.u.DeviceInterface.ClassGuid = guid;
        let mut handle: HCMNOTIFICATION = std::ptr::null_mut();
        // SAFETY: `filter` is initialised for a device-interface filter, the
        // context pointer stays valid until `Registration` unregisters.
        let r = unsafe {
            CM_Register_Notification(
                &filter,
                &*ctx as *const Context as *const c_void,
                Some(callback),
                &mut handle,
            )
        };
        if r != CR_SUCCESS {
            bail!("CM_Register_Notification failed for {class:?} (error {r})");
        }
        reg.handles.push(handle);
        reg._contexts.push(ctx);
    }
    Ok(reg)
}
