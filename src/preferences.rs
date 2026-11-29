//! Versioned per-user settings, stored as one registry value.
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::*;

const KEY: &str = "Software\\CleanScroll";
const VALUE: &str = "SettingsV1";
const LEN: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings { pub enabled: bool, pub fine: bool, pub fluid: bool, pub speed: u16, pub smoothing: u16 }

impl Default for Settings {
    fn default() -> Self { Self { enabled: false, fine: true, fluid: false, speed: 100, smoothing: 160 } }
}

fn wide(value: &str) -> Vec<u16> { value.encode_utf16().chain(Some(0)).collect() }

fn encode(s: Settings) -> [u8; LEN] {
    let speed = s.speed.to_le_bytes();
    let smoothing = s.smoothing.to_le_bytes();
    [1, u8::from(s.enabled), u8::from(s.fine), u8::from(s.fluid), speed[0], speed[1], smoothing[0], smoothing[1]]
}

fn decode(kind: u32, data: &[u8]) -> Result<Settings, String> {
    let invalid = || "Saved settings are invalid. Defaults will be used and smoothing remains off.".to_owned();
    if kind != REG_BINARY || data.len() != LEN || data[0] != 1 || data[1..4].iter().any(|v| *v > 1) { return Err(invalid()); }
    let s = Settings { enabled: data[1] != 0, fine: data[2] != 0, fluid: data[3] != 0,
        speed: u16::from_le_bytes([data[4], data[5]]), smoothing: u16::from_le_bytes([data[6], data[7]]) };
    if !(50..=200).contains(&s.speed) || !(40..=400).contains(&s.smoothing) { return Err(invalid()); }
    Ok(s)
}

pub fn load() -> Result<Settings, String> {
    unsafe {
        let mut key = null_mut();
        let code = RegOpenKeyExW(HKEY_CURRENT_USER, wide(KEY).as_ptr(), 0, KEY_QUERY_VALUE, &mut key);
        if code == ERROR_FILE_NOT_FOUND { return Ok(Settings::default()); }
        if code != ERROR_SUCCESS { return Err(format!("Could not read settings (Windows error {code}).")); }
        let mut kind = 0;
        let mut size = LEN as u32;
        let mut data = [0u8; LEN];
        let code = RegQueryValueExW(key, wide(VALUE).as_ptr(), null(), &mut kind, data.as_mut_ptr(), &mut size);
        RegCloseKey(key);
        if code == ERROR_FILE_NOT_FOUND { return Ok(Settings::default()); }
        if code != ERROR_SUCCESS { return Err(format!("Could not read settings (Windows error {code}).")); }
        if size as usize > LEN { return Err("Saved settings are too large.".into()); }
        decode(kind, &data[..size as usize])
    }
}

pub fn save(settings: Settings) -> Result<(), String> {
    unsafe {
        let mut key = null_mut();
        let code = RegCreateKeyExW(HKEY_CURRENT_USER, wide(KEY).as_ptr(), 0, null(), REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, null(), &mut key, null_mut());
        if code != ERROR_SUCCESS { return Err(format!("Could not save settings (Windows error {code}).")); }
        let data = encode(settings);
        let code = RegSetValueExW(key, wide(VALUE).as_ptr(), 0, REG_BINARY, data.as_ptr(), LEN as u32);
        RegCloseKey(key);
        if code != ERROR_SUCCESS { return Err(format!("Could not save settings (Windows error {code}).")); }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn settings_round_trip() {
        let s = Settings { enabled: true, fine: false, fluid: true, speed: 200, smoothing: 400 };
        assert_eq!(decode(REG_BINARY, &encode(s)), Ok(s));
    }
    #[test] fn rejects_invalid_data() {
        let mut b = encode(Settings::default());
        assert!(decode(REG_SZ, &b).is_err());
        assert!(decode(REG_BINARY, &b[..7]).is_err());
        b[1] = 2; assert!(decode(REG_BINARY, &b).is_err());
        b = encode(Settings::default()); b[4] = 0; b[5] = 0; assert!(decode(REG_BINARY, &b).is_err());
    }
}
