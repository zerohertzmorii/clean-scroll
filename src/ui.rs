//! On-demand native settings window. No window or animation exists in the tray.
use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use crate::app_events::Event;
use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, NMCUSTOMDRAW, NMHDR, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED, InitCommonControlsEx, INITCOMMONCONTROLSEX, ICC_BAR_CLASSES, TBM_SETPOS, TBM_SETRANGEMIN, TBM_SETRANGEMAX, TBS_NOTICKS};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use crate::{wide, AUTOSTART, FINE, PROFILE, QUIT, TOGGLE};

pub const UI_COMMAND: u32 = WM_APP + 2;
pub const UI_REFRESH: u32 = WM_APP + 3;
pub const UI_VALUE: u32 = WM_APP + 4;
pub const SLIDER_SPEED: u32 = 210;
pub const SLIDER_SMOOTH: u32 = 211;
const TBM_GETPOS: u32 = WM_USER;
const CLASS_NAME: &str = "CleanScrollSettings01";
const SIGNAL_RECT: RECT = RECT { left: 220, top: 40, right: 355, bottom: 60 };
const SPEED_VALUE_RECT: RECT = RECT { left: 270, top: 128, right: 340, bottom: 148 };
const SMOOTH_VALUE_RECT: RECT = RECT { left: 270, top: 192, right: 340, bottom: 212 };
const PROFILE_DETAIL_RECT: RECT = RECT { left: 18, top: 246, right: 342, bottom: 267 };

// Views are UI-thread-owned. Each callback holds a strong reference, so a
// nested WM_NCDESTROY cannot free state or drawing resources still in use.
struct View {
    owner: HWND,
    speed: Cell<u32>,
    smoothing: Cell<u32>,
    fluid: Cell<bool>,
    active: Cell<bool>,
    background: Cell<HBRUSH>,
    heading: Cell<HFONT>,
}

impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            let background = self.background.get();
            let heading = self.heading.get();
            if !background.is_null() { DeleteObject(background as _); }
            if !heading.is_null() { DeleteObject(heading as _); }
        }
    }
}

thread_local! {
    static PENDING_VIEW: RefCell<Option<Rc<View>>> = const { RefCell::new(None) };
    static LIVE_VIEW: RefCell<Option<(HWND, Rc<View>)>> = const { RefCell::new(None) };
}

pub fn settings_window() -> HWND {
    LIVE_VIEW.with(|slot| slot.borrow().as_ref().map_or(null_mut(), |(hwnd, _)| *hwnd))
}

fn view_for(hwnd: HWND) -> Option<Rc<View>> {
    LIVE_VIEW.with(|slot| {
        slot.borrow().as_ref()
            .filter(|(window, _)| *window == hwnd)
            .map(|(_, view)| Rc::clone(view))
    })
}

fn remove_view(hwnd: HWND) -> Option<(HWND, Rc<View>)> {
    LIVE_VIEW.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.as_ref().is_some_and(|(window, _)| *window == hwnd) {
            slot.take()
        } else { None }
    })
}

unsafe fn button(hwnd: HWND, label: &str, id: u32, x: i32, y: i32, w: i32, h: i32) {
    let child = CreateWindowExW(0, wide("BUTTON").as_ptr(), wide(label).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
        x, y, w, h, hwnd, id as usize as _, GetModuleHandleW(null()), null());
    if !child.is_null() { SendMessageW(child, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as usize, 1); }
}

unsafe fn slider(hwnd: HWND, id: u32, y: i32, min: i32, max: i32, value: i32) -> bool {
    let name = wide(if id == SLIDER_SPEED { "Speed" } else { "Smoothing" });
    let control = CreateWindowExW(0, wide("msctls_trackbar32").as_ptr(), name.as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | TBS_NOTICKS as u32,
        18, y, 324, 32, hwnd, id as usize as _, GetModuleHandleW(null()), null());
    if control.is_null() { return false; }
    SendMessageW(control, TBM_SETRANGEMIN, 0, min as isize);
    SendMessageW(control, TBM_SETRANGEMAX, 0, max as isize);
    SendMessageW(control, TBM_SETPOS, 1, value as isize);
    true
}

unsafe fn text(hdc: HDC, value: &str, x: i32, y: i32, color: u32) {
    // The fixed UI labels fit on the stack. Longer future labels remain safe.
    let mut buffer = [0u16; 128];
    let mut count = 0usize;
    for unit in value.encode_utf16() {
        if count == buffer.len() {
            let text = wide(value);
            SetTextColor(hdc, color);
            TextOutW(hdc, x, y, text.as_ptr(), (text.len() - 1) as i32);
            return;
        }
        buffer[count] = unit;
        count += 1;
    }
    SetTextColor(hdc, color);
    TextOutW(hdc, x, y, buffer.as_ptr(), count as i32);
}

