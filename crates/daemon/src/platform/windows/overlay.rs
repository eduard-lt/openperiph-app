//! The on-screen overlay (DESIGN.md › On-screen overlay): a small topmost,
//! no-activate Win32 window centred above the taskbar. It is created when
//! there is something to show and destroyed when it hides, so it costs
//! nothing while idle. No UI toolkit: shapes are drawn by hand into a bitmap
//! (anti-aliased), text with GDI in the bundled Inter.

use std::cell::RefCell;
use std::sync::mpsc::Sender;
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Accessibility::NotifyWinEvent;
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::wide;
use crate::osd::{Gauge, OsdView};
use crate::service::{Event, Waker};
use openperiph_core::DeviceKind;

const CLASS: &str = "OpenPeriphOverlay";
/// winuser.h; not re-exported by windows-sys under WindowsAndMessaging.
const WM_MOUSELEAVE: u32 = 0x02A3;
const TIMER: usize = 1;
const WIDTH: f32 = 340.0;
const GLYPH: usize = 48;
static GLYPHS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/glyphs.bin"));
static FONTS: [&[u8]; 3] = [
    include_bytes!("../../../../ui/fonts/Inter-Regular.ttf"),
    include_bytes!("../../../../ui/fonts/Inter-Medium.ttf"),
    include_bytes!("../../../../ui/fonts/Inter-SemiBold.ttf"),
];

/// The open overlay, if any. Only touched on the service's main thread.
struct Live {
    hwnd: HWND,
    dc: HDC,
    bitmap: HBITMAP,
    size: (i32, i32),
    device: String,
    hold_ms: u32,
    hovered: bool,
}

thread_local! {
    static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
}

/// Where a click on the overlay goes: "open this device".
static OPEN: OnceLock<(Sender<Event>, Waker)> = OnceLock::new();

pub fn init(events: Sender<Event>, waker: Waker) {
    let _ = OPEN.set((events, waker));
    // SAFETY: registers our bundled fonts for this process only; the
    // memory is 'static.
    for f in FONTS {
        let n = 0u32;
        unsafe { AddFontMemResourceEx(f.as_ptr().cast(), f.len() as u32, std::ptr::null(), &n) };
    }
}

// ---------------------------------------------------------------------------
// Colours (DESIGN.md tokens)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Rgb(u8, u8, u8);

struct Palette {
    flyout: Rgb,
    group: Rgb,
    stroke: Rgb,
    text1: Rgb,
    text2: Rgb,
    text3: Rgb,
    track: Rgb,
    ring_track: Rgb,
    accent: Rgb,
    ok: Rgb,
    ok_text: Rgb,
    warn: Rgb,
    crit: Rgb,
    crit_text: Rgb,
}

fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            flyout: Rgb(0x2A, 0x2D, 0x35),
            group: Rgb(0x2A, 0x2D, 0x35),
            stroke: Rgb(0x31, 0x34, 0x3D),
            text1: Rgb(0xF2, 0xF3, 0xF7),
            text2: Rgb(0xB4, 0xB8, 0xC5),
            text3: Rgb(0x94, 0x99, 0xA8),
            track: Rgb(0x45, 0x49, 0x56),
            ring_track: Rgb(0x3B, 0x3F, 0x4A),
            accent: Rgb(0x8B, 0x95, 0xFF),
            ok: Rgb(0x5B, 0xD0, 0x8A),
            ok_text: Rgb(0x6F, 0xD8, 0x98),
            warn: Rgb(0xF0, 0xB4, 0x4C),
            crit: Rgb(0xFF, 0x7A, 0x7A),
            crit_text: Rgb(0xFF, 0x8A, 0x8A),
        }
    } else {
        Palette {
            flyout: Rgb(0xFB, 0xFB, 0xFD),
            group: Rgb(0xFF, 0xFF, 0xFF),
            stroke: Rgb(0xE1, 0xE4, 0xEC),
            text1: Rgb(0x1A, 0x1C, 0x22),
            text2: Rgb(0x5A, 0x5F, 0x6E),
            text3: Rgb(0x65, 0x6A, 0x7A),
            track: Rgb(0xD5, 0xD9, 0xE3),
            ring_track: Rgb(0xDA, 0xDD, 0xE6),
            accent: Rgb(0x4F, 0x5B, 0xD5),
            ok: Rgb(0x27, 0x8A, 0x4F),
            ok_text: Rgb(0x1F, 0x7A, 0x45),
            warn: Rgb(0xC0, 0x78, 0x00),
            crit: Rgb(0xD9, 0x3A, 0x3A),
            crit_text: Rgb(0xC0, 0x26, 0x2D),
        }
    }
}

