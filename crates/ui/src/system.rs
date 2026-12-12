//! What the UI reads from and asks of the OS: app mode, contrast theme, text
//! size, animation effects, accent colour, the work area, the clipboard,
//! title-bar colours, opening links and folders. Windows only for now;
//! elsewhere the defaults apply.

use std::path::PathBuf;

/// The Windows settings the design follows (DESIGN.md › Colors, Text size,
/// Motion).
#[derive(Debug, Clone, PartialEq)]
pub struct Appearance {
    pub dark: bool,
    pub high_contrast: Option<HighContrast>,
    pub text_scale: f32,
    pub reduced_motion: bool,
    /// The Windows accent colour, RGB.
    pub accent: [u8; 3],
}

/// System colours of the active contrast theme.
#[derive(Debug, Clone, PartialEq)]
pub struct HighContrast {
    pub canvas: [u8; 3],
    pub canvas_text: [u8; 3],
    pub highlight: [u8; 3],
    pub highlight_text: [u8; 3],
    pub button_text: [u8; 3],
    pub gray_text: [u8; 3],
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            dark: false,
            high_contrast: None,
            text_scale: 1.0,
            reduced_motion: false,
            accent: [0x00, 0x78, 0xD4],
        }
    }
}

pub fn color(c: [u8; 3]) -> slint::Color {
    slint::Color::from_rgb_u8(c[0], c[1], c[2])
}

/// Where the service keeps its logs (same rules as the service's `Paths`).
pub fn logs_dir() -> Option<PathBuf> {
    local_dir().map(|d| d.join("logs"))
}

/// Machine-local state (the service's `Paths::local_dir`): `OPENPERIPH_HOME`,
/// else the platform's local data folder + `OpenPeriph`.
pub fn local_dir() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("OPENPERIPH_HOME") {
        return Some(PathBuf::from(home));
    }
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    };
    base.map(|b| b.join("OpenPeriph"))
}

/// A sibling executable (`openperiphd.exe`, `openperiph-ui.exe`).
pub fn sibling(name: &str) -> Option<PathBuf> {
    let exe = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    let p = std::env::current_exe().ok()?.with_file_name(exe);
    p.is_file().then_some(p)
}

#[cfg(windows)]
pub use win::*;

#[cfg(not(windows))]
pub use other::*;

#[cfg(not(windows))]
mod other {
    use super::Appearance;

    pub fn appearance() -> Appearance {
        Appearance::default()
    }
    pub fn copy_text(_: &str) {}
    pub fn open(_: &str) {}
    pub fn style_window(_: &slint::Window, _: bool, _: [u8; 3], _: [u8; 3]) {}
    pub fn style_popup(_: &slint::Window, _: [u8; 3]) {}
    pub fn window_ready(_: &slint::Window) -> bool {
        true
    }
    /// Elsewhere the system draws the title bar.
    pub fn merge_title_bar(_: &slint::Window, _: impl Fn(bool) + 'static) -> bool {
        false
    }
    pub fn work_area() -> Option<(i32, i32, i32, i32)> {
        None
    }
    pub fn dpi_scale() -> f32 {
        1.0
    }
    pub fn bring_to_front(_: &slint::Window) {}
    pub fn allow_foreground() {}
    pub fn pick_module_file() -> Option<std::path::PathBuf> {
        None
    }
    pub fn pick_definition_file() -> Option<std::path::PathBuf> {
        None
    }
}