unsafe fn fill(hdc: HDC, rect: &RECT, color: u32) {
    let brush = CreateSolidBrush(color);
    if !brush.is_null() { FillRect(hdc, rect, brush); DeleteObject(brush as _); }
}

fn slider_position(value: i32, min: i32, max: i32, left: i32, right: i32) -> i32 {
    left + ((right - left) * (value.clamp(min, max) - min) / (max - min))
}

fn signal_only(dirty: &RECT) -> bool {
    dirty.left >= SIGNAL_RECT.left && dirty.top >= SIGNAL_RECT.top
        && dirty.right <= SIGNAL_RECT.right && dirty.bottom <= SIGNAL_RECT.bottom
        && dirty.right > dirty.left && dirty.bottom > dirty.top
}

unsafe fn draw_signal(hdc: HDC, active: bool) {
    // This is the requested enabled state, not a hook-health probe.
    let signal = if active { "[ ENABLED ]" } else { "[ DISABLED ]" };
    text(hdc, signal, 222, 40, 0x00df42f0);
}

unsafe fn paint(hwnd: HWND, view: &View) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    if hdc.is_null() { return; }
    if signal_only(&ps.rcPaint) {
        if view.background.get().is_null() { fill(hdc, &SIGNAL_RECT, 0x0022160d); }
        else { FillRect(hdc, &SIGNAL_RECT, view.background.get()); }
        SetBkMode(hdc, TRANSPARENT as i32);
        SelectObject(hdc, GetStockObject(DEFAULT_GUI_FONT));
        draw_signal(hdc, view.active.get());
        EndPaint(hwnd, &ps);
        return;
    }
    let mut rect = RECT::default();
    GetClientRect(hwnd, &mut rect);
    fill(hdc, &rect, 0x0022160d);
    fill(hdc, &RECT { left: 0, top: 0, right: rect.right, bottom: 4 }, 0x00f7e400);
    fill(hdc, &RECT { left: 16, top: 14, right: 61, bottom: 59 }, 0x00321b21);
    fill(hdc, &RECT { left: 16, top: 62, right: 61, bottom: 64 }, 0x00df42f0);
    SetBkMode(hdc, TRANSPARENT as i32);
    SelectObject(hdc, GetStockObject(DEFAULT_GUI_FONT));
    let icon = SendMessageW(hwnd, WM_GETICON, ICON_SMALL as usize, 0) as HICON;
    if !icon.is_null() { DrawIconEx(hdc, 19, 17, icon, 38, 38, 0, null_mut(), DI_NORMAL); }
    let old_font = if view.heading.get().is_null() { null_mut() } else { SelectObject(hdc, view.heading.get() as _) };
    text(hdc, "CLEAN SCROLL", 72, 13, 0x00faf6f2);
    if !view.heading.get().is_null() { SelectObject(hdc, old_font); }
    text(hdc, "MOTION SYSTEM  /  0.26", 72, 40, 0x00d1c095);
    draw_signal(hdc, view.active.get());
    text(hdc, "01  /  SPEED", 20, 131, 0x00e2d43c);
    text(hdc, "02  /  SMOOTHING", 20, 195, 0x00e2d43c);
    text(hdc, &format!("{} %", view.speed.get()), 281, 131, 0x00f7e400);
    text(hdc, &format!("{} ms", view.smoothing.get()), 281, 195, 0x00f7e400);
    let profile = if view.fluid.get() { "Fluid" } else { "Classic" };
    let duration = view.smoothing.get() * if view.fluid.get() { 1 } else { 3 };
    text(hdc, &format!("{profile} tail: up to {duration} ms"), 20, 248, 0x00d1c095);
    EndPaint(hwnd, &ps);
}