fn colorref(c: Rgb) -> u32 {
    c.0 as u32 | (c.1 as u32) << 8 | (c.2 as u32) << 16
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Rgb(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

// ---------------------------------------------------------------------------
// Drawing into the bitmap (BGRA, top-down)
// ---------------------------------------------------------------------------

struct Canvas<'a> {
    px: &'a mut [u32],
    w: i32,
    h: i32,
}

impl Canvas<'_> {
    fn blend(&mut self, x: i32, y: i32, c: Rgb, a: f32) {
        if a <= 0.0 || x < 0 || y < 0 || x >= self.w || y >= self.h {
            return;
        }
        let a = a.min(1.0);
        let i = (y * self.w + x) as usize;
        let d = self.px[i];
        let (db, dg, dr) = (
            (d & 0xff) as f32,
            ((d >> 8) & 0xff) as f32,
            ((d >> 16) & 0xff) as f32,
        );
        let r = (dr + (c.0 as f32 - dr) * a) as u32;
        let g = (dg + (c.1 as f32 - dg) * a) as u32;
        let b = (db + (c.2 as f32 - db) * a) as u32;
        self.px[i] = 0xff00_0000 | r << 16 | g << 8 | b;
    }

    fn fill(&mut self, c: Rgb) {
        let v = 0xff00_0000 | (c.0 as u32) << 16 | (c.1 as u32) << 8 | c.2 as u32;
        self.px.fill(v);
    }

    /// Anti-aliased shape given by a signed distance (px, negative inside).
    fn shape(&mut self, bounds: (f32, f32, f32, f32), c: Rgb, sdf: impl Fn(f32, f32) -> f32) {
        let (x0, y0, x1, y1) = bounds;
        for y in (y0.floor() as i32 - 1)..=(y1.ceil() as i32 + 1) {
            for x in (x0.floor() as i32 - 1)..=(x1.ceil() as i32 + 1) {
                let d = sdf(x as f32 + 0.5, y as f32 + 0.5);
                self.blend(x, y, c, (0.5 - d).clamp(0.0, 1.0));
            }
        }
    }

    fn round_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgb) {
        let (cx, cy, hx, hy) = (x + w / 2.0, y + h / 2.0, w / 2.0 - r, h / 2.0 - r);
        self.shape((x, y, x + w, y + h), c, |px, py| {
            let qx = (px - cx).abs() - hx;
            let qy = (py - cy).abs() - hy;
            let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
            outside + qx.max(qy).min(0.0) - r
        });
    }

    fn circle(&mut self, cx: f32, cy: f32, r: f32, c: Rgb) {
        self.shape((cx - r, cy - r, cx + r, cy + r), c, |x, y| {
            ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - r
        });
    }

    /// A stroked arc from 12 o'clock, clockwise over `frac` of the circle,
    /// with round caps (`frac` ≥ 1 draws the full ring).
    fn arc(&mut self, cx: f32, cy: f32, r: f32, stroke: f32, frac: f32, c: Rgb) {
        let half = stroke / 2.0;
        let full = frac >= 0.999;
        let sweep = frac.clamp(0.0, 1.0) * std::f32::consts::TAU;
        let end = (cx + r * sweep.sin(), cy - r * sweep.cos());
        let start = (cx, cy - r);
        let reach = r + half;
        self.shape(
            (cx - reach, cy - reach, cx + reach, cy + reach),
            c,
            |x, y| {
                let (dx, dy) = (x - cx, y - cy);
                // Angle from 12 o'clock, clockwise, 0..TAU.
                let mut a = dx.atan2(-dy);
                if a < 0.0 {
                    a += std::f32::consts::TAU;
                }
                if full || a <= sweep {
                    ((dx * dx + dy * dy).sqrt() - r).abs() - half
                } else {
                    let d1 = ((x - start.0).powi(2) + (y - start.1).powi(2)).sqrt();
                    let d2 = ((x - end.0).powi(2) + (y - end.1).powi(2)).sqrt();
                    d1.min(d2) - half
                }
            },
        );
    }

    /// One of the build-time glyph masks, scaled to `size` px.
    fn glyph(&mut self, index: usize, x: f32, y: f32, size: f32, c: Rgb) {
        let mask = &GLYPHS[index * GLYPH * GLYPH..(index + 1) * GLYPH * GLYPH];
        let n = size.round() as i32;
        let k = GLYPH as f32 / size;
        for gy in 0..n {
            for gx in 0..n {
                // Box filter over the source pixels this one covers.
                let (sx0, sy0) = ((gx as f32 * k) as usize, (gy as f32 * k) as usize);
                let (sx1, sy1) = (
                    (((gx + 1) as f32 * k) as usize).clamp(sx0 + 1, GLYPH),
                    (((gy + 1) as f32 * k) as usize).clamp(sy0 + 1, GLYPH),
                );
                let mut sum = 0u32;
                for sy in sy0..sy1 {
                    for sx in sx0..sx1 {
                        sum += mask[sy * GLYPH + sx] as u32;
                    }
                }
                let a = sum as f32 / ((sx1 - sx0) * (sy1 - sy0)) as f32 / 255.0;
                self.blend(x as i32 + gx, y as i32 + gy, c, a);
            }
        }
    }
}

