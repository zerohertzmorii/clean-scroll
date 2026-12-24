#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_events;
mod app_rules;
mod app_policy;
mod autostart;
mod preferences;
mod smoothing;
mod curve_preview;
mod scroll_context;
mod scroll_budget;
mod scroll_timing;
mod session_gate;
mod ui;
mod wheel_hook;

use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};
use app_events::{Event, Mailbox, Push};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::System::RemoteDesktop::{WTSRegisterSessionNotification, WTSUnRegisterSessionNotification};
use windows_sys::Win32::UI::Shell::{Shell_NotifyIconW, Shell_NotifyIconGetRect, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIF_SHOWTIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NIM_SETFOCUS, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, NOTIFYICONIDENTIFIER};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use wheel_hook::WheelHook;

const TRAY_MESSAGE: u32 = WM_APP + 1;
const OPEN_SETTINGS: u32 = WM_APP + 6;
const APP_WAKE: u32 = WM_APP + 7;
const TRAY_RETRY_TIMER: usize = 3;
const TRAY_RETRY_LIMIT: u8 = 5;

thread_local! {
    static MAILBOX: RefCell<Mailbox> = RefCell::new(Mailbox::default());
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    static TRAY_V4: Cell<bool> = const { Cell::new(false) };
    static MENU_OPEN: Cell<bool> = const { Cell::new(false) };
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
const PROFILE_CLASSIC: u32 = 105;
const PROFILE_FLUID: u32 = 106;
const DIAGNOSTICS: u32 = 107;
const SPEED_75: u32 = 110;
const SPEED_100: u32 = 111;
const SPEED_150: u32 = 112;
const SMOOTH_80: u32 = 120;
const SMOOTH_160: u32 = 121;
const SMOOTH_240: u32 = 122;

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }

// Explicit small resource size, no LR_SHARED for the owned LoadImageW result.
// A shared LoadIconW fallback is never destroyed.
struct SmallIcon { handle:HICON, owned:bool }
impl Default for SmallIcon { fn default()->Self { Self{handle:null_mut(),owned:false} } }
impl SmallIcon {
    unsafe fn load(id:usize,size:(i32,i32))->Self {
        let instance=GetModuleHandleW(null());
        let handle=LoadImageW(instance,id as _,IMAGE_ICON,size.0,size.1,0) as HICON;
        if !handle.is_null(){Self{handle,owned:true}}
        else{Self{handle:LoadIconW(instance,id as _),owned:false}}
    }
}
impl Drop for SmallIcon {
    fn drop(&mut self){if self.owned&&!self.handle.is_null(){unsafe{DestroyIcon(self.handle);}}}
}
unsafe fn small_icon_size(dpi:u32)->(i32,i32){
    let metric=|index|{
        let value=GetSystemMetricsForDpi(index,dpi.max(96));
        if value>0{value}else{GetSystemMetrics(index).max(16)}
    };
    (metric(SM_CXSMICON),metric(SM_CYSMICON))
}
unsafe fn tray_size()->(i32,i32){small_icon_size(GetDpiForSystem())}

struct App {
    hook: Option<WheelHook>,
    fine: bool,
    speed: u32,
    smoothing: u32,
    fluid: bool,
    settings_dirty: bool,
    icon: SmallIcon,
    paused_icon: SmallIcon,
    tray_size:(i32,i32),
    tray_retries: u8,
    session_registered: bool,
}

impl App {
    fn tray_icon(&self) -> HICON {
        if self.hook.is_some()||self.paused_icon.handle.is_null(){self.icon.handle}else{self.paused_icon.handle}
    }
}

impl Default for App {
    fn default() -> Self {
        Self { hook: None, fine: true, speed: 100, smoothing: 160, fluid: false, settings_dirty: false, icon: SmallIcon::default(), paused_icon: SmallIcon::default(), tray_size:(0,0), tray_retries: 0, session_registered: false }
    }
}

