#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod preferences;
mod smoothing;
mod ui;
mod wheel_hook;

use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use wheel_hook::WheelHook;

const TRAY_MESSAGE: u32 = WM_APP + 1;
const OPEN_SETTINGS: u32 = WM_APP + 6;
const TOGGLE: u32 = 100;
const FINE: u32 = 101;
const AUTOSTART: u32 = 102;
const QUIT: u32 = 103;
const PROFILE: u32 = 104;
const SPEED_75: u32 = 110;
const SPEED_100: u32 = 111;
const SPEED_150: u32 = 112;
const SMOOTH_80: u32 = 120;
const SMOOTH_160: u32 = 121;
const SMOOTH_240: u32 = 122;

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }

struct App {
    hook: Option<WheelHook>,
    fine: bool,
    speed: u32,
    smoothing: u32,
    fluid: bool,
    settings_dirty: bool,
    taskbar_created: u32,
    icon: HICON,
}

impl Default for App {
    fn default() -> Self {
        Self { hook: None, fine: true, speed: 100, smoothing: 160, fluid: false, settings_dirty: false, taskbar_created: 0, icon: null_mut() }
    }
}

unsafe fn error(hwnd: HWND, text: &str) {
    MessageBoxW(hwnd, wide(text).as_ptr(), wide("Clean Scroll 0.26").as_ptr(), MB_OK | MB_ICONERROR);
}

unsafe fn save_settings(hwnd: HWND, app: &mut App) {
    let settings = preferences::Settings { enabled: app.hook.is_some(), fine: app.fine, fluid: app.fluid,
        speed: app.speed as u16, smoothing: app.smoothing as u16 };
    match preferences::save(settings) {
        Ok(()) => app.settings_dirty = false,
        Err(message) => { app.settings_dirty = true; error(hwnd, &message); },
    }
}

unsafe fn tray(hwnd: HWND, action: u32, active: bool, icon: HICON) -> bool {
    let mut data: NOTIFYICONDATAW = std::mem::zeroed();
    data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = 1;
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.uCallbackMessage = TRAY_MESSAGE;
    data.hIcon = icon;
    let text = wide(if active { "Clean Scroll 0.26 - Smoothing on" } else { "Clean Scroll 0.26 - Smoothing off" });
    let n = text.len().min(data.szTip.len());
    data.szTip[..n].copy_from_slice(&text[..n]);
    Shell_NotifyIconW(action, &data) != 0
}

// A small, self-contained C-shaped mark with a cyan flow and magenta accent.
unsafe fn create_logo(instance: windows_sys::Win32::Foundation::HINSTANCE) -> HICON {
    let mut pixels = [0u8; 32 * 32 * 4];
    let mask = [0u8; 32 * 4];
    for y in 0i32..32 {
        for x in 0i32..32 {
            let i = ((y * 32 + x) * 4) as usize;
            let dx = x - 15;
            let dy = y - 15;
            let r2 = dx * dx + dy * dy;
            if r2 < 225 {
                let ring = (85..=169).contains(&r2) && !(dx > 5 && dy.abs() < 5);
                let flow = (x >= 11 && x <= 22) && (dy - (x - 16) / 3).abs() <= 1;
                let (r, g, b) = if flow { (110, 250, 240) } else if ring && dy > 5 { (215, 65, 230) } else if ring { (39, 208, 235) } else { (15, 23, 40) };
                pixels[i..i + 4].copy_from_slice(&[b, g, r, 255]);
            }
        }
    }
    CreateIcon(instance, 32, 32, 1, 32, mask.as_ptr(), pixels.as_ptr())
}

