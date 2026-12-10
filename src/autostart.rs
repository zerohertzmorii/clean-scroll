//! Per-user, opt-in autostart. Never modify a foreign or malformed value.
use std::io::ErrorKind;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::*;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const NAME: &str = "CleanScroll";
const MAX_BYTES: u32 = 65_536;
// Run commands are limited to 260 characters, including quotes but not NUL.
// Count UTF-16 code units conservatively for the Windows API.
const MAX_RUN_COMMAND: usize = 260;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status { Absent, Current, StaleKnown, Foreign }

#[derive(Clone, Copy)]
enum Change { Enable, Disable, Repair, Cleanup }

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) { unsafe { RegCloseKey(self.0); } }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

fn quoted(path: &Path) -> Vec<u16> {
    let mut value = vec![b'"' as u16];
    value.extend(path.as_os_str().encode_wide());
    value.extend([b'"' as u16, 0]);
    value
}

struct Target {
    current: Vec<u16>,
    legacy: Option<PathBuf>,
}

impl Target {
    fn load() -> Result<Self, String> {
        let path = std::env::current_exe().map_err(|e| format!("Could not find the executable path: {e}."))?;
        // Only recognize the exact documented 0.26 default installer path.
        // Custom paths, arguments, case variants and malformed values are
        // intentionally not guessed or interpreted as our property.
        let legacy = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|root| root.is_absolute())
            .map(|root| root.join("Programs").join("Clean Scroll 0.26").join("Clean Scroll.exe"));
        Ok(Self { current: quoted(&path), legacy })
    }

    fn classify(&self, data: &[u16]) -> Status {
        if data == self.current { return Status::Current; }
        if let Some(path) = self.legacy.as_ref() {
            if data == quoted(path)
                && std::fs::metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound)
                // A dangling symlink or an inaccessible path is not a
                // positively identified missing executable.
                && std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound)
            {
                return Status::StaleKnown;
            }
        }
        Status::Foreign
    }
}

fn open(path: &str, access: u32, create: bool) -> Result<Option<Key>, String> {
    let mut key = null_mut();
    let path = wide(path);
    let code = unsafe {
        if create {
            RegCreateKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, null(), REG_OPTION_NON_VOLATILE,
                access, null(), &mut key, null_mut())
        } else {
            RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, access, &mut key)
        }
    };
    if code == ERROR_FILE_NOT_FOUND && !create { return Ok(None); }
    if code != ERROR_SUCCESS { return Err(format!("Could not open autostart (Windows error {code}).")); }
    Ok(Some(Key(key)))
}

fn read(key: &Key, name: &str, target: &Target) -> Result<Status, String> {
    let name = wide(name);
    let mut kind = 0;
    let mut size = 0;
    let code = unsafe { RegQueryValueExW(key.0, name.as_ptr(), null(), &mut kind, null_mut(), &mut size) };
    if code == ERROR_FILE_NOT_FOUND { return Ok(Status::Absent); }
    if code != ERROR_SUCCESS { return Err(format!("Could not read autostart (Windows error {code}).")); }
    if kind != REG_SZ || size == 0 || size > MAX_BYTES || size % 2 != 0 { return Ok(Status::Foreign); }
    let mut data = vec![0u16; size as usize / 2];
    let code = unsafe { RegQueryValueExW(key.0, name.as_ptr(), null(), &mut kind, data.as_mut_ptr().cast(), &mut size) };
    if code != ERROR_SUCCESS { return Err(format!("Could not re-read autostart (Windows error {code}).")); }
    if kind != REG_SZ || size == 0 || size % 2 != 0 || size as usize > data.len() * 2 {
        return Err("The autostart entry changed while being read.".into());
    }
    data.truncate(size as usize / 2);
    // Exact comparison includes the terminating NUL. No expansion, command
    // parsing, case folding, or treatment of extra arguments as ownership.
    Ok(target.classify(&data))
}

pub fn status() -> Result<Status, String> {
    let target = Target::load()?;
    match open(RUN_KEY, KEY_QUERY_VALUE, false)? {
        Some(key) => read(&key, NAME, &target),
        None => Ok(Status::Absent),
    }
}