fn glyph_index(k: DeviceKind) -> usize {
    match k {
        DeviceKind::Mouse => 0,
        DeviceKind::Keyboard => 1,
        DeviceKind::Headset => 2,
        DeviceKind::Monitor => 3,
        DeviceKind::Receiver | DeviceKind::Other => 4,
    }
}
const ZAP: usize = 5;

// ---------------------------------------------------------------------------
// Text
// ---------------------------------------------------------------------------

struct Fonts {
    caption: HFONT,
    name: HFONT,
    big: HFONT,
    unit: HFONT,
    small: HFONT,
}

impl Fonts {
    fn new(s: f32) -> Self {
        let f = |px: f32, weight: i32| {
            let face = wide("Inter");
            // SAFETY: plain font creation; the face name is copied.
            unsafe {
                CreateFontW(
                    -(px * s).round() as i32,
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    OUT_TT_PRECIS as u32,
                    CLIP_DEFAULT_PRECIS as u32,
                    CLEARTYPE_QUALITY as u32,
                    DEFAULT_PITCH as u32,
                    face.as_ptr(),
                )
            }
        };
        Self {
            caption: f(12.0, 500),
            name: f(14.0, 600),
            big: f(40.0, 600),
            unit: f(16.0, 400),
            small: f(12.0, 400),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        for h in [self.caption, self.name, self.big, self.unit, self.small] {
            // SAFETY: fonts we created and no longer select.
            unsafe { DeleteObject(h) };
        }
    }
}

fn text_size(dc: HDC, font: HFONT, text: &str) -> (i32, i32) {
    let w: Vec<u16> = text.encode_utf16().collect();
    let mut sz = SIZE { cx: 0, cy: 0 };
    // SAFETY: valid DC, font and buffer.
    unsafe {
        SelectObject(dc, font);
        GetTextExtentPoint32W(dc, w.as_ptr(), w.len() as i32, &mut sz);
    }
    (sz.cx, sz.cy)
}

fn text(dc: HDC, font: HFONT, color: Rgb, x: i32, y: i32, s: &str) {
    let w: Vec<u16> = s.encode_utf16().collect();
    // SAFETY: valid DC, font and buffer.
    unsafe {
        SelectObject(dc, font);
        SetTextColor(dc, colorref(color));
        TextOutW(dc, x, y, w.as_ptr(), w.len() as i32);
    }
}

/// Wrap `s` to `width` px, at most two lines.
fn wrap(dc: HDC, font: HFONT, s: &str, width: i32) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in s.split(' ') {
        let n = lines.len();
        let cur = &lines[n - 1];
        let try_line = if cur.is_empty() {
            word.to_owned()
        } else {
            format!("{cur} {word}")
        };
        if text_size(dc, font, &try_line).0 <= width || cur.is_empty() {
            lines[n - 1] = try_line;
        } else if n < 2 {
            lines.push(word.to_owned());
        } else {
            lines[n - 1].push('…');
            break;
        }
    }
    lines
}

// ---------------------------------------------------------------------------
// Layout and rendering
// ---------------------------------------------------------------------------

fn height(v: &OsdView) -> f32 {
    // Padding 14 + header 40 + 10 + value 48 + gauge/note + padding 16.
    let below = match (&v.gauge, v.note.is_empty()) {
        (Gauge::Bar { .. }, _) => 10.0 + 6.0 + 2.0 + 16.0,
        (Gauge::Stops { .. }, _) => 10.0 + 6.0,
        (Gauge::None, false) => 6.0 + 32.0,
        (Gauge::None, true) => 0.0,
    };
    14.0 + 40.0 + 10.0 + 48.0 + below + 16.0
}