#[cfg(windows)]
mod win {
    use super::{Appearance, HighContrast};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    use windows_sys::Win32::Graphics::Gdi::{GetSysColor, ScreenToClient};
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, GetClientRect, GetWindowLongPtrW, IsZoomed, SetForegroundWindow,
        SetWindowLongPtrW, SetWindowPos, ShowWindow, SystemParametersInfoW, GWL_EXSTYLE, HTCAPTION,
        HTCLIENT, HTTOP, NCCALCSIZE_PARAMS, SIZE_MAXIMIZED, SIZE_RESTORED, SM_CXPADDEDBORDER,
        SM_CYSIZEFRAME, SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST, SPI_GETWORKAREA,
        SWP_FRAMECHANGED, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_RESTORE, SW_SHOWNORMAL,
        WM_NCCALCSIZE, WM_NCDESTROY, WM_NCHITTEST, WM_SIZE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };

    // DWM attributes (dwmapi.h), Windows 11.
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
    const DWMWA_BORDER_COLOR: u32 = 34;
    const DWMWA_CAPTION_COLOR: u32 = 35;
    const DWMWA_TEXT_COLOR: u32 = 36;
    const DWMWCP_ROUND: u32 = 2;
    /// DWMWA_BORDER_COLOR: no border at all (not even the accent colour
    /// Windows draws when "Show accent colour on title bars and borders"
    /// is on).
    const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
    const ASFW_ANY: u32 = u32::MAX;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn reg_dword(key: &str, value: &str) -> Option<u32> {
        let (k, v) = (wide(key), wide(value));
        let mut data = 0u32;
        let mut size = 4u32;
        // SAFETY: valid NUL-terminated strings and a 4-byte buffer.
        let r = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                k.as_ptr(),
                v.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut data as *mut u32).cast(),
                &mut size,
            )
        };
        (r == 0).then_some(data)
    }

    fn sys_color(index: i32) -> [u8; 3] {
        // SAFETY: plain query; COLORREF is 0x00BBGGRR.
        let c = unsafe { GetSysColor(index) };
        [c as u8, (c >> 8) as u8, (c >> 16) as u8]
    }

    pub fn appearance() -> Appearance {
        let dark = reg_dword(
            r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            "AppsUseLightTheme",
        ) == Some(0);
        let text_scale = reg_dword(r"Software\Microsoft\Accessibility", "TextScaleFactor")
            .map(|v| (v.clamp(100, 225) as f32) / 100.0)
            .unwrap_or(1.0);

        let mut hc: HIGHCONTRASTW = unsafe { std::mem::zeroed() };
        hc.cbSize = std::mem::size_of::<HIGHCONTRASTW>() as u32;
        // SAFETY: the struct is sized and outlives the call.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                hc.cbSize,
                (&mut hc as *mut HIGHCONTRASTW).cast(),
                0,
            )
        } != 0;
        let high_contrast = (ok && hc.dwFlags & HCF_HIGHCONTRASTON != 0).then(|| HighContrast {
            // COLOR_WINDOW, COLOR_WINDOWTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT,
            // COLOR_BTNTEXT, COLOR_GRAYTEXT
            canvas: sys_color(5),
            canvas_text: sys_color(8),
            highlight: sys_color(13),
            highlight_text: sys_color(14),
            button_text: sys_color(18),
            gray_text: sys_color(17),
        });

        let mut animate = 1i32;
        // SAFETY: writes one BOOL.
        unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&mut animate as *mut i32).cast(),
                0,
            )
        };

        let accent = reg_dword(r"Software\Microsoft\Windows\DWM", "AccentColor")
            .map(|c| [c as u8, (c >> 8) as u8, (c >> 16) as u8])
            .unwrap_or([0x00, 0x78, 0xD4]);

        Appearance {
            dark,
            high_contrast,
            text_scale,
            reduced_motion: animate == 0,
            accent,
        }
    }

    fn hwnd(w: &slint::Window) -> Option<HWND> {
        match w.window_handle().window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
            _ => None,
        }
    }

    fn colorref(c: [u8; 3]) -> u32 {
        c[0] as u32 | (c[1] as u32) << 8 | (c[2] as u32) << 16
    }

    fn set_attr(h: HWND, attr: u32, value: u32) {
        // SAFETY: a 4-byte attribute on a live window; failures are harmless
        // (older Windows ignores attributes it doesn't know).
        unsafe { DwmSetWindowAttribute(h, attr, (&value as *const u32).cast(), 4) };
    }

    /// Title bar in the window's own colours, so it reads as one surface
    /// with the Mica base (DESIGN.md › Layout).
    pub fn style_window(w: &slint::Window, dark: bool, caption: [u8; 3], text: [u8; 3]) {
        let Some(h) = hwnd(w) else { return };
        set_attr(h, DWMWA_USE_IMMERSIVE_DARK_MODE, dark as u32);
        set_attr(h, DWMWA_CAPTION_COLOR, colorref(caption));
        set_attr(h, DWMWA_TEXT_COLOR, colorref(text));
        set_attr(h, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
    }

    /// Whether the native window exists yet: winit creates it once the
    /// event loop runs, not in `show()`.
    pub fn window_ready(w: &slint::Window) -> bool {
        hwnd(w).is_some()
    }

    /// Height of the app's own title strip and width of its caption
    /// buttons, in logical px (main.slint › title-h, caption buttons).
    const TITLE_H: f32 = 40.0;
    const BUTTONS_W: f32 = 3.0 * 46.0;
    const TITLE_SUBCLASS: usize = 0x0F_7E;

    type OnMaximize = Option<Box<dyn Fn(bool)>>;

    thread_local! {
        static ON_MAXIMIZE: std::cell::RefCell<OnMaximize> =
            const { std::cell::RefCell::new(None) };
    }

    /// The title bar merged into the app (round 2, like Harbor): the window
    /// keeps its frame, shadow, snapping and resize edges, but the client
    /// area reaches the top. The top 40 px drag the window (and double-click
    /// to maximise); the app draws its own minimise, maximise and close at
    /// the top right. `on_max` hears when the window is maximised or
    /// restored, to swap the maximise glyph. Returns false when it couldn't.
    pub fn merge_title_bar(w: &slint::Window, on_max: impl Fn(bool) + 'static) -> bool {
        let Some(h) = hwnd(w) else { return false };
        ON_MAXIMIZE.with(|f| *f.borrow_mut() = Some(Box::new(on_max)));
        // SAFETY: our own window, on its thread; the proc removes itself on
        // WM_NCDESTROY.
        let ok = unsafe { SetWindowSubclass(h, Some(title_proc), TITLE_SUBCLASS, 0) } != 0;
        if ok {
            // Recompute the frame now that WM_NCCALCSIZE answers differently.
            unsafe {
                SetWindowPos(
                    h,
                    std::ptr::null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
                )
            };
        }
        ok
    }

    /// The resize border's height at the window's DPI.
    unsafe fn frame_y(h: HWND) -> i32 {
        let dpi = GetDpiForWindow(h);
        GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    }

    unsafe extern "system" fn title_proc(
        h: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        match msg {
            // Keep the default left, right and bottom borders; give the
            // caption to the client. Maximised windows hang their frame off
            // screen, so step the top back in by it.
            WM_NCCALCSIZE if wp != 0 => {
                let p = lp as *mut NCCALCSIZE_PARAMS;
                let top = (*p).rgrc[0].top;
                let r = DefSubclassProc(h, msg, wp, lp);
                if r != 0 {
                    return r;
                }
                (*p).rgrc[0].top = top + if IsZoomed(h) != 0 { frame_y(h) } else { 0 };
                0
            }
            WM_NCHITTEST => {
                let r = DefSubclassProc(h, msg, wp, lp);
                if r != HTCLIENT as LRESULT {
                    return r;
                }
                let mut pt = POINT {
                    x: (lp & 0xFFFF) as i16 as i32,
                    y: ((lp >> 16) & 0xFFFF) as i16 as i32,
                };
                ScreenToClient(h, &mut pt);
                let scale = GetDpiForWindow(h) as f32 / 96.0;
                if IsZoomed(h) == 0 && pt.y < frame_y(h) {
                    return HTTOP as LRESULT;
                }
                let mut rc: RECT = std::mem::zeroed();
                GetClientRect(h, &mut rc);
                if (pt.y as f32) < TITLE_H * scale
                    && (pt.x as f32) < rc.right as f32 - BUTTONS_W * scale
                {
                    return HTCAPTION as LRESULT;
                }
                r
            }
            WM_SIZE => {
                let r = DefSubclassProc(h, msg, wp, lp);
                let maximized = wp == SIZE_MAXIMIZED as WPARAM;
                if wp == SIZE_MAXIMIZED as WPARAM || wp == SIZE_RESTORED as WPARAM {
                    // After winit has handled the resize, not inside it.
                    slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                        ON_MAXIMIZE.with(|f| {
                            if let Some(f) = f.borrow().as_ref() {
                                f(maximized);
                            }
                        });
                    });
                }
                r
            }
            WM_NCDESTROY => {
                RemoveWindowSubclass(h, Some(title_proc), TITLE_SUBCLASS);
                DefSubclassProc(h, msg, wp, lp)
            }
            _ => DefSubclassProc(h, msg, wp, lp),
        }
    }

    /// The tray popup: rounded Windows 11 corners, a hairline border, and no
    /// taskbar button.
    pub fn style_popup(w: &slint::Window, border: [u8; 3]) {
        let Some(h) = hwnd(w) else { return };
        set_attr(h, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
        set_attr(h, DWMWA_BORDER_COLOR, colorref(border));
        // SAFETY: style bits on our own window.
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            SetWindowLongPtrW(
                h,
                GWL_EXSTYLE,
                (ex | WS_EX_TOOLWINDOW as isize) & !(WS_EX_APPWINDOW as isize),
            );
        }
    }

    /// The desktop minus the taskbar, in physical pixels: (left, top, right, bottom).
    /// The primary monitor's scale (1.0 at 96 DPI), where the work area is.
    pub fn dpi_scale() -> f32 {
        // SAFETY: plain query.
        let dpi = unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForSystem() };
        if dpi == 0 {
            1.0
        } else {
            dpi as f32 / 96.0
        }
    }

    pub fn work_area() -> Option<(i32, i32, i32, i32)> {
        let mut r: RECT = unsafe { std::mem::zeroed() };
        // SAFETY: writes one RECT.
        let ok =
            unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut r as *mut RECT).cast(), 0) }
                != 0;
        ok.then_some((r.left, r.top, r.right, r.bottom))
    }

    pub fn bring_to_front(w: &slint::Window) {
        if let Some(h) = hwnd(w) {
            // SAFETY: our own window.
            unsafe {
                ShowWindow(h, SW_RESTORE);
                SetForegroundWindow(h);
            }
        }
    }

    /// Let whichever process we hand over to take the foreground (the user
    /// just clicked us, so we may pass that on).
    pub fn allow_foreground() {
        // SAFETY: no pointers.
        unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    }

    /// The Open dialog for a module's `.wasm` file (blocks this thread).
    pub fn pick_module_file() -> Option<std::path::PathBuf> {
        pick_file(
            "OpenPeriph module (*.wasm) *.wasm  ",
            "Install a module from a file",
        )
    }

    /// The Open dialog for a keyboard's VIA definition (blocks this thread).
    pub fn pick_definition_file() -> Option<std::path::PathBuf> {
        pick_file(
            "VIA keyboard definition (*.json) *.json All files *.*  ",
            "Load the keyboard's VIA definition",
        )
    }

    fn pick_file(filter: &str, title: &str) -> Option<std::path::PathBuf> {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::UI::Controls::Dialogs::{
            GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_PATHMUSTEXIST, OPENFILENAMEW,
        };
        let filter: Vec<u16> = filter.encode_utf16().collect();
        let title = wide(title);
        let mut buf = vec![0u16; 4096];
        // SAFETY: an all-zero OPENFILENAMEW is valid; the fields set point at
        // buffers that outlive the call.
        let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = buf.as_mut_ptr();
        ofn.nMaxFile = buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
        // SAFETY: see above.
        if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(std::ffi::OsString::from_wide(&buf[..len]).into())
    }

    /// Open a URL or folder with the user's default handler.
    pub fn open(target: &str) {
        let (verb, t) = (wide("open"), wide(target));
        // SAFETY: valid strings; the shell copies them.
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                t.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
    }

    pub fn copy_text(text: &str) {
        use windows_sys::Win32::Foundation::GlobalFree;
        use windows_sys::Win32::System::DataExchange::{
            CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
        };
        use windows_sys::Win32::System::Memory::{
            GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
        };
        const CF_UNICODETEXT: u32 = 13;
        let data = wide(text);
        // SAFETY: standard clipboard sequence; the clipboard owns the memory
        // once SetClipboardData succeeds, otherwise we free it.
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return;
            }
            EmptyClipboard();
            let mem = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2);
            if !mem.is_null() {
                let p = GlobalLock(mem) as *mut u16;
                if !p.is_null() {
                    std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
                    GlobalUnlock(mem);
                    if SetClipboardData(CF_UNICODETEXT, mem as _).is_null() {
                        GlobalFree(mem);
                    }
                } else {
                    GlobalFree(mem);
                }
            }
            CloseClipboard();
        }
    }
}
