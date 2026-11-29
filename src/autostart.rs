use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::*;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const NAME: &str = "CleanScroll";

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

fn command() -> Result<Vec<u16>, String> {
    let path = std::env::current_exe().map_err(|e| match e.raw_os_error() {
        Some(code) => format!("Could not find the executable path (OS error {code})."),
        None => "Could not find the executable path.".to_owned(),
    })?;
    let mut value = vec![b'"' as u16];
    value.extend(path.as_os_str().encode_wide());
    value.extend([b'"' as u16, 0]);
    Ok(value)
}

// None: no value; Some(true): this executable; Some(false): foreign value.
pub fn status() -> Result<Option<bool>, String> {
    let mut key = null_mut();
    let code = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), 0, KEY_QUERY_VALUE, &mut key) };
    if code == ERROR_FILE_NOT_FOUND { return Ok(None); }
    if code != ERROR_SUCCESS { return Err(format!("Could not read autostart (Windows error {code}).")); }
    let mut kind = 0;
    let mut size = 0;
    let mut code = unsafe { RegQueryValueExW(key, wide(NAME).as_ptr(), null(), &mut kind, null_mut(), &mut size) };
    if code == ERROR_FILE_NOT_FOUND { unsafe { RegCloseKey(key); } return Ok(None); }
    if code != ERROR_SUCCESS || kind != REG_SZ || size > 65536 || size % 2 != 0 {
        unsafe { RegCloseKey(key); }
        return Err("The autostart entry could not be read safely.".into());
    }
    let mut data = vec![0u16; size as usize / 2];
    code = unsafe { RegQueryValueExW(key, wide(NAME).as_ptr(), null(), &mut kind, data.as_mut_ptr().cast(), &mut size) };
    unsafe { RegCloseKey(key); }
    if code != ERROR_SUCCESS { return Err(format!("Could not read autostart (Windows error {code}).")); }
    if kind != REG_SZ || size % 2 != 0 || size as usize > data.len() * 2 {
        return Err("The autostart entry changed while being read.".into());
    }
    data.truncate(size as usize / 2);
    Ok(Some(data == command()?))
}

pub fn set(enabled: bool) -> Result<(), String> {
    let existing = status()?;
    if existing == Some(false) { return Err("The existing CleanScroll autostart entry belongs to another executable and will not be changed.".into()); }
    if !enabled && existing.is_none() { return Ok(()); }
    let value = if enabled { Some(command()?) } else { None };
    let mut key = null_mut();
    let code = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), 0, KEY_SET_VALUE, &mut key) };
    if code != ERROR_SUCCESS { return Err(format!("Could not open autostart (Windows error {code}).")); }
    let result = if let Some(value) = value {
        unsafe { RegSetValueExW(key, wide(NAME).as_ptr(), 0, REG_SZ, value.as_ptr().cast(), (value.len() * 2) as u32) }
    } else {
        unsafe { RegDeleteValueW(key, wide(NAME).as_ptr()) }
    };
    unsafe { RegCloseKey(key); }
    if result != ERROR_SUCCESS { return Err(format!("Could not change autostart (Windows error {result}).")); }
    Ok(())
}