unsafe fn error(hwnd: HWND, text: &str) {
    MessageBoxW(hwnd, wide(text).as_ptr(), wide("Clean Scroll 0.27").as_ptr(), MB_OK | MB_ICONERROR);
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

unsafe fn tray(hwnd: HWND, action: u32, active: bool, icon: HICON, session_registered: bool) -> bool {
    let mut data: NOTIFYICONDATAW = std::mem::zeroed();
    data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = 1;
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    data.uCallbackMessage = TRAY_MESSAGE;
    data.hIcon = icon;
    let text = wide(match (active, session_registered) {
        (true, true) => "Clean Scroll 0.27 - Smoothing enabled locally",
        (false, true) => "Clean Scroll 0.27 - Smoothing disabled",
        (true, false) => "Clean Scroll 0.27 - Enabled locally; session notifications unavailable",
        (false, false) => "Clean Scroll 0.27 - Disabled; session notifications unavailable",
    });
    let n = text.len().min(data.szTip.len());
    data.szTip[..n].copy_from_slice(&text[..n]);
    let success=Shell_NotifyIconW(action, &data)!=0;
    if success && (action==NIM_ADD || (action==NIM_MODIFY && !TRAY_V4.with(Cell::get))) {
        data.Anonymous.uVersion=NOTIFYICON_VERSION_4;
        TRAY_V4.with(|v|v.set(Shell_NotifyIconW(NIM_SETVERSION,&data)!=0));
    }
    success
}

unsafe fn refresh_tray(hwnd:HWND,app:&mut App,action:u32)->bool{
    let size=tray_size();
    if size==app.tray_size{return tray(hwnd,action,app.hook.is_some(),app.tray_icon(),app.session_registered);}
    let mut active=SmallIcon::load(1,size);
    if active.handle.is_null(){active.handle=LoadIconW(null_mut(),IDI_APPLICATION);}
    let paused=SmallIcon::load(2,size);
    let old_active=std::mem::replace(&mut app.icon,active);
    let old_paused=std::mem::replace(&mut app.paused_icon,paused);
    app.tray_size=size;
    let result=tray(hwnd,action,app.hook.is_some(),app.tray_icon(),app.session_registered);
    drop((old_active,old_paused));
    result
}

// The Shell may not be ready immediately after Explorer restarts. A lost
// control surface must never leave inaccessible smoothing running. Try
// modify/add, stop on persistent failure and retry only a bounded number
// of times. No extra polling timer while the icon is healthy.
unsafe fn recover_tray(hwnd: HWND, app: &mut App) {
    if refresh_tray(hwnd, app, NIM_MODIFY) || refresh_tray(hwnd, app, NIM_ADD) {
        app.tray_retries = 0;
        KillTimer(hwnd, TRAY_RETRY_TIMER);
        return;
    }
    if app.hook.take().is_some() {
        KillTimer(hwnd, 1);
        save_settings(hwnd, app);
        refresh_ui(app);
    }
    app.tray_retries = app.tray_retries.saturating_add(1);
    if app.tray_retries >= TRAY_RETRY_LIMIT
        || SetTimer(hwnd, TRAY_RETRY_TIMER, 1000, None) == 0
    {
        KillTimer(hwnd, TRAY_RETRY_TIMER);
        // Keep the terminal command in the outer mailbox, not the modal loop.
        queue_event(hwnd, Event::Command(QUIT));
        error(hwnd, "The notification icon could not be restored. Smoothing has stopped. Restart Clean Scroll after Explorer is available.");
    }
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
    let duration_factor = if fluid { 1 } else { 3 };
    for (id, value) in [(SMOOTH_80, 80), (SMOOTH_160, 160), (SMOOTH_240, 240)] {
        item(menu, id, &format!("Smoothing {value} ms (tail up to {} ms)", value * duration_factor), smoothing == value);
    }
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    match autostart::status() {
        Ok(autostart::Status::Absent) => item(menu, AUTOSTART, "Start at sign-in", false),
        Ok(autostart::Status::Current) => item(menu, AUTOSTART, "Start at sign-in", true),
        Ok(autostart::Status::StaleKnown) => item(menu, AUTOSTART, "Repair old autostart...", false),
        _ => { AppendMenuW(menu, MF_STRING | MF_GRAYED, AUTOSTART as usize, wide("Autostart unavailable").as_ptr()); },
    }
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    item(menu, DIAGNOSTICS, "Local diagnostics...", false);
    item(menu, QUIT, "Exit", false);
    let mut point = POINT::default();
    let mut identifier:NOTIFYICONIDENTIFIER=std::mem::zeroed();
    identifier.cbSize=std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32;
    identifier.hWnd=hwnd;identifier.uID=1;
    let mut bounds=RECT::default();
    // WM_CONTEXTMENU coordinates are not guaranteed in the v4 callback.
    if Shell_NotifyIconGetRect(&identifier,&mut bounds)==0 {
        point.x=bounds.left+(bounds.right-bounds.left)/2;
        point.y=bounds.top+(bounds.bottom-bounds.top)/2;
    } else {GetCursorPos(&mut point);}
    SetForegroundWindow(hwnd);
    let command = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, point.x, point.y, 0, hwnd, null()) as u32;
    DestroyMenu(menu);
    PostMessageW(hwnd, WM_NULL, 0, 0);
    let mut data:NOTIFYICONDATAW=std::mem::zeroed();
    data.cbSize=std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd=hwnd;data.uID=1;
    Shell_NotifyIconW(NIM_SETFOCUS,&data);
    command
}