// Keep the native trackbar's mouse, keyboard, and accessibility behavior;
// replace only its painting with a live-filled track and a visible handle.
unsafe fn draw_slider(draw: &NMCUSTOMDRAW, id: u32) {
    let hdc = draw.hdc;
    let mut bounds = RECT::default();
    GetClientRect(draw.hdr.hwndFrom, &mut bounds);
    fill(hdc, &bounds, 0x0022160d);
    let (min, max) = if id == SLIDER_SPEED { (50, 200) } else { (40, 400) };
    let value = (SendMessageW(draw.hdr.hwndFrom, TBM_GETPOS, 0, 0) as i32).clamp(min, max);
    let left = 12;
    let right = (bounds.right - 12).max(left + 1);
    let x = slider_position(value, min, max, left, right);
    let y = bounds.bottom / 2;
    fill(hdc, &RECT { left, top: y - 2, right, bottom: y + 2 }, 0x00644136);
    fill(hdc, &RECT { left, top: y - 2, right: x, bottom: y + 2 }, 0x00e5ed42);
    let brush = CreateSolidBrush(0x00f6ffff);
    let pen = CreatePen(PS_SOLID, 2, 0x00e5ed42);
    if !brush.is_null() && !pen.is_null() {
        let old_brush = SelectObject(hdc, brush as _);
        let old_pen = SelectObject(hdc, pen as _);
        Ellipse(hdc, x - 7, y - 7, x + 8, y + 8);
        SelectObject(hdc, old_pen);
        SelectObject(hdc, old_brush);
    }
    if !pen.is_null() { DeleteObject(pen as _); }
    if !brush.is_null() { DeleteObject(brush as _); }
    if GetFocus() == draw.hdr.hwndFrom { DrawFocusRect(hdc, &bounds); }
}

