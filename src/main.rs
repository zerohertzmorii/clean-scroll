#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_events;
mod autostart;
mod preferences;
mod smoothing;
mod scroll_context;
mod scroll_budget;
mod scroll_timing;
mod ui;
mod wheel_hook;

use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};
use app_events::{Event, Mailbox, Push};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use wheel_hook::WheelHook;

const TRAY_MESSAGE: u32 = WM_APP + 1;
const OPEN_SETTINGS: u32 = WM_APP + 6;
const APP_WAKE: u32 = WM_APP + 7;

thread_local! {
    static MAILBOX: RefCell<Mailbox> = RefCell::new(Mailbox::default());
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
}

// A wake message also releases GetMessage when the event originated in a
// synchronous send. Nested modal loops may consume it, but never the mailbox.
pub(crate) unsafe fn queue_event(hwnd: HWND, event: Event) -> bool {
    let outcome = MAILBOX.with(|m| m.borrow_mut().push(event));
    match outcome {
        Push::Queued => true,
        Push::Closed => false,
        Push::Wake if PostMessageW(hwnd, APP_WAKE, 0, 0) != 0 => true,
        Push::Wake | Push::Overflow => {
            MAILBOX.with(|m| m.borrow_mut().fail());
            PostQuitMessage(1);
            false
        }
    }
}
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
    icon: HICON,
}

impl Default for App {
    fn default() -> Self {
        Self { hook: None, fine: true, speed: 100, smoothing: 160, fluid: false, settings_dirty: false, icon: null_mut() }
    }
}

unsafe fn error(hwnd: HWND, text: &str) {
    MessageBoxW(hwnd, wide(text).as_ptr(), wide("Clean Scroll 0.26").as_ptr(), MB_OK | MB_ICONERROR);
}

fn settings_snapshot(app: &App) -> preferences::Settings {
    preferences::Settings { enabled: app.hook.is_some(), fine: app.fine, fluid: app.fluid,
        speed: app.speed as u16, smoothing: app.smoothing as u16 }
}

