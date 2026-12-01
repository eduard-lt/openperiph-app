//! "Start at login": a value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

use anyhow::{bail, Result};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
};

use super::wide;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "OpenPeriph";

/// Add or remove the Run entry for the current executable.
pub fn apply(enabled: bool) -> Result<()> {
    let key = wide(RUN_KEY);
    let name = wide(VALUE_NAME);
    if enabled {
        let exe = std::env::current_exe()?;
        let command = wide(&format!("\"{}\"", exe.display()));
        // SAFETY: all strings are NUL-terminated UTF-16 and outlive the call;
        // the size is the data length in bytes, including the NUL.
        let r = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                command.as_ptr().cast(),
                (command.len() * 2) as u32,
            )
        };
        if r != ERROR_SUCCESS {
            bail!("could not write the Run registry value (error {r})");
        }
    } else {
        // SAFETY: NUL-terminated UTF-16 strings that outlive the call.
        let r = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
        if r != ERROR_SUCCESS && r != ERROR_FILE_NOT_FOUND {
            bail!("could not remove the Run registry value (error {r})");
        }
    }
    Ok(())
}