unsafe fn draw_button(item: &DRAWITEMSTRUCT) {
    let hdc = item.hDC;
    let mut label = [0u16; 128];
    let count = GetWindowTextW(item.hwndItem, label.as_mut_ptr(), label.len() as i32);
    let selected = label[0] == '✓' as u16 || label[0] == '●' as u16;
    let disabled = item.itemState & ODS_DISABLED != 0;
    let pressed = item.itemState & ODS_SELECTED != 0;
    let background = if pressed { 0x0070554b } else if selected { 0x00564228 } else { 0x0032271b };
    let brush = CreateSolidBrush(background);
    let pen = CreatePen(PS_SOLID, 1, if selected { 0x00e5ed42 } else { 0x006c4d4b });
    if !brush.is_null() && !pen.is_null() {
        let old_brush = SelectObject(hdc, brush as _);
        let old_pen = SelectObject(hdc, pen as _);
        RoundRect(hdc, item.rcItem.left, item.rcItem.top, item.rcItem.right, item.rcItem.bottom, 8, 8);
        SelectObject(hdc, old_pen);
        SelectObject(hdc, old_brush);
    }
    if !pen.is_null() { DeleteObject(pen as _); }
    if !brush.is_null() { DeleteObject(brush as _); }
    SetBkMode(hdc, TRANSPARENT as i32);
    SetTextColor(hdc, if disabled { 0x007b7772 } else if selected { 0x00fcf9b8 } else { 0x00e9e6df });
    SelectObject(hdc, GetStockObject(DEFAULT_GUI_FONT));
    let mut rect = item.rcItem;
    DrawTextW(hdc, label.as_ptr(), count, &mut rect, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    if item.itemState & ODS_FOCUS != 0 { DrawFocusRect(hdc, &rect); }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // These pointer-bearing messages are sent synchronously by controls on
    // this UI thread. Never dereference a pointer sent from another thread.
    if pointer_message(msg) && InSendMessageEx(null()) != 0 { return 0; }
    if msg == WM_NCCREATE {
        if !settings_window().is_null() { return 0; }
        let pending = PENDING_VIEW.with(|slot| slot.borrow_mut().take());
        let Some(view) = pending else { return 0; };
        LIVE_VIEW.with(|slot| *slot.borrow_mut() = Some((hwnd, view)));
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let view = view_for(hwnd);
    match msg {
        WM_CREATE => {
            let Some(view) = view.as_ref() else { return -1; };
            view.background.set(CreateSolidBrush(0x0022160d));
            view.heading.set(CreateFontW(-19, 0, 0, 0, 700, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr()));
            button(hwnd, "Enable smoothing", TOGGLE, 20, 82, 320, 34);
            if !slider(hwnd, SLIDER_SPEED, 149, 50, 200, 100) || !slider(hwnd, SLIDER_SMOOTH, 213, 40, 400, 160) { return -1; }
            button(hwnd, "Pass through fine wheel steps", FINE, 20, 269, 320, 31);
            button(hwnd, "Start at sign-in", AUTOSTART, 20, 309, 226, 31);
            button(hwnd, "Exit", QUIT, 254, 309, 86, 31);
            button(hwnd, "Profile: Classic", PROFILE, 20, 348, 320, 28);
            return 0;
        }
        WM_PAINT => { if let Some(view) = view.as_ref() { paint(hwnd, view); return 0; } }
        WM_DRAWITEM if lp != 0 => { draw_button(&*(lp as *const DRAWITEMSTRUCT)); return 1; }
        WM_NOTIFY if lp != 0 => {
            let header = &*(lp as *const NMHDR);
            let id = header.idFrom as u32;
            if header.code == (-12i32 as u32) && (id == SLIDER_SPEED || id == SLIDER_SMOOTH) {
                let draw = &*(lp as *const NMCUSTOMDRAW);
                if draw.dwDrawStage == 1 { draw_slider(draw, id); return 4; }
            }
        }
        WM_CTLCOLORSTATIC => {
            if let Some(view) = view.as_ref() {
                let background = view.background.get();
                if !background.is_null() {
                    SetBkColor(wp as HDC, 0x0022160d);
                    return background as isize;
                }
            }
        }
        WM_HSCROLL if lp != 0 => {
            let Some(view) = view.as_ref() else { return 0; };
            let control = lp as HWND;
            for id in [SLIDER_SPEED, SLIDER_SMOOTH] {
                if control == GetDlgItem(hwnd, id as i32) {
                    let value = SendMessageW(control, TBM_GETPOS, 0, 0);
                    let previous = if id == SLIDER_SPEED { view.speed.get() } else { view.smoothing.get() };
                    if crate::queue_event(view.owner, Event::Value(id, value as u32)) {
                        if id == SLIDER_SPEED { view.speed.set(value as u32); }
                        else { view.smoothing.set(value as u32); }
                        let label = if id == SLIDER_SPEED { &SPEED_VALUE_RECT } else { &SMOOTH_VALUE_RECT };
                        InvalidateRect(hwnd, label, 0);
                        if id == SLIDER_SMOOTH { InvalidateRect(hwnd, &PROFILE_DETAIL_RECT, 0); }
                    } else {
                        // Keep the displayed value in sync if the update could not be queued.
                        SendMessageW(control, TBM_SETPOS, 1, previous as isize);
                    }
                    // Native trackbars normally invalidate only the old and new
                    // thumbs. Our filled track must redraw across its full width.
                    InvalidateRect(control, null(), 0);
                    break;
                }
            }
            return 0;
        }
        WM_COMMAND => {
            if let Some(view) = view.as_ref() {
                let id = (wp & 0xffff) as u32;
                crate::queue_event(view.owner, Event::Command(id));
            }
            return 0;
        }
        UI_REFRESH => {
            let active = wp & 1 != 0;
            let fine = wp & 2 != 0;
            let autostart = wp & 4 != 0;
            let auto_unavailable = wp & 8 != 0;
            let fluid = wp & 16 != 0;
            let auto_repair = wp & 32 != 0;
            SetWindowTextW(GetDlgItem(hwnd, TOGGLE as i32), wide(if active { "●  Disable smoothing" } else { "○  Enable smoothing" }).as_ptr());
            SetWindowTextW(GetDlgItem(hwnd, FINE as i32), wide(if fine { "✓  Pass through fine wheel steps" } else { "○  Pass through fine wheel steps" }).as_ptr());
            let auto_button = GetDlgItem(hwnd, AUTOSTART as i32);
            EnableWindow(auto_button, (!auto_unavailable) as i32);
            SetWindowTextW(auto_button, wide(if auto_unavailable { "Autostart unavailable" } else if auto_repair { "Repair old autostart..." } else if autostart { "✓  Start at sign-in" } else { "○  Start at sign-in" }).as_ptr());
            let profile = GetDlgItem(hwnd, PROFILE as i32);
            EnableWindow(profile, (!active) as i32);
            let profile_label = match (fluid, active) {
                (true, true) => "✓  Fluid - turn smoothing off to change",
                (false, true) => "○  Classic - turn smoothing off to change",
                (true, false) => "✓  Profile: Fluid (experimental)",
                (false, false) => "○  Profile: Classic",
            };
            SetWindowTextW(profile, wide(profile_label).as_ptr());
            if let Some(view) = view.as_ref() {
                if view.active.replace(active) != active {
                    InvalidateRect(hwnd, &SIGNAL_RECT, 0);
                }
            }
            let speed = (lp as u32) & 0xffff;
            let smoothing = ((lp as u32) >> 16) & 0xffff;
            if let Some(view) = view.as_ref() {
                view.speed.set(speed);
                view.smoothing.set(smoothing);
                view.fluid.set(fluid);
                InvalidateRect(hwnd, &SPEED_VALUE_RECT, 0);
                InvalidateRect(hwnd, &SMOOTH_VALUE_RECT, 0);
                InvalidateRect(hwnd, &PROFILE_DETAIL_RECT, 0);
            }
            for (id, value) in [(SLIDER_SPEED, speed), (SLIDER_SMOOTH, smoothing)] {
                let control = GetDlgItem(hwnd, id as i32);
                if SendMessageW(control, TBM_GETPOS, 0, 0) != value as isize {
                    SendMessageW(control, TBM_SETPOS, 1, value as isize);
                }
            }
            return 0;
        }
        WM_SIZE if wp == SIZE_MINIMIZED as usize => { DestroyWindow(hwnd); return 0; }
        WM_CLOSE => { DestroyWindow(hwnd); return 0; }
        WM_NCDESTROY => {
            let removed = remove_view(hwnd);
            // The local callback reference (and any outer callback reference)
            // keeps GDI objects alive until the last user has returned.
            drop(removed);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

pub fn pointer_message(msg: u32) -> bool {
    matches!(msg, WM_NCCREATE | WM_NOTIFY | WM_DRAWITEM)
}

#[cfg(test)]
mod tests {
    use super::{pointer_message, signal_only, slider_position, SIGNAL_RECT};
    use windows_sys::Win32::Foundation::RECT;
    #[test]
    fn slider_fill_respects_range_and_clamps() {
        assert_eq!(slider_position(50, 50, 200, 12, 312), 12);
        assert_eq!(slider_position(125, 50, 200, 12, 312), 162);
        assert_eq!(slider_position(200, 50, 200, 12, 312), 312);
        assert_eq!(slider_position(900, 50, 200, 12, 312), 312);
    }

    #[test]
    fn status_fast_path_only_for_signal_area() {
        assert!(signal_only(&SIGNAL_RECT));
        assert!(signal_only(&RECT { left: 230, top: 42, right: 300, bottom: 55 }));
        assert!(!signal_only(&RECT { left: 20, top: 14, right: 355, bottom: 64 }));
        assert!(!signal_only(&RECT { left: 220, top: 40, right: 220, bottom: 60 }));
    }

    #[test]
    fn pointer_message_classification() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{WM_NCCREATE, WM_NOTIFY, WM_DRAWITEM, WM_TIMER};
        assert!(pointer_message(WM_NCCREATE));
        assert!(pointer_message(WM_NOTIFY));
        assert!(pointer_message(WM_DRAWITEM));
        assert!(!pointer_message(WM_TIMER));
    }
}

pub unsafe fn open(owner: HWND) -> Result<HWND, &'static str> {
    let existing = settings_window();
    if !existing.is_null() { ShowWindow(existing, SW_RESTORE); SetForegroundWindow(existing); return Ok(existing); }
    let instance = GetModuleHandleW(null());
    let controls = INITCOMMONCONTROLSEX { dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_BAR_CLASSES };
    if InitCommonControlsEx(&controls) == 0 { return Err("Could not initialize the sliders."); }
    let class_name = wide(CLASS_NAME);
    let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: instance, lpszClassName: class_name.as_ptr(), hCursor: LoadCursorW(null_mut(), IDC_ARROW), ..std::mem::zeroed() };
    if RegisterClassW(&class) == 0 && GetLastError() != 1410 { return Err("Could not register the settings window class."); }
    let view = Rc::new(View {
        owner, speed: Cell::new(100), smoothing: Cell::new(160), fluid: Cell::new(false),
        active: Cell::new(false), background: Cell::new(null_mut()), heading: Cell::new(null_mut()),
    });
    PENDING_VIEW.with(|slot| *slot.borrow_mut() = Some(Rc::clone(&view)));
    let window = CreateWindowExW(0, class_name.as_ptr(), wide("Clean Scroll 0.26").as_ptr(), WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
        CW_USEDEFAULT, CW_USEDEFAULT, 380, 420, owner, null_mut(), instance, null());
    // If creation failed before WM_NCCREATE, the pending Rc is still ours.
    // If it failed later, WM_NCDESTROY normally removed the live Rc already.
    drop(PENDING_VIEW.with(|slot| slot.borrow_mut().take()));
    if window.is_null() {
        let leftover = LIVE_VIEW.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot.as_ref().is_some_and(|(_, live)| Rc::ptr_eq(live, &view)) {
                slot.take()
            } else { None }
        });
        drop(leftover);
        return Err("Could not open the settings window.");
    }
    if settings_window() != window { return Err("The settings window closed during creation."); }
    let dark: i32 = 1;
    // Windows may decline this attribute; retain the system frame if so.
    DwmSetWindowAttribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, (&dark as *const i32).cast(), std::mem::size_of::<i32>() as u32);
    ShowWindow(window, SW_SHOWNORMAL);
    SetForegroundWindow(window);
    Ok(window)
}
