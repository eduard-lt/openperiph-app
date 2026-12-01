//! The OS-specific main loop. Windows has the tray, hotplug and autostart;
//! other OSes run headless until their phase (PLAN.md D10).

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::run;

#[cfg(not(windows))]
mod headless;
#[cfg(not(windows))]
pub use headless::run;