/// Draw the overlay into `dc` (holding a w×h DIB whose pixels are `px`).
fn render(dc: HDC, px: &mut [u32], w: i32, h: i32, v: &OsdView, s: f32, dark: bool) {
    let p = palette(dark);
    let mut c = Canvas { px, w, h };
    c.fill(p.flyout);
    let pad = 16.0 * s;

    // Header ring: track, level, glyph, charging badge.
    let (rx, ry, rd) = (pad, 14.0 * s, 40.0 * s);
    let (cx, cy, stroke) = (rx + rd / 2.0, ry + rd / 2.0, 3.0 * s);
    let r = (rd - stroke) / 2.0;
    match v.battery {
        Some(b) => {
            c.arc(cx, cy, r, stroke, 1.0, p.ring_track);
            let level = if b.percent <= 15 {
                p.crit
            } else if b.percent <= 30 {
                p.warn
            } else {
                p.ok
            };
            c.arc(
                cx,
                cy,
                r,
                stroke,
                (b.percent as f32 / 100.0).max(0.01),
                level,
            );
        }
        None => c.arc(cx, cy, r, stroke, 1.0, p.stroke),
    }
    let gs = 18.0 * s;
    c.glyph(
        glyph_index(v.kind),
        cx - gs / 2.0,
        cy - gs / 2.0,
        gs,
        p.text1,
    );
    if v.battery.is_some_and(|b| b.charging) {
        let (bx, by, br) = (rx + rd - 4.0 * s, ry + rd - 4.0 * s, 7.0 * s);
        c.circle(bx, by, br + s, p.stroke);
        c.circle(bx, by, br, p.group);
        c.glyph(ZAP, bx - 5.0 * s, by - 5.0 * s, 10.0 * s, p.ok_text);
    }

    // Gauge below the value.
    let gy = (14.0 + 40.0 + 10.0 + 48.0 + 10.0) * s;
    let gw = w as f32 - 2.0 * pad;
    match &v.gauge {
        Gauge::Bar { fraction, .. } => {
            c.round_rect(pad, gy, gw, 6.0 * s, 3.0 * s, p.track);
            if *fraction > 0.0 {
                c.round_rect(
                    pad,
                    gy,
                    (gw * fraction).max(6.0 * s),
                    6.0 * s,
                    3.0 * s,
                    p.accent,
                );
            }
        }
        Gauge::Stops { count, on } => {
            let gap = 4.0 * s;
            let sw = (gw - gap * (*count as f32 - 1.0)) / *count as f32;
            for i in 0..*count {
                let col = if i == *on { p.accent } else { p.track };
                c.round_rect(pad + i as f32 * (sw + gap), gy, sw, 6.0 * s, 3.0 * s, col);
            }
        }
        Gauge::None => {}
    }

    // Text (GDI, after the pixel work).
    let f = Fonts::new(s);
    // SAFETY: valid DC.
    unsafe { SetBkMode(dc, TRANSPARENT as i32) };
    let tx = (rx + rd + 10.0 * s) as i32;
    text(dc, f.caption, p.text2, tx, (16.0 * s) as i32, &v.what);
    text(dc, f.name, p.text1, tx, (33.0 * s) as i32, &v.name);

    let vy = (64.0 * s) as i32;
    let value_color = if v.critical { p.crit_text } else { p.text1 };
    let (bw, bh) = text_size(dc, f.big, &v.value);
    text(dc, f.big, value_color, pad as i32, vy, &v.value);
    let (_, uh) = text_size(dc, f.unit, &v.unit);
    // Units and "was" sit on the big number's baseline (roughly).
    let base = vy + bh - (bh as f32 * 0.2) as i32;
    if !v.unit.is_empty() {
        text(
            dc,
            f.unit,
            p.text2,
            pad as i32 + bw + (6.0 * s) as i32,
            base - uh + (3.0 * s) as i32,
            &v.unit,
        );
    }
    if !v.was.is_empty() {
        let (ww, wh) = text_size(dc, f.small, &v.was);
        text(
            dc,
            f.small,
            p.text3,
            w - pad as i32 - ww,
            base - wh + (2.0 * s) as i32,
            &v.was,
        );
    }
    if let Gauge::Bar { min, max, .. } = &v.gauge {
        let by = (gy + 8.0 * s) as i32;
        text(dc, f.small, p.text3, pad as i32, by, min);
        let (mw, _) = text_size(dc, f.small, max);
        text(dc, f.small, p.text3, w - pad as i32 - mw, by, max);
    }
    if !v.note.is_empty() {
        let ny = (14.0 + 40.0 + 10.0 + 48.0 + 6.0) * s;
        for (i, line) in wrap(dc, f.small, &v.note, gw as i32).iter().enumerate() {
            text(
                dc,
                f.small,
                p.text2,
                pad as i32,
                ny as i32 + i as i32 * (16.0 * s) as i32,
                line,
            );
        }
    }
    // SAFETY: GDI is done with the bitmap before we BitBlt it.
    unsafe { GdiFlush() };
}