unsafe fn save_settings(hwnd: HWND, app: &mut App) {
    match preferences::save(settings_snapshot(app)) {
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
    let window = ui::settings_window();
    if !window.is_null() {
        let auto = autostart::status();
        let enabled = matches!(auto, Ok(autostart::Status::Current));
        let repair = matches!(auto, Ok(autostart::Status::StaleKnown));
        let unavailable = matches!(auto, Err(_) | Ok(autostart::Status::Foreign));
        let flags = usize::from(app.hook.is_some()) | (usize::from(app.fine) << 1) | (usize::from(enabled) << 2) | (usize::from(unavailable) << 3) | (usize::from(app.fluid) << 4) | (usize::from(repair) << 5);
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
        Ok(autostart::Status::Absent) => item(menu, AUTOSTART, "Start at sign-in", false),
        Ok(autostart::Status::Current) => item(menu, AUTOSTART, "Start at sign-in", true),
        Ok(autostart::Status::StaleKnown) => item(menu, AUTOSTART, "Repair old autostart...", false),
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
            Ok(autostart::Status::Absent) => { if let Err(e) = autostart::set(true) { error(hwnd, &e); } },
            Ok(autostart::Status::Current) => { if let Err(e) = autostart::set(false) { error(hwnd, &e); } },
            Ok(autostart::Status::StaleKnown) => {
                let answer = MessageBoxW(hwnd,
                    wide("The old default Clean Scroll 0.26 executable is missing. Replace that autostart entry with this executable and start it at sign-in?").as_ptr(),
                    wide("Repair autostart").as_ptr(), MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2);
                if answer == IDYES {
                    if let Err(e) = autostart::repair_stale() { error(hwnd, &e); }
                }
            },
            Ok(autostart::Status::Foreign) => error(hwnd, "Another executable or an unrecognized entry owns CleanScroll autostart. It will not be changed."),
            Err(e) => error(hwnd, &e),
        },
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

// No App pointer is installed on the window. Even if a Win32 call pumps
// messages, the callback cannot access App. Only the outer loop runs commands.
unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let event = match msg {
        TRAY_MESSAGE if lp as u32 == WM_LBUTTONUP => Event::OpenSettings,
        TRAY_MESSAGE if lp as u32 == WM_RBUTTONUP => Event::ShowMenu,
        OPEN_SETTINGS => Event::OpenSettings,
        ui::UI_VALUE => Event::Value(wp as u32, lp as u32),
        ui::UI_COMMAND => Event::Command(wp as u32),
        WM_TIMER if wp == 1 => Event::Monitor,
        WM_TIMER if wp == 2 => Event::Save,
        WM_CLOSE => Event::Command(QUIT),
        APP_WAKE => return 0,
        WM_DESTROY => {
            MAILBOX.with(|m| m.borrow_mut().close());
            PostQuitMessage(0);
            return 0;
        }
        _ if msg != 0 && TASKBAR_CREATED.with(|id| id.get() == msg) => Event::TaskbarCreated,
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    };
    queue_event(hwnd, event);
    0
}

// This function is called exclusively by the outer message loop (or initial
// startup), never from a window procedure, even during a modal Win32 call.
unsafe fn process_event(hwnd: HWND, app: &mut App, event: Event) -> bool {
    match event {
        Event::OpenSettings => match ui::open(hwnd) {
            Ok(window) => {
                SendMessageW(window, WM_SETICON, ICON_SMALL as usize, app.icon as isize);
                refresh_ui(app);
            }
            Err(message) => error(hwnd, message),
        },
        Event::ShowMenu => {
            let command = show_menu(hwnd, app.hook.is_some(), app.fine, app.fluid, app.speed, app.smoothing);
            // Notifications that arrived while the menu was open precede the
            // selected command in the mailbox.
            if command != 0 { queue_event(hwnd, Event::Command(command)); }
        }
        Event::Command(QUIT) => return false,
        Event::Command(command) => {
            handle_command(hwnd, app, command);
            refresh_ui(app);
        }
        Event::Value(id, value) => {
            match id {
                ui::SLIDER_SPEED => app.speed = value.clamp(50, 200),
                ui::SLIDER_SMOOTH => app.smoothing = value.clamp(40, 400),
                _ => return true,
            }
            WheelHook::set_options(app.speed, app.smoothing);
            app.settings_dirty = true;
            if SetTimer(hwnd, 2, 500, None) == 0 { save_settings(hwnd, app); }
        }
        Event::TaskbarCreated => { tray(hwnd, NIM_ADD, app.hook.is_some(), app.icon); }
        Event::Save => {
            KillTimer(hwnd, 2);
            if app.settings_dirty { save_settings(hwnd, app); }
        }
        Event::Monitor => {
            if app.hook.as_ref().is_some_and(|hook| !hook.is_active()) {
                let failed = app.hook.as_ref().is_some_and(WheelHook::send_failed);
                let wake_failed = app.hook.as_ref().is_some_and(WheelHook::wake_failed);
                let distance_failed = app.hook.as_ref().is_some_and(WheelHook::distance_failed);
                app.hook.take();
                KillTimer(hwnd, 1);
                save_settings(hwnd, app);
                tray(hwnd, NIM_MODIFY, false, app.icon);
                refresh_ui(app);
                error(hwnd, if distance_failed { "Scroll distance accounting failed. Smoothing is off; pending motion was cancelled." } else if wake_failed { "Could not wake the scroll worker. Smoothing is off; pending motion was cancelled." } else if failed { "Windows rejected all or part of a scroll batch. Smoothing is off; pending motion was cancelled." } else { "The mouse hook stopped. Smoothing is off." });
            }
        }
    }
    true
}

fn main() {
    unsafe {
        let mut args = std::env::args_os().skip(1);
        let cleanup = args.next().is_some_and(|arg| arg == "--remove-own-autostart") && args.next().is_none();
        let mutex = CreateMutexW(null(), 0, wide("Local\\CleanScroll-0.1-SingleInstance").as_ptr());
        if mutex.is_null() {
            if cleanup { std::process::exit(2); }
            error(null_mut(), "Could not create the single-instance lock.");
            return;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(mutex);
            if cleanup { std::process::exit(2); }
            MessageBoxW(null_mut(), wide("Clean Scroll is already running in the notification area. Exit the other version first.").as_ptr(), wide("Clean Scroll 0.26").as_ptr(), MB_OK);
            return;
        }
        // Explicit uninstaller maintenance mode: no window, hook, tray,
        // preference loading or setting changes. Use the same instance lock.
        if cleanup {
            let code = if autostart::remove_own_entry().is_ok() { 0 } else { 1 };
            CloseHandle(mutex);
            std::process::exit(code);
        }
        let instance = GetModuleHandleW(null());
        let class_name = wide("CleanScrollTrayWindow01");
        let class = WNDCLASSW { lpfnWndProc: Some(window_proc), hInstance: instance, lpszClassName: class_name.as_ptr(), ..std::mem::zeroed() };
        if RegisterClassW(&class) == 0 { error(null_mut(), "Could not register the window class."); CloseHandle(mutex); return; }
        TASKBAR_CREATED.with(|id| id.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr())));
        let hwnd = CreateWindowExW(0, class_name.as_ptr(), wide("Clean Scroll 0.26").as_ptr(), 0, 0, 0, 0, 0, null_mut(), null_mut(), instance, null());
        if hwnd.is_null() { error(null_mut(), "Could not create the background window."); CloseHandle(mutex); return; }
        let mut app = App::default();
        app.icon = create_logo(instance);
        let owns_icon = !app.icon.is_null();
        if !owns_icon { app.icon = LoadIconW(null_mut(), IDI_APPLICATION); }
        if !tray(hwnd, NIM_ADD, false, app.icon) {
            MAILBOX.with(|m| m.borrow_mut().close());
            DestroyWindow(hwnd);
            if owns_icon { DestroyIcon(app.icon); }
            CloseHandle(mutex);
            error(null_mut(), "Could not create the notification-area icon.");
            return;
        }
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
        // An explicit launch can open settings. Normal launches, including
        // autostart and installer-created shortcuts, do not pass this flag.
        if std::env::args_os().skip(1).any(|arg| arg == "--show-settings") {
            queue_event(hwnd, Event::OpenSettings);
        }
        let mut msg = MSG::default();
        let mut message_error = None;
        'run: loop {
            // Pop into a local before invoking process_event. No RefCell borrow
            // is live while Win32 can reenter a window procedure.
            if MAILBOX.with(|m| m.borrow().failed()) { break; }
            let event = MAILBOX.with(|m| m.borrow_mut().pop());
            if let Some(event) = event {
                if !process_event(hwnd, &mut app, event) { break 'run; }
                continue;
            }

            let result = GetMessageW(&mut msg, null_mut(), 0, 0);
            if result == -1 {
                message_error = Some(format!("The Windows message loop failed (OS error {}).", GetLastError()));
                break;
            }
            if result == 0 { break; }
            // Pointer-bearing control notifications must not arrive as posted
            // messages, which provide no safe ownership of the pointed data.
            if ui::pointer_message(msg.message) { continue; }
            // Only keyboard messages require dialog navigation. Avoid a global
            // window search and heap allocation on timer, paint and mouse messages.
            let handled = if is_keyboard_message(msg.message) {
                let settings = ui::settings_window();
                !settings.is_null() && IsDialogMessageW(settings, &msg) != 0
            } else { false };
            if !handled {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        // All normal and exceptional exits share cleanup. Persist the desired
        // enabled state before dropping the hook, but stop the hook before
        // presenting any shutdown error dialog.
        let mailbox_failed = MAILBOX.with(|m| {
            let mut mailbox = m.borrow_mut();
            let failed = mailbox.failed();
            mailbox.close();
            failed
        });
        KillTimer(hwnd, 1);
        KillTimer(hwnd, 2);
        let save_error = if app.settings_dirty {
            preferences::save(settings_snapshot(&app)).err()
        } else { None };
        app.hook.take();
        tray(hwnd, NIM_DELETE, false, app.icon);
        if IsWindow(hwnd) != 0 { DestroyWindow(hwnd); }
        if owns_icon { DestroyIcon(app.icon); }
        CloseHandle(mutex);
        if mailbox_failed { error(null_mut(), "The application could not queue a window event safely. Smoothing has stopped."); }
        if let Some(message) = message_error { error(null_mut(), &message); }
        if let Some(message) = save_error { error(null_mut(), &message); }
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