fn change(path: &str, name: &str, target: &Target, action: Change) -> Result<(), String> {
    if matches!(action, Change::Enable | Change::Repair)
        && target.current.len().saturating_sub(1) > MAX_RUN_COMMAND
    {
        return Err("The quoted executable path exceeds the 260-character autostart limit. Move Clean Scroll to a shorter path before enabling autostart.".into());
    }
    let create = matches!(action, Change::Enable);
    let Some(key) = open(path, KEY_QUERY_VALUE | KEY_SET_VALUE, create)? else {
        return if matches!(action, Change::Repair) {
            Err("The old autostart entry is no longer present. Refresh and try again.".into())
        } else { Ok(()) };
    };
    // Read through the very handle used for the mutation, including after a
    // repair confirmation. Win32's normal registry API is not atomic CAS;
    // an unrelated process changing this value at the exact same time can
    // still race between this last check and the write/delete.
    let state = read(&key, name, target)?;
    let write = match (action, state) {
        (Change::Enable, Status::Absent) | (Change::Repair, Status::StaleKnown) => true,
        (Change::Disable | Change::Cleanup, Status::Current) => false,
        (Change::Enable, Status::Current) | (Change::Disable | Change::Cleanup, Status::Absent)
            | (Change::Cleanup, Status::Foreign | Status::StaleKnown) => return Ok(()),
        _ => return Err("The existing autostart entry is not owned by this executable, or has changed. It will not be modified.".into()),
    };
    let name = wide(name);
    let result = unsafe {
        if write {
            RegSetValueExW(key.0, name.as_ptr(), 0, REG_SZ, target.current.as_ptr().cast(), (target.current.len() * 2) as u32)
        } else { RegDeleteValueW(key.0, name.as_ptr()) }
    };
    if result != ERROR_SUCCESS && !(!write && result == ERROR_FILE_NOT_FOUND) {
        return Err(format!("Could not change autostart (Windows error {result})."));
    }
    Ok(())
}

pub fn set(enabled: bool) -> Result<(), String> {
    change(RUN_KEY, NAME, &Target::load()?, if enabled { Change::Enable } else { Change::Disable })
}

pub fn repair_stale() -> Result<(), String> {
    change(RUN_KEY, NAME, &Target::load()?, Change::Repair)
}