unsafe fn handle_command(hwnd: HWND, app: &mut App, command: u32) {
    match command {
        TOGGLE => {
            if app.hook.is_none() && app.tray_retries != 0 {
                error(hwnd, "Smoothing cannot be enabled while the notification icon is unavailable.");
                return;
            }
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
            recover_tray(hwnd, app);
            save_settings(hwnd, app);
        }
        FINE => { app.fine = !app.fine; WheelHook::set_pass_small_deltas(app.fine); save_settings(hwnd, app); }
        PROFILE | PROFILE_CLASSIC | PROFILE_FLUID if app.hook.is_none() => {
            let fluid = match command { PROFILE_CLASSIC => false, PROFILE_FLUID => true, _ => !app.fluid };
            if app.fluid != fluid { app.fluid = fluid; save_settings(hwnd, app); }
        }
        DIAGNOSTICS => {
            let hook=match app.hook.as_ref() {
                Some(hook)=>hook.failure_message().unwrap_or("Local threads healthy (OS hook registration not proven)"),
                None=>"Smoothing disabled",
            };
            let auto=match autostart::status() {
                Ok(autostart::Status::Absent)=>"Off",
                Ok(autostart::Status::Current)=>"Owned by this version",
                Ok(autostart::Status::StaleKnown)=>"Missing legacy target",
                Ok(autostart::Status::Foreign)=>"Other owner",
                Err(_)=>"Unavailable",
            };
            let report=format!("Clean Scroll {}\nHook: {hook}\nSession notifications: {}\nLifecycle paused: {}\nSpeed: {}% | Smoothing: {} ms | Profile: {}\nFine step pass-through: {}\nApp rules loaded: {}\nAutostart: {auto}\n\n{}\n\nModel/queue counters are not screen displacement.\nCtrl+C copies this dialog. No data is sent.",
                env!("CARGO_PKG_VERSION"),app.session_registered,WheelHook::lifecycle_paused(),
                app.speed,app.smoothing,if app.fluid{"Fluid"}else{"Classic"},app.fine,
                crate::app_policy::rule_count(),WheelHook::local_diagnostics());
            MessageBoxW(hwnd,wide(&report).as_ptr(),wide("Clean Scroll - local diagnostics").as_ptr(),MB_OK|MB_ICONINFORMATION);
        }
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
    // Lifecycle invalidation is atomic and immediate, even if a modal UI
    // is pumping messages. It never mutates App or waits for a worker.
    if msg == WM_POWERBROADCAST {
        if let Some((reason, pause)) = session_gate::power(wp) {
            WheelHook::lifecycle_transition(reason, pause);
            return 1;
        }
    }
    if msg == session_gate::WTS_MESSAGE {
        if let Some((reason, pause)) = session_gate::session(wp) {
            WheelHook::lifecycle_transition(reason, pause);
        }
        return 0;
    }
    let event = match msg {
        TRAY_MESSAGE => {
            let Some(event)=app_events::tray_event(TRAY_V4.with(Cell::get),wp,lp) else{return 0;};
            if event==Event::ShowMenu && MENU_OPEN.with(Cell::get){return 0;}
            event
        }
        OPEN_SETTINGS => Event::OpenSettings,
        ui::UI_VALUE => Event::Value(wp as u32, lp as u32),
        ui::UI_COMMAND => Event::Command(wp as u32),
        WM_TIMER if wp == 1 => Event::Monitor,
        WM_TIMER if wp == 2 => Event::Save,
        WM_TIMER if wp == TRAY_RETRY_TIMER => Event::TrayRetry,
        WM_DISPLAYCHANGE|WM_SETTINGCHANGE => Event::DisplaySettings,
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
                refresh_ui(app);
                ui::paint_opened_window(window);
            }
            Err(message) => error(hwnd, message),
        },
        Event::ShowMenu => {
            MENU_OPEN.with(|open|open.set(true));
            let command = show_menu(hwnd, app.hook.is_some(), app.fine, app.fluid, app.speed, app.smoothing);
            MENU_OPEN.with(|open|open.set(false));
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
        Event::TaskbarCreated => { recover_tray(hwnd,app); }
        Event::DisplaySettings => { if app.tray_size!=tray_size() || app.tray_retries!=0 { recover_tray(hwnd,app); } }
        Event::TrayRetry => { if app.tray_retries!=0 { recover_tray(hwnd,app); } }
        Event::Save => {
            KillTimer(hwnd, 2);
            if app.settings_dirty { save_settings(hwnd, app); }
        }
        Event::Monitor => {
            WheelHook::refresh_app_policy();
            // The local worker state can reveal failures. It cannot prove
            // that Windows has not silently removed a timed-out hook.
            if let Some(message) = app.hook.as_ref().and_then(WheelHook::failure_message) {
                app.hook.take();
                KillTimer(hwnd, 1);
                save_settings(hwnd, app);
                recover_tray(hwnd, app);
                refresh_ui(app);
                error(hwnd, &format!("{message}\n\nSmoothing is disabled. Pending motion will not be replayed. You can try enabling smoothing again."));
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
            // The common mutex also covers older versions. Only the matching
            // 0.27 tray window receives the existing open-settings message;
            // this is not a mechanism for sending arbitrary commands.
            let existing=FindWindowW(wide("CleanScrollTrayWindow01").as_ptr(),wide("Clean Scroll 0.27").as_ptr());
            if !existing.is_null() && PostMessageW(existing,OPEN_SETTINGS,0,0)!=0 {return;}
            MessageBoxW(null_mut(), wide("Clean Scroll is already running in the notification area. Use its icon, or exit the other version first.").as_ptr(), wide("Clean Scroll 0.27").as_ptr(), MB_OK);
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
        let hwnd = CreateWindowExW(0, class_name.as_ptr(), wide("Clean Scroll 0.27").as_ptr(), 0, 0, 0, 0, 0, null_mut(), null_mut(), instance, null());
        if hwnd.is_null() { error(null_mut(), "Could not create the background window."); CloseHandle(mutex); return; }
        // NOTIFY_FOR_THIS_SESSION (0). Failure is exposed in the tray text;
        // the existing sampled-context and stale-frame guards still apply.
        let session_registered = WTSRegisterSessionNotification(hwnd, 0) != 0;
        let mut app = App { session_registered, ..App::default() };
        if !refresh_tray(hwnd,&mut app,NIM_ADD) {
            if session_registered { WTSUnRegisterSessionNotification(hwnd); }
            MAILBOX.with(|m| m.borrow_mut().close());
            DestroyWindow(hwnd);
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
        KillTimer(hwnd, TRAY_RETRY_TIMER);
        let save_error = if app.settings_dirty {
            preferences::save(settings_snapshot(&app)).err()
        } else { None };
        app.hook.take();
        tray(hwnd, NIM_DELETE, false, app.icon.handle, app.session_registered);
        if IsWindow(hwnd) != 0 {
            if session_registered { WTSUnRegisterSessionNotification(hwnd); }
            DestroyWindow(hwnd);
        }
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