unsafe fn refresh_ui(app: &App) {
    let window = FindWindowW(wide("CleanScrollSettings01").as_ptr(), null());
    if !window.is_null() {
        let auto = autostart::status();
        let enabled = matches!(auto, Ok(Some(true)));
        let unavailable = !matches!(auto, Ok(None) | Ok(Some(true)));
        let flags = usize::from(app.hook.is_some()) | (usize::from(app.fine) << 1) | (usize::from(enabled) << 2) | (usize::from(unavailable) << 3) | (usize::from(app.fluid) << 4);
        SendMessageW(window, ui::UI_REFRESH, flags, ((app.smoothing << 16) | app.speed) as isize);
    }
}

unsafe fn item(menu: HMENU, id: u32, label: &str, checked: bool) {
    AppendMenuW(menu, MF_STRING | if checked { MF_CHECKED } else { MF_UNCHECKED }, id as usize, wide(label).as_ptr());
}

unsafe fn show_menu(hwnd: HWND, active: bool, fine: bool, fluid: bool, speed: u32, smoothing: u32) -> u32 {
    let menu = CreatePopupMenu();
    if menu.is_null() { error(hwnd, "Could not create the menu."); return 0; }
    item(menu, TOGGLE, "Smoothing enabled", active);
    item(menu, FINE, "Pass through fine wheel steps (heuristic)", fine);
    AppendMenuW(menu, MF_STRING | if active { MF_GRAYED } else { 0 } | if fluid { MF_CHECKED } else { MF_UNCHECKED }, PROFILE as usize, wide("Fluid profile (experimental)").as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    item(menu, SPEED_75, "Speed 75%", speed == 75);
    item(menu, SPEED_100, "Speed 100%", speed == 100);
    item(menu, SPEED_150, "Speed 150%", speed == 150);
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    item(menu, SMOOTH_80, "Smoothing 80 ms", smoothing == 80);
    item(menu, SMOOTH_160, "Smoothing 160 ms", smoothing == 160);
    item(menu, SMOOTH_240, "Smoothing 240 ms", smoothing == 240);
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    match autostart::status() {
        Ok(None) => item(menu, AUTOSTART, "Start at sign-in", false),
        Ok(Some(true)) => item(menu, AUTOSTART, "Start at sign-in", true),
        _ => { AppendMenuW(menu, MF_STRING | MF_GRAYED, AUTOSTART as usize, wide("Autostart unavailable").as_ptr()); },
    }
    item(menu, QUIT, "Exit", false);
    let mut point = POINT::default();
    GetCursorPos(&mut point);
    SetForegroundWindow(hwnd);
    let command = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, point.x, point.y, 0, hwnd, null()) as u32;
    DestroyMenu(menu);
    PostMessageW(hwnd, WM_NULL, 0, 0);
    command
}