// Called only in the explicit maintenance mode. No settings or hook startup.
pub fn remove_own_entry() -> Result<(), String> {
    change(RUN_KEY, NAME, &Target::load()?, Change::Cleanup)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT: AtomicU32 = AtomicU32::new(0);

    struct TestKey(String);
    impl TestKey {
        fn new() -> Self {
            Self(format!("Software\\CleanScroll-W5-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)))
        }

        fn read(&self, target: &Target) -> Status {
            match open(&self.0, KEY_QUERY_VALUE, false).unwrap() {
                Some(key) => read(&key, NAME, target).unwrap(),
                None => Status::Absent,
            }
        }

        fn put(&self, kind: u32, data: &[u16]) {
            let key = open(&self.0, KEY_SET_VALUE, true).unwrap().unwrap();
            assert_eq!(unsafe { RegSetValueExW(key.0, wide(NAME).as_ptr(), 0, kind, data.as_ptr().cast(), (data.len() * 2) as u32) }, ERROR_SUCCESS);
        }
    }
    impl Drop for TestKey {
        fn drop(&mut self) { unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, wide(&self.0).as_ptr()); } }
    }

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("clean-scroll-w5-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
    }

    fn target() -> Target {
        Target { current: quoted(Path::new(r"C:\Current Clean Scroll\Clean Scroll.exe")), legacy: None }
    }

    #[test]
    fn missing_key_enable_creates_and_disable_only_deletes_value() {
        let k = TestKey::new();
        let t = target();
        assert_eq!(k.read(&t), Status::Absent);
        change(&k.0, NAME, &t, Change::Disable).unwrap();
        assert!(open(&k.0, KEY_QUERY_VALUE, false).unwrap().is_none());
        change(&k.0, NAME, &t, Change::Enable).unwrap();
        assert_eq!(k.read(&t), Status::Current);
        change(&k.0, NAME, &t, Change::Enable).unwrap();
        change(&k.0, NAME, &t, Change::Disable).unwrap();
        assert_eq!(k.read(&t), Status::Absent);
        assert!(open(&k.0, KEY_QUERY_VALUE, false).unwrap().is_some());
    }

    #[test]
    fn run_command_limit_counts_quotes_and_preserves_existing_entries() {
        let k = TestKey::new();
        let limit = Target { current: quoted(Path::new(&"x".repeat(MAX_RUN_COMMAND - 2))), legacy: None };
        assert_eq!(limit.current.len(), MAX_RUN_COMMAND + 1);
        change(&k.0, NAME, &limit, Change::Enable).unwrap();
        assert_eq!(k.read(&limit), Status::Current);
        change(&k.0, NAME, &limit, Change::Disable).unwrap();

        let missing = TestKey::new();
        let too_long = Target { current: quoted(Path::new(&"x".repeat(MAX_RUN_COMMAND - 1))), legacy: None };
        assert!(change(&missing.0, NAME, &too_long, Change::Enable).is_err());
        assert!(open(&missing.0, KEY_QUERY_VALUE, false).unwrap().is_none());
        k.put(REG_SZ, &limit.current);
        assert!(change(&k.0, NAME, &too_long, Change::Repair).is_err());
        assert_eq!(k.read(&limit), Status::Current);

        // A pre-existing own overlong value must still be removable.
        k.put(REG_SZ, &too_long.current);
        change(&k.0, NAME, &too_long, Change::Cleanup).unwrap();
        assert_eq!(k.read(&too_long), Status::Absent);
    }

    #[test]
    fn unicode_and_spaces_round_trip_in_quoted_autostart() {
        let k = TestKey::new();
        let t = Target { current: quoted(Path::new(r"C:\Benutzer\Müller\滚动 🖱\Clean Scroll.exe")), legacy: None };
        change(&k.0, NAME, &t, Change::Enable).unwrap();
        assert_eq!(k.read(&t), Status::Current);
        change(&k.0, NAME, &t, Change::Disable).unwrap();
        assert_eq!(k.read(&t), Status::Absent);
    }

    #[test]
    fn foreign_and_malformed_values_are_never_overwritten_or_deleted() {
        let k = TestKey::new();
        let t = target();
        let foreign = quoted(Path::new(r"C:\Other\Clean Scroll.exe"));
        let mut with_args = t.current[..t.current.len()-1].to_vec();
        with_args.extend(wide(" --show-settings"));
        for (kind, data) in [
            (REG_SZ, foreign.as_slice()),
            (REG_EXPAND_SZ, t.current.as_slice()),
            (REG_BINARY, t.current.as_slice()),
            (REG_SZ, with_args.as_slice()),
        ] {
            k.put(kind, data);
            assert_eq!(k.read(&t), Status::Foreign, "registry kind={kind}, data={data:?}");
            for action in [Change::Enable, Change::Disable, Change::Repair] {
                assert!(change(&k.0, NAME, &t, action).is_err());
            }
            change(&k.0, NAME, &t, Change::Cleanup).unwrap();
            assert_eq!(k.read(&t), Status::Foreign);
            let key = open(&k.0, KEY_QUERY_VALUE, false).unwrap().unwrap();
            let mut actual_kind = 0;
            let mut actual = vec![0u16; data.len()];
            let mut len = (actual.len() * 2) as u32;
            assert_eq!(unsafe { RegQueryValueExW(key.0, wide(NAME).as_ptr(), null(), &mut actual_kind, actual.as_mut_ptr().cast(), &mut len) }, ERROR_SUCCESS);
            assert_eq!(actual_kind, kind);
            assert_eq!(len as usize, data.len() * 2);
            assert_eq!(actual, data);
        }
    }

    #[test]
    fn raw_malformed_strings_do_not_match_owned_command() {
        // RegSetValueExW requires a NUL-terminated input and its byte length
        // including that NUL. Some implementations normalize a missing
        // terminator. Test the classifier directly instead of depending on
        // an invalid setter call to manufacture malformed registry data.
        let t = target();
        assert_eq!(t.classify(&t.current), Status::Current);
        assert_eq!(t.classify(&t.current[..t.current.len()-1]), Status::Foreign);
        assert_eq!(t.classify(&[]), Status::Foreign);
        let mut extra_nul = t.current.clone();
        extra_nul.push(0);
        assert_eq!(t.classify(&extra_nul), Status::Foreign);
        let mut embedded = t.current.clone();
        embedded[3] = 0;
        assert_eq!(t.classify(&embedded), Status::Foreign);
    }

    #[test]
    fn repair_is_explicit_and_rechecks_whether_legacy_file_exists() {
        let dir = TempDir::new();
        let legacy = dir.0.join("Clean Scroll.exe");
        let t = Target { legacy: Some(legacy.clone()), ..target() };
        let k = TestKey::new();
        k.put(REG_SZ, &quoted(&legacy));
        assert_eq!(k.read(&t), Status::StaleKnown);
        assert!(change(&k.0, NAME, &t, Change::Enable).is_err());
        change(&k.0, NAME, &t, Change::Cleanup).unwrap();
        assert_eq!(k.read(&t), Status::StaleKnown);
        std::fs::write(&legacy, []).unwrap();
        assert_eq!(k.read(&t), Status::Foreign);
        assert!(change(&k.0, NAME, &t, Change::Repair).is_err());
        std::fs::remove_file(&legacy).unwrap();
        change(&k.0, NAME, &t, Change::Repair).unwrap();
        assert_eq!(k.read(&t), Status::Current);
    }

    #[test]
    fn maintenance_removes_only_exact_own_entry() {
        let k = TestKey::new();
        let t = target();
        change(&k.0, NAME, &t, Change::Cleanup).unwrap();
        k.put(REG_SZ, &t.current);
        change(&k.0, NAME, &t, Change::Cleanup).unwrap();
        assert_eq!(k.read(&t), Status::Absent);
    }
}