// ---------------------------------------------------------------------------
// The window
// ---------------------------------------------------------------------------

fn work_area() -> RECT {
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    // SAFETY: writes one RECT.
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut r as *mut RECT).cast(), 0) };
    r
}

fn register_class() {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| {
        let name = wide(CLASS);
        // SAFETY: class with our window proc; the name is copied by Windows.
        unsafe {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_DROPSHADOW,
                lpfnWndProc: Some(proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: GetModuleHandleW(std::ptr::null()),
                hIcon: std::ptr::null_mut(),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_HAND),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: name.as_ptr(),
                hIconSm: std::ptr::null_mut(),
            };
            if RegisterClassExW(&wc) == 0 {
                tracing::warn!(
                    "overlay: RegisterClassExW failed: {}",
                    std::io::Error::last_os_error()
                );
            }
        }
    });
}

/// Show `v`, replacing whatever the overlay shows now and restarting its
/// timer (rapid DPI presses don't stack).
pub fn show(v: &OsdView, dark: bool) {
    tracing::debug!(what = %v.what, device = %v.device, "overlay");
    register_class();
    // SAFETY: plain query; the service is per-monitor DPI aware.
    let s = unsafe { GetDpiForSystem() } as f32 / 96.0;
    let (w, h) = ((WIDTH * s).round() as i32, (height(v) * s).round() as i32);
    let area = work_area();
    let x = area.left + (area.right - area.left - w) / 2;
    let y = area.bottom - h - (24.0 * s) as i32;

    // A fresh bitmap each time; the old one goes with the old content.
    // SAFETY: standard DIB section setup; all handles are released in
    // `release` or when replaced below.
    let (dc, bitmap) = unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(
            dc,
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if bitmap.is_null() || bits.is_null() {
            tracing::warn!(
                "overlay: CreateDIBSection failed: {}",
                std::io::Error::last_os_error()
            );
            DeleteDC(dc);
            return;
        }
        SelectObject(dc, bitmap);
        let px = std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize);
        render(dc, px, w, h, v, s, dark);
        (dc, bitmap)
    };

    let p = palette(dark);
    let border = if v.critical {
        mix(p.stroke, p.crit, 0.45)
    } else {
        p.stroke
    };
    let title = wide(&v.spoken);
    let hold_ms = v.hold.as_millis() as u32;

    LIVE.with(|live| {
        let mut live = live.borrow_mut();
        // SAFETY: our own window and GDI objects.
        unsafe {
            let hwnd = match live.take() {
                Some(old) => {
                    DeleteDC(old.dc);
                    DeleteObject(old.bitmap);
                    SetWindowPos(
                        old.hwnd,
                        HWND_TOPMOST,
                        x,
                        y,
                        w,
                        h,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                    old.hwnd
                }
                None => {
                    let class = wide(CLASS);
                    let hwnd = CreateWindowExW(
                        WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                        class.as_ptr(),
                        title.as_ptr(),
                        WS_POPUP,
                        x,
                        y,
                        w,
                        h,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        GetModuleHandleW(std::ptr::null()),
                        std::ptr::null(),
                    );
                    if hwnd.is_null() {
                        tracing::warn!(
                            "overlay: CreateWindowExW failed: {}",
                            std::io::Error::last_os_error()
                        );
                        DeleteDC(dc);
                        DeleteObject(bitmap);
                        return;
                    }
                    let round: u32 = 2; // DWMWCP_ROUND
                    DwmSetWindowAttribute(hwnd, 33, (&round as *const u32).cast(), 4);
                    hwnd
                }
            };
            let b = colorref(border);
            DwmSetWindowAttribute(hwnd, 34, (&b as *const u32).cast(), 4); // DWMWA_BORDER_COLOR
            SetWindowTextW(hwnd, title.as_ptr());
            *live = Some(Live {
                hwnd,
                dc,
                bitmap,
                size: (w, h),
                device: v.device.clone(),
                hold_ms,
                hovered: false,
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            tracing::debug!(?hwnd, x, y, w, h, "overlay shown");
            SetTimer(hwnd, TIMER, hold_ms, None);
            // Screen readers announce alerts by the window's name.
            NotifyWinEvent(EVENT_SYSTEM_ALERT, hwnd, OBJID_CLIENT, CHILDID_SELF as i32);
        }
    });
}

pub fn is_open() -> bool {
    LIVE.with(|l| l.borrow().is_some())
}

/// Hide and free everything.
fn close() {
    let hwnd = LIVE.with(|l| l.borrow().as_ref().map(|l| l.hwnd));
    if let Some(h) = hwnd {
        // SAFETY: our window; WM_DESTROY releases the rest.
        unsafe { DestroyWindow(h) };
    }
}

fn release() {
    LIVE.with(|l| {
        if let Some(old) = l.borrow_mut().take() {
            // SAFETY: GDI objects we created.
            unsafe {
                DeleteDC(old.dc);
                DeleteObject(old.bitmap);
            }
        }
    });
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            LIVE.with(|l| {
                if let Some(live) = l.borrow().as_ref() {
                    BitBlt(dc, 0, 0, live.size.0, live.size.1, live.dc, 0, 0, SRCCOPY);
                }
            });
            EndPaint(hwnd, &ps);
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_MOUSEMOVE => {
            let start = LIVE.with(|l| {
                let mut l = l.borrow_mut();
                let live = l.as_mut()?;
                (!live.hovered).then(|| live.hovered = true)
            });
            if start.is_some() {
                // Hovering keeps it open.
                KillTimer(hwnd, TIMER);
                let mut t = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut t);
            }
            0
        }
        WM_MOUSELEAVE => {
            let hold = LIVE.with(|l| {
                let mut l = l.borrow_mut();
                let live = l.as_mut()?;
                live.hovered = false;
                Some(live.hold_ms)
            });
            if let Some(ms) = hold {
                SetTimer(hwnd, TIMER, ms, None);
            }
            0
        }
        WM_LBUTTONUP => {
            let device = LIVE.with(|l| l.borrow().as_ref().map(|l| l.device.clone()));
            if let (Some(d), Some((tx, waker))) = (device, OPEN.get()) {
                let _ = tx.send(Event::Menu(format!("{}{d}", super::OPEN_DEVICE)));
                waker.wake();
            }
            close();
            0
        }
        WM_TIMER => {
            tracing::debug!("overlay: hide");
            close();
            0
        }
        WM_DESTROY => {
            tracing::debug!("overlay: destroyed");
            release();
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_cover_what_they_should() {
        let mut px = vec![0u32; 40 * 40];
        let mut c = Canvas {
            px: &mut px,
            w: 40,
            h: 40,
        };
        c.fill(Rgb(0, 0, 0));
        c.arc(20.0, 20.0, 15.0, 3.0, 0.25, Rgb(255, 0, 0));
        let red = |c: &Canvas, x: i32, y: i32| (c.px[(y * 40 + x) as usize] >> 16) & 0xff;
        // A quarter from 12 o'clock: the top and the right are drawn...
        assert!(red(&c, 20, 5) > 200);
        assert!(red(&c, 35, 20) > 200);
        // ...the bottom and left are not, nor the centre.
        assert_eq!(red(&c, 20, 35), 0);
        assert_eq!(red(&c, 5, 20), 0);
        assert_eq!(red(&c, 20, 20), 0);
    }

    #[test]
    fn glyph_masks_were_built() {
        assert_eq!(GLYPHS.len(), 6 * GLYPH * GLYPH);
        // The mouse glyph has ink.
        assert!(GLYPHS[..GLYPH * GLYPH].iter().any(|a| *a > 200));
    }

    #[test]
    fn heights() {
        let mut v = crate::osd::view(&crate::service::Alert::LowBattery {
            device: "d".into(),
            name: "n".into(),
            kind: DeviceKind::Headset,
            percent: 10,
        });
        let battery = height(&v);
        v.note.clear();
        assert!(height(&v) < battery);
    }
}