unsafe fn handle_command(hwnd: HWND, app: &mut App, command: u32) {
    match command {
        TOGGLE => {
            if app.hook.is_some() {
                app.hook.take();
                KillTimer(hwnd, 1);
            } else {
                WheelHook::set_pass_small_deltas(app.fine);
                match WheelHook::start(app.speed, app.smoothing, app.fluid) {
                    Ok(hook) => {
                        app.hook = Some(hook);
                        if SetTimer(hwnd, 1, 1000, None) == 0 {
                            app.hook.take();
                            error(hwnd, "Could not start hook monitoring. Smoothing remains off.");
                        }
                    }
                    Err(e) => error(hwnd, &e),
                }
            }
            tray(hwnd, NIM_MODIFY, app.hook.is_some(), app.icon);
            save_settings(hwnd, app);
        }
        FINE => { app.fine = !app.fine; WheelHook::set_pass_small_deltas(app.fine); save_settings(hwnd, app); }
        PROFILE if app.hook.is_none() => { app.fluid = !app.fluid; save_settings(hwnd, app); }
        AUTOSTART => match autostart::status() {
            Ok(value) => { if let Err(e) = autostart::set(value.is_none()) { error(hwnd, &e); } },
            Err(e) => error(hwnd, &e),
        },
        QUIT => { PostMessageW(hwnd, WM_CLOSE, 0, 0); }
        SPEED_75 | SPEED_100 | SPEED_150 => {
            app.speed = match command { SPEED_75 => 75, SPEED_150 => 150, _ => 100 };
            WheelHook::set_options(app.speed, app.smoothing);
            save_settings(hwnd, app);
        }
        SMOOTH_80 | SMOOTH_160 | SMOOTH_240 => {
            app.smoothing = match command { SMOOTH_80 => 80, SMOOTH_240 => 240, _ => 160 };
            WheelHook::set_options(app.speed, app.smoothing);
            save_settings(hwnd, app);
        }
        _ => {}
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let app_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
    if !app_ptr.is_null() {
        if msg == TRAY_MESSAGE && (lp as u32 == WM_RBUTTONUP || lp as u32 == WM_LBUTTONUP) {
            if lp as u32 == WM_LBUTTONUP {
                // Leave any incoming cross-thread send before creating the
                // window, so its local creation notifications are not rejected.
                if PostMessageW(hwnd, OPEN_SETTINGS, 0, 0) == 0 { error(hwnd, "Could not schedule the settings window."); }
                return 0;
            }
            let (active, fine, fluid, speed, smoothing) = {
                let app = &*app_ptr;
                (app.hook.is_some(), app.fine, app.fluid, app.speed, app.smoothing)
            };
            let command = show_menu(hwnd, active, fine, fluid, speed, smoothing);
            if command != 0 { handle_command(hwnd, &mut *app_ptr, command); refresh_ui(&*app_ptr); }
            return 0;
        }
        let app = &mut *app_ptr;
        if msg == OPEN_SETTINGS {
            match ui::open(hwnd) {
                Ok(window) => { SendMessageW(window, WM_SETICON, ICON_SMALL as usize, app.icon as isize); refresh_ui(app); },
                Err(message) => error(hwnd, message),
            }
            return 0;
        }
        if msg == ui::UI_VALUE {
            match wp as u32 {
                ui::SLIDER_SPEED => app.speed = (lp as u32).clamp(50, 200),
                ui::SLIDER_SMOOTH => app.smoothing = (lp as u32).clamp(40, 400),
                _ => return 0,
            }
            WheelHook::set_options(app.speed, app.smoothing);
            app.settings_dirty = true;
            if SetTimer(hwnd, 2, 500, None) == 0 { save_settings(hwnd, app); }
            return 0;
        }
        if msg == ui::UI_COMMAND { handle_command(hwnd, app, wp as u32); refresh_ui(app); return 0; }
        if msg == app.taskbar_created && msg != 0 { tray(hwnd, NIM_ADD, app.hook.is_some(), app.icon); return 0; }
        match msg {
            WM_TIMER if wp == 2 => {
                KillTimer(hwnd, 2);
                if app.settings_dirty { save_settings(hwnd, app); }
                return 0;
            }
            WM_TIMER if wp == 1 => {
                if app.hook.as_ref().is_some_and(|hook| !hook.is_active()) {
                    let failed = app.hook.as_ref().is_some_and(WheelHook::send_failed);
                    let wake_failed = app.hook.as_ref().is_some_and(WheelHook::wake_failed);
                    app.hook.take();
                    KillTimer(hwnd, 1);
                    save_settings(hwnd, app);
                    tray(hwnd, NIM_MODIFY, false, app.icon);
                    refresh_ui(app);
                    error(hwnd, if wake_failed { "Could not wake the scroll worker. Smoothing is off; one or more pending scroll steps may have been lost." } else if failed { "Windows rejected a scroll event. Smoothing is off." } else { "The mouse hook stopped. Smoothing is off." });
                }
                return 0;
            }
            WM_DESTROY => {
                KillTimer(hwnd, 2);
                if app.settings_dirty { save_settings(hwnd, app); }
                app.hook.take();
                KillTimer(hwnd, 1);
                tray(hwnd, NIM_DELETE, false, app.icon);
                PostQuitMessage(0);
                return 0;
            }
            _ => {}
        }
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

fn main() {
    unsafe {
        let mutex = CreateMutexW(null(), 0, wide("Local\\CleanScroll-0.1-SingleInstance").as_ptr());
        if mutex.is_null() { error(null_mut(), "Could not create the single-instance lock."); return; }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(mutex);
            MessageBoxW(null_mut(), wide("Clean Scroll is already running in the notification area. Exit the other version first.").as_ptr(), wide("Clean Scroll 0.26").as_ptr(), MB_OK);
            return;
        }
        let instance = GetModuleHandleW(null());
        let class_name = wide("CleanScrollTrayWindow01");
        let class = WNDCLASSW { lpfnWndProc: Some(window_proc), hInstance: instance, lpszClassName: class_name.as_ptr(), ..std::mem::zeroed() };
        if RegisterClassW(&class) == 0 { error(null_mut(), "Could not register the window class."); CloseHandle(mutex); return; }
        let hwnd = CreateWindowExW(0, class_name.as_ptr(), wide("Clean Scroll 0.26").as_ptr(), 0, 0, 0, 0, 0, null_mut(), null_mut(), instance, null());
        if hwnd.is_null() { error(null_mut(), "Could not create the background window."); CloseHandle(mutex); return; }
        let mut app = App::default();
        app.icon = create_logo(instance);
        if app.icon.is_null() { app.icon = LoadIconW(null_mut(), IDI_APPLICATION); }
        app.taskbar_created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&mut app as *mut App) as isize);
        if !tray(hwnd, NIM_ADD, false, app.icon) { error(hwnd, "Could not create the notification-area icon."); DestroyWindow(hwnd); CloseHandle(mutex); return; }
        match preferences::load() {
            Ok(settings) => {
                app.fine = settings.fine;
                app.fluid = settings.fluid;
                app.speed = settings.speed as u32;
                app.smoothing = settings.smoothing as u32;
                if settings.enabled { handle_command(hwnd, &mut app, TOGGLE); }
            },
            Err(message) => error(hwnd, &message),
        }
        // The installer requests this once after installation. Normal launches,
        // including the application's autostart entry, do not pass this flag.
        if std::env::args_os().skip(1).any(|arg| arg == "--show-settings") {
            if PostMessageW(hwnd, OPEN_SETTINGS, 0, 0) == 0 {
                error(hwnd, "Could not schedule the settings window.");
            }
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            // Pointer-bearing control notifications must not arrive as posted
            // messages, which provide no safe ownership of the pointed data.
            if ui::pointer_message(msg.message) { continue; }
            // Only keyboard messages require dialog navigation. Avoid a global
            // window search and heap allocation on timer, paint and mouse messages.
            let handled = if is_keyboard_message(msg.message) {
                let settings = FindWindowW(wide("CleanScrollSettings01").as_ptr(), null());
                !settings.is_null() && IsDialogMessageW(settings, &msg) != 0
            } else { false };
            if !handled {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if !app.hook.is_none() { app.hook.take(); }
        if !app.icon.is_null() { DestroyIcon(app.icon); }
        CloseHandle(mutex);
    }
}

fn is_keyboard_message(message: u32) -> bool {
    (WM_KEYFIRST..=WM_KEYLAST).contains(&message)
}

#[cfg(test)]
mod tests {
    #[test]
    fn starts_inactive() {
        let app = super::App::default();
        assert!(app.hook.is_none());
        assert!(app.fine);
        assert!(!app.fluid);
    }

    #[test]
    fn only_keyboard_messages_need_dialog_lookup() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{WM_CHAR, WM_KEYDOWN, WM_MOUSEMOVE, WM_TIMER};
        assert!(super::is_keyboard_message(WM_KEYDOWN));
        assert!(super::is_keyboard_message(WM_CHAR));
        assert!(!super::is_keyboard_message(WM_MOUSEMOVE));
        assert!(!super::is_keyboard_message(WM_TIMER));
    }
}
