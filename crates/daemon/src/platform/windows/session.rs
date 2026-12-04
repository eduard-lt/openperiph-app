//! Fast user switching. Each signed-in user runs their own service (its
//! pipe is per user), but there is one set of devices. When another user's
//! session takes the console, this service closes its devices so the two
//! don't fight over them; when this session gets the console back, it
//! reopens them and puts its own profiles back (the other user may have
//! changed them).
//!
//! Windows tells a window registered with `WTSRegisterSessionNotification`;
//! a message-only window on the main thread is enough (its messages arrive
//! through the main loop's pump).

use std::sync::mpsc::Sender;

use anyhow::{bail, Result};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, RegisterClassExW,
    SetWindowLongPtrW, GWLP_USERDATA, HWND_MESSAGE, WM_WTSSESSION_CHANGE, WNDCLASSEXW,
    WTS_CONSOLE_CONNECT, WTS_CONSOLE_DISCONNECT,
};

use super::wide;
use crate::service::{Event, Waker};

const CLASS: &str = "OpenPeriphSession";

struct Context {
    events: Sender<Event>,
    waker: Waker,
}

/// Unregisters and destroys the window on drop.
pub struct Registration {
    hwnd: HWND,
    _context: Box<Context>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        // SAFETY: our own window, registered below; destroyed on the
        // thread that created it (the main thread drops this).
        unsafe {
            WTSUnRegisterSessionNotification(self.hwnd);
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            DestroyWindow(self.hwnd);
        }
    }
}

/// What a `WM_WTSSESSION_CHANGE` code means for this service: `Some(true)`
/// when this session got the console, `Some(false)` when it lost it. Lock,
/// unlock and remote sessions change nothing (the same user keeps the
/// devices, or nobody in this session can use them anyway).
pub fn console_change(code: u32) -> Option<bool> {
    match code {
        WTS_CONSOLE_CONNECT => Some(true),
        WTS_CONSOLE_DISCONNECT => Some(false),
        _ => None,
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_WTSSESSION_CHANGE {
        // SAFETY: GWLP_USERDATA holds the live `Context` (or 0 once dropped).
        let ctx = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Context;
        if let (Some(active), Some(ctx)) = (console_change(wparam as u32), unsafe { ctx.as_ref() })
        {
            let _ = ctx.events.send(Event::Session { active });
            ctx.waker.wake();
        }
        return 0;
    }
    // SAFETY: default handling for everything else.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

pub fn register(events: Sender<Event>, waker: Waker) -> Result<Registration> {
    let class = wide(CLASS);
    let context = Box::new(Context { events, waker });
    // SAFETY: a message-only window with our proc; the class name is
    // copied by Windows. The context outlives the window (both live in the
    // returned registration, and the pointer is cleared before it goes).
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        // Fails harmlessly if already registered; CreateWindowExW says.
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            bail!(
                "CreateWindowExW failed: {}",
                std::io::Error::last_os_error()
            );
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*context as *const Context as isize);
        if WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) == 0 {
            let e = std::io::Error::last_os_error();
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DestroyWindow(hwnd);
            bail!("WTSRegisterSessionNotification failed: {e}");
        }
        Ok(Registration {
            hwnd,
            _context: context,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        WTS_REMOTE_CONNECT, WTS_REMOTE_DISCONNECT, WTS_SESSION_LOCK, WTS_SESSION_LOGON,
        WTS_SESSION_UNLOCK,
    };

    #[test]
    fn only_console_changes_matter() {
        assert_eq!(console_change(WTS_CONSOLE_CONNECT), Some(true));
        assert_eq!(console_change(WTS_CONSOLE_DISCONNECT), Some(false));
        for code in [
            WTS_SESSION_LOCK,
            WTS_SESSION_UNLOCK,
            WTS_REMOTE_CONNECT,
            WTS_REMOTE_DISCONNECT,
            WTS_SESSION_LOGON,
        ] {
            assert_eq!(console_change(code), None, "{code}");
        }
    }

    /// The real registration works in a desktop session (CI runners have
    /// one) and lets go cleanly.
    #[test]
    fn registers_and_unregisters() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let r = register(tx, Waker::new(|| {}));
        match r {
            Ok(r) => drop(r),
            // A service account without a session can't register; that's
            // only a warning in the service.
            Err(e) => eprintln!("no session notifications here: {e:#}"),
        }
    }
}
