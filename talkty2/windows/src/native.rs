//! Windows message boundary. Defer application actions until DispatchMessage
//! returns so nested Win32 callbacks never alias mutable Rust application state.
use crate::{
    paint::*,
    view::{EditType, Field},
};
use anyhow::{Context, Result, ensure};
use std::{
    cell::RefCell,
    collections::VecDeque,
    path::Path,
    ptr::{null, null_mut},
};
use talkty::desktop::wide;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::{LibraryLoader::GetModuleHandleW, Registry::*},
    UI::{
        Controls::{EM_SETCUEBANNER, EM_SETLIMITTEXT, WM_MOUSELEAVE},
        HiDpi::*,
        Shell::*,
        WindowsAndMessaging::*,
    },
};
pub const TRAY: u32 = WM_APP + 7;
pub const WAKE: u32 = WM_APP + 8;
pub const OPEN: u32 = WM_APP + 9;
pub const TASKBAR: u32 = WM_APP + 10;
pub const PULSE: u32 = WM_APP + 12;
pub const FRAME: u32 = WM_APP + 11;
const NAME: &str = "Version2.Talkty.Desktop.2";
#[derive(Clone, Copy)]
pub struct Event {
    pub window: HWND,
    pub msg: u32,
    pub w: usize,
    pub l: isize,
}
thread_local! {
 static EVENTS:RefCell<VecDeque<Event>>=const{RefCell::new(VecDeque::new())};
 static FRAME_DIRTY:std::cell::Cell<bool>=const{std::cell::Cell::new(true)};
 static FRAME_PENDING:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
 static FRONT:RefCell<Option<(HWND,Canvas)>>=const{RefCell::new(None)};
 static SHELL:u32=unsafe{RegisterWindowMessageW(wide("TaskbarCreated").as_ptr())};
}
pub fn next() -> Option<Event> {
    EVENTS.with_borrow_mut(|q| q.pop_front())
}
fn post(window: HWND, msg: u32, w: usize, l: isize) {
    EVENTS.with_borrow_mut(|q| q.push_back(Event { window, msg, w, l }))
}
pub fn dpi(hwnd: HWND) -> u32 {
    unsafe { GetDpiForWindow(hwnd).max(96) }
}
pub fn point(hwnd: HWND, l: isize) -> (i32, i32) {
    let d = dpi(hwnd) as i32;
    (
        (l as i16 as i32) * 96 / d,
        ((l >> 16) as i16 as i32) * 96 / d,
    )
}
/// A posted frame wakes GetMessage even when the change originates in a
/// synchronous callback. Never put references to App inside a window procedure.
pub fn dirty() -> bool {
    FRAME_DIRTY.with(|s| s.get())
}
pub fn invalidate(hwnd: HWND) {
    FRAME_DIRTY.with(|dirty| dirty.set(true));
    FRAME_PENDING.with(|pending| {
        if !pending.replace(true) && unsafe { PostMessageW(hwnd, FRAME, 0, 0) } == 0 {
            pending.set(false)
        }
    })
}
pub fn paint(hwnd: HWND, draw: impl FnOnce(&mut Canvas)) -> Result<()> {
    let d = dpi(hwnd);
    let mut surface = match FRONT.take() {
        Some((_, c)) if c.at_dpi(d) => c,
        _ => Canvas::new(W, H, d)?,
    };
    draw(&mut surface);
    FRONT.replace(Some((hwnd, surface)));
    FRAME_DIRTY.with(|dirty| dirty.set(false));
    // Keep an immutable completed frame available even inside menu, sizing
    // and activation loops. BitBlt happens inside BeginPaint/EndPaint.
    unsafe {
        RedrawWindow(
            hwnd,
            null(),
            null_mut(),
            RDW_INVALIDATE | RDW_UPDATENOW | RDW_NOERASE | RDW_NOCHILDREN,
        );
    }
    Ok(())
}
/// Only the meter changes on a normal audio tick. Avoid relayout, repeated
/// dictionary searches and repainting every history row at frame rate.
pub fn refresh_region(hwnd: HWND, [x, y, w, h]: Box2, draw: impl FnOnce(&mut Canvas)) {
    if dirty() {
        return;
    }
    let d = dpi(hwnd);
    let valid = FRONT.with_borrow_mut(|frame| {
        if let Some((owner, c)) = frame
            && *owner == hwnd
            && c.at_dpi(d)
        {
            draw(c);
            true
        } else {
            false
        }
    });
    if !valid {
        invalidate(hwnd);
        return;
    }
    let rect = RECT {
        left: scale(d, x),
        top: scale(d, y),
        right: scale(d, x + w),
        bottom: scale(d, y + h),
    };
    unsafe {
        RedrawWindow(
            hwnd,
            &rect,
            null_mut(),
            RDW_INVALIDATE | RDW_UPDATENOW | RDW_NOERASE | RDW_NOCHILDREN,
        );
    }
}
fn present(hwnd: HWND, dc: HDC) {
    if dc.is_null() {
        return;
    }
    FRONT.with_borrow(|front| {
        if let Some((owner, c)) = front
            && *owner == hwnd
        {
            c.blit(dc);
        }
    });
}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe {
        match msg {
            // Bare Alt after the global shortcut must not enter a modal
            // menu loop. Retain the explicit Alt+Space system menu.
            WM_SYSCOMMAND if w as u32 & 0xfff0 == SC_KEYMENU && l == 0 => return 0,
            WM_ERASEBKGND => return 1,
            WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
                let dc = w as HDC;
                SetTextColor(dc, color(WHITE));
                SetBkColor(dc, color(INPUT));
                SetDCBrushColor(dc, color(INPUT));
                return GetStockObject(DC_BRUSH) as isize;
            }
            WM_PAINT => {
                let mut p = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut p);
                present(hwnd, dc);
                EndPaint(hwnd, &p);
            }
            WM_PRINTCLIENT => present(hwnd, w as HDC),
            FRAME => {
                FRAME_PENDING.with(|pending| pending.set(false));
                post(hwnd, msg, w, l)
            }
            WM_DPICHANGED if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_LAYERED != 0 => {
                // UpdateLayeredWindow already uses the destination DPI.
            }
            WM_DPICHANGED => {
                let pos = &*(l as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    pos.left,
                    pos.top,
                    pos.right - pos.left,
                    pos.bottom - pos.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                post(hwnd, msg, w, 0)
            }
            WM_LBUTTONDOWN
                if point(hwnd, l).1 < 50
                    && point(hwnd, l).0 < 264
                    && GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE == 0 =>
            {
                return DefWindowProcW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
            }
            WM_SHOWWINDOW | WM_ACTIVATE | WM_SIZE | WM_DISPLAYCHANGE | WM_SETFOCUS => {
                if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_LAYERED == 0
                    && (msg != WM_SHOWWINDOW || w != 0)
                {
                    invalidate(hwnd)
                }
                return DefWindowProcW(hwnd, msg, w, l);
            }
            WM_NCHITTEST if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_LAYERED != 0 => {
                return HTTRANSPARENT as isize;
            }
            WM_LBUTTONUP | WM_HOTKEY | WM_COMMAND | WM_TIMER | WM_CLOSE | WM_MOUSEWHEEL
            | WM_MOUSELEAVE | WM_MOUSEMOVE | WM_SETTINGCHANGE | WM_KEYDOWN | TRAY | WAKE | OPEN
            | PULSE => post(hwnd, msg, w, l),
            WM_SETCURSOR if l as u16 == HTCLIENT as u16 => {
                SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
                return 1;
            }
            _ if SHELL.with(|id| *id == msg && msg != 0) => post(hwnd, TASKBAR, w, l),
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
    }
    0
}
pub fn alert(hwnd: HWND, message: &str) -> bool {
    unsafe {
        MessageBoxW(
            hwnd,
            wide(message).as_ptr(),
            wide("Talkty 2").as_ptr(),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        ) == IDYES
    }
}
pub fn error(message: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(message).as_ptr(),
            wide("Talkty 2").as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}
fn class_name(test: bool) -> Vec<u16> {
    wide(if test {
        "Version2.Talkty.RenderCheck"
    } else {
        NAME
    })
}
/// Held through worker shutdown so Setup will not replace a running build.
pub struct Instance(HANDLE);
impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
pub fn acquire(startup: bool) -> Result<Option<Instance>> {
    use windows_sys::Win32::System::Threading::CreateMutexW;
    unsafe {
        let handle = CreateMutexW(null(), 0, wide(r"Local\Version2.Talkty.Desktop.2").as_ptr());
        let present = GetLastError() == ERROR_ALREADY_EXISTS;
        ensure!(!handle.is_null(), "Cannot open the application lock");
        let instance = Instance(handle);
        let window = FindWindowW(wide(NAME).as_ptr(), wide("Talkty 2").as_ptr());
        if !window.is_null() || present {
            if !startup && !window.is_null() {
                let mut pid = 0;
                GetWindowThreadProcessId(window, &mut pid);
                if pid != 0 {
                    AllowSetForegroundWindow(pid);
                }
                PostMessageW(window, OPEN, 0, 0);
            }
            return Ok(None);
        }
        Ok(Some(instance))
    }
}
pub fn create(test: bool) -> Result<Option<HWND>> {
    unsafe {
        let class = class_name(test);
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            hIcon: LoadIconW(instance, std::ptr::without_provenance::<u16>(1)),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        ensure!(RegisterClassW(&wc) != 0, "Window class registration failed");
        make(test, false).map(Some)
    }
}
pub fn overlay_window(test: bool) -> Result<HWND> {
    make(test, true)
}
fn make(test: bool, pill: bool) -> Result<HWND> {
    let class = class_name(test);
    unsafe {
        let instance = GetModuleHandleW(null());
        let (w, h) = if pill { (PILL_W, PILL_H) } else { (W, H) };
        let style = if pill {
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_LAYERED
        } else if test {
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE
        } else {
            WS_EX_APPWINDOW
        };
        let flags = WS_POPUP | WS_CLIPCHILDREN | if pill { 0 } else { WS_SYSMENU | WS_MINIMIZEBOX };
        let hwnd = CreateWindowExW(
            style,
            class.as_ptr(),
            wide(if pill { "Talkty overlay" } else { "Talkty 2" }).as_ptr(),
            flags,
            0,
            0,
            w,
            h,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        ensure!(!hwnd.is_null(), "Cannot open Talkty window");
        let d = dpi(hwnd);
        let work = work_area(None);
        let (width, height) = (scale(d, w), scale(d, h));
        let x = work.left + ((work.right - work.left - width) / 2).max(0);
        let y = work.top + ((work.bottom - work.top - height) / 2).max(0);
        let (x, y) = if test { (-24000, -24000) } else { (x, y) };
        SetWindowPos(
            hwnd,
            null_mut(),
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
        if !pill {
            round(hwnd);
        }
        Ok(hwnd)
    }
}
pub fn round(hwnd: HWND) {
    let d = dpi(hwnd);
    unsafe {
        let corner = 2u32;
        // A custom region disables DWM's antialiased corners and shadow.
        if DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&corner as *const u32).cast(),
            4,
        ) >= 0
        {
            return;
        }
        let reg = CreateRoundRectRgn(
            0,
            0,
            scale(d, W) + 1,
            scale(d, H) + 1,
            scale(d, 24),
            scale(d, 24),
        );
        if SetWindowRgn(hwnd, reg, 1) == 0 {
            DeleteObject(reg);
        }
    }
}
fn work_area(pos: Option<(i32, i32)>) -> RECT {
    unsafe {
        let mut pt = POINT::default();
        if let Some((x, y)) = pos {
            pt = POINT { x, y }
        } else {
            GetCursorPos(&mut pt);
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut info);
        info.rcWork
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub x: i32,
    pub y: i32,
    pub dpi: u32,
}
impl Placement {
    fn layout(r: RECT, d: u32, anchor: Option<(i32, i32)>) -> Self {
        let w = scale(d, PILL_W);
        let h = scale(d, PILL_H);
        let margin = scale(d, 6);
        let (x, y) = anchor.map_or(
            (
                r.left + (r.right - r.left - w) / 2,
                r.bottom - h - scale(d, 12),
            ),
            |(x, y)| {
                let below = y + scale(d, 7);
                let above = y - h - scale(d, 24);
                (
                    x - scale(d, 3),
                    if below + h + margin > r.bottom {
                        above
                    } else {
                        below
                    },
                )
            },
        );
        Self {
            x: x.min(r.right - w - margin).max(r.left + margin),
            y: y.min(r.bottom - h - margin).max(r.top + margin),
            dpi: d,
        }
    }
}
fn target_monitor(active: HWND, anchor: Option<(i32, i32)>) -> HMONITOR {
    unsafe {
        if let Some((x, y)) = anchor {
            MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST)
        } else if !active.is_null() && IsIconic(active) == 0 && active != GetDesktopWindow() {
            MonitorFromWindow(active, MONITOR_DEFAULTTONEAREST)
        } else {
            null_mut()
        }
    }
}
pub fn placement(near: bool, previous: Option<Placement>) -> Placement {
    unsafe {
        let active = GetForegroundWindow();
        let anchor = near.then(talkty::desktop::caret).flatten();
        let mut monitor = target_monitor(active, anchor);
        if monitor.is_null() {
            if let Some(p) = previous {
                return p;
            }
            let mut cursor = POINT::default();
            GetCursorPos(&mut cursor);
            monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        }
        monitor_placement(monitor, anchor)
            .or(previous)
            .unwrap_or_else(|| Placement::layout(work_area(None), 96, None))
    }
}
fn monitor_placement(monitor: HMONITOR, anchor: Option<(i32, i32)>) -> Option<Placement> {
    unsafe {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        let (mut dx, mut dy) = (96, 96);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) < 0 {
            dx = 96
        }
        Some(Placement::layout(info.rcWork, dx.max(96), anchor))
    }
}
pub fn show(hwnd: HWND) {
    unsafe {
        ShowWindow(hwnd, SW_RESTORE);
        RedrawWindow(
            hwnd,
            null(),
            null_mut(),
            RDW_INVALIDATE | RDW_UPDATENOW | RDW_ALLCHILDREN,
        );
        SetForegroundWindow(hwnd);
    }
    invalidate(hwnd)
}
pub fn hide(hwnd: HWND) {
    unsafe {
        ShowWindow(hwnd, SW_HIDE);
    }
}
pub fn tray(hwnd: HWND, action: u32) -> bool {
    unsafe {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 2,
            uFlags: NIF_ICON | NIF_TIP | NIF_MESSAGE,
            uCallbackMessage: TRAY,
            hIcon: LoadIconW(
                GetModuleHandleW(null()),
                std::ptr::without_provenance::<u16>(1),
            ),
            ..Default::default()
        };
        let t = wide("Talkty 2");
        data.szTip[..t.len()].copy_from_slice(&t);
        Shell_NotifyIconW(action, &data) != 0
    }
}
pub fn menu(hwnd: HWND, labels: &[String], selected: Option<usize>) -> Option<usize> {
    unsafe {
        let m = CreatePopupMenu();
        if m.is_null() {
            return None;
        }
        for (i, title) in labels.iter().enumerate() {
            AppendMenuW(
                m,
                if Some(i) == selected {
                    MF_CHECKED
                } else {
                    MF_STRING
                },
                i + 1,
                wide(&title.replace('&', "&&")).as_ptr(),
            );
        }
        let mut p = POINT::default();
        GetCursorPos(&mut p);
        SetForegroundWindow(hwnd);
        let id = TrackPopupMenu(
            m,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            p.x,
            p.y,
            0,
            hwnd,
            null(),
        );
        DestroyMenu(m);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        (id as usize).checked_sub(1)
    }
}
pub struct Edit {
    pub h: HWND,
    font: HFONT,
    pub x: i32,
    pub y: i32,
}
impl Drop for Edit {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.h);
            DeleteObject(self.font);
        }
    }
}
impl Edit {
    pub fn create(parent: HWND, id: usize, field: Field) -> Result<Self> {
        let d = dpi(parent);
        let [x, y, w, h] = field.rect;
        let style = match field.kind {
            EditType::Multi | EditType::Read => {
                ES_MULTILINE
                    | ES_AUTOVSCROLL
                    | ES_WANTRETURN
                    | if matches!(field.kind, EditType::Read) {
                        ES_READONLY
                    } else {
                        0
                    }
            }
            EditType::Secret => ES_AUTOHSCROLL | ES_PASSWORD,
            EditType::Single => ES_AUTOHSCROLL,
        };
        let scroll = if style & ES_MULTILINE != 0 {
            WS_VSCROLL
        } else {
            0
        };
        unsafe {
            let edit = CreateWindowExW(
                0,
                wide("EDIT").as_ptr(),
                wide(&field.text).as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | scroll | style as u32,
                scale(d, x),
                scale(d, y),
                scale(d, w),
                scale(d, h),
                parent,
                (id + 100) as HMENU,
                GetModuleHandleW(null()),
                null(),
            );
            ensure!(!edit.is_null(), "Cannot create text field");
            let f = font(d, 15, 400, "Segoe UI");
            SendMessageW(edit, WM_SETFONT, f as usize, 1);
            SendMessageW(
                edit,
                EM_SETLIMITTEXT,
                if style & ES_MULTILINE != 0 {
                    500000
                } else {
                    4096
                },
                0,
            );
            SendMessageW(edit, EM_SETCUEBANNER, 1, wide(field.hint).as_ptr() as isize);
            Ok(Self {
                h: edit,
                font: f,
                x,
                y,
            })
        }
    }
    pub fn selection(&self) -> Option<String> {
        let (mut start, mut end) = (0u32, 0u32);
        unsafe {
            SendMessageW(
                self.h,
                windows_sys::Win32::UI::Controls::EM_GETSEL,
                (&mut start as *mut u32) as usize,
                (&mut end as *mut u32) as isize,
            );
        }
        // EM_GETSEL positions are UTF-16 code units, not Rust byte offsets.
        if start >= end || end - start > 256 {
            return None;
        }
        let text = wide(&self.text());
        let selected = String::from_utf16(text.get(start as usize..end as usize)?).ok()?;
        let selected = selected.trim();
        (!selected.is_empty() && !selected.contains(['\n', '\r', '=']))
            .then(|| selected.to_string())
    }
    pub fn text(&self) -> String {
        unsafe {
            let mut buf = vec![0u16; GetWindowTextLengthW(self.h) as usize + 1];
            let n = GetWindowTextW(self.h, buf.as_mut_ptr(), buf.len() as i32);
            String::from_utf16_lossy(&buf[..n as usize])
        }
    }
}
const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
fn startup_line(exe: &Path) -> Result<String> {
    Ok(format!(
        "\"{}\" --startup",
        exe.to_str().context("Unsupported program path")?
    ))
}
pub fn login() -> bool {
    let Ok(path) = std::env::current_exe() else {
        return false;
    };
    let Ok(expected) = startup_line(&path) else {
        return false;
    };
    let mut buffer = vec![0u16; 32768];
    let mut bytes = std::mem::size_of_val(buffer.as_slice()) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(RUN).as_ptr(),
            wide("Talkty2").as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if result != ERROR_SUCCESS {
        return false;
    }
    let n = buffer.iter().position(|v| *v == 0).unwrap_or(buffer.len());
    let saved = String::from_utf16_lossy(&buffer[..n]);
    saved.eq_ignore_ascii_case(&expected)
        || saved.eq_ignore_ascii_case(&format!("\"{}\"", path.display()))
}
pub fn set_login(enable: bool) -> Result<()> {
    let path = std::env::current_exe()?;
    let v = wide(&startup_line(&path)?);
    let ok = unsafe {
        if enable {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                wide(RUN).as_ptr(),
                wide("Talkty2").as_ptr(),
                REG_SZ,
                v.as_ptr().cast(),
                (v.len() * 2) as u32,
            )
        } else {
            RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                wide(RUN).as_ptr(),
                wide("Talkty2").as_ptr(),
            )
        }
    };
    ensure!(
        ok == ERROR_SUCCESS || (!enable && ok == ERROR_FILE_NOT_FOUND),
        "Could not update sign-in preference"
    );
    Ok(())
}
pub fn open_release() {
    unsafe {
        ShellExecuteW(
            null_mut(),
            wide("open").as_ptr(),
            wide("https://github.com/v2matosevic/Talkty/releases/latest").as_ptr(),
            null(),
            null(),
            SW_SHOW,
        );
    }
}
pub fn dump(canvas: &Canvas, edits: &[Edit], path: &Path) -> Result<()> {
    for edit in edits {
        canvas.include_edit(edit.h, edit.x, edit.y)
    }
    canvas.png(path)
}

/// Open Windows' own permission UI on a user click. This never changes policy.
pub fn microphone_settings() -> Result<()> {
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            wide("open").as_ptr(),
            wide("ms-settings:privacy-microphone").as_ptr(),
            null(),
            null(),
            SW_SHOW,
        )
    };
    ensure!(
        result as isize > 32,
        "Open Windows Settings > Privacy > Microphone manually."
    );
    Ok(())
}
pub fn microphone_policy() -> &'static str {
    const KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    let levels = [
        (HKEY_LOCAL_MACHINE, KEY.to_string()),
        (HKEY_CURRENT_USER, KEY.to_string()),
        (HKEY_CURRENT_USER, format!("{KEY}\\NonPackaged")),
    ];
    let mut granted = 0;
    for (hkey, key) in levels {
        let mut buf = [0u16; 64];
        let mut len = std::mem::size_of_val(&buf) as u32;
        let result = unsafe {
            RegGetValueW(
                hkey,
                wide(&key).as_ptr(),
                wide("Value").as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                buf.as_mut_ptr().cast(),
                &mut len,
            )
        };
        if result == ERROR_SUCCESS {
            let end = buf.iter().position(|&x| x == 0).unwrap_or(buf.len());
            match String::from_utf16_lossy(&buf[..end]).as_str() {
                "Deny" => return "Blocked in Windows",
                "Allow" => granted += 1,
                _ => {}
            }
        }
    }
    if granted == 3 {
        "Allowed in Windows"
    } else {
        "Check Windows settings"
    }
}
pub fn storage_probe(dir: &Path) -> Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(dir)?;
    let plain = b"Talkty storage permission test";
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    f.write_all(&talkty::protect::seal(plain)?)?;
    f.as_file().sync_all()?;
    ensure!(
        talkty::protect::open(&std::fs::read(f.path())?)? == plain,
        "Windows data protection unavailable"
    );
    Ok(())
}

/// Drive the same placement path using an invisible window on each physical
/// monitor. No activation, foreground window changes or desktop capture.
pub fn verify_placement(window: HWND, pill: HWND, view: &crate::view::View) -> Result<usize> {
    unsafe extern "system" fn collect(
        mon: HMONITOR,
        _dc: HDC,
        _rect: *mut RECT,
        ctx: LPARAM,
    ) -> i32 {
        let result = unsafe { &mut *(ctx as *mut Vec<HMONITOR>) };
        result.push(mon);
        1
    }
    let mut list = Vec::<HMONITOR>::new();
    unsafe {
        ShowWindow(window, SW_HIDE);
        ensure!(
            EnumDisplayMonitors(
                null_mut(),
                null(),
                Some(collect),
                (&mut list as *mut Vec<HMONITOR>) as isize
            ) != 0
                && !list.is_empty(),
            "Monitor enumeration failed"
        );
        for monitor in &list {
            let at = monitor_placement(*monitor, None).context("Monitor work area")?;
            ensure!(
                SetWindowPos(
                    window,
                    null_mut(),
                    at.x,
                    at.y - 100,
                    40,
                    40,
                    SWP_NOACTIVATE | SWP_NOZORDER
                ) != 0,
                "Probe placement"
            );
            let active = target_monitor(window, None);
            ensure!(active == *monitor, "Selected wrong focus monitor");
            let pos = monitor_placement(active, None).context("Missing focus monitor")?;
            let mut canvas = Canvas::new(PILL_W, PILL_H, pos.dpi)?;
            view.overlay(&mut canvas);
            canvas.show_layer(pill, pos.x, pos.y, 0)?;
            let mut area = RECT::default();
            ensure!(
                GetWindowRect(pill, &mut area) != 0
                    && area.left == pos.x
                    && area.top == pos.y
                    && area.right - area.left == scale(pos.dpi, PILL_W)
                    && area.bottom - area.top == scale(pos.dpi, PILL_H),
                "Layered HUD mismatch at {},{}",
                pos.x,
                pos.y
            );
            ensure!(
                GetForegroundWindow() != pill && GetForegroundWindow() != window,
                "Overlay took focus"
            );
            println!(
                "Overlay {}x{} at {},{} ({} DPI)",
                area.right - area.left,
                area.bottom - area.top,
                pos.x,
                pos.y,
                pos.dpi
            );
        }
    }
    Ok(list.len())
}

#[cfg(test)]
mod placement_tests {
    use super::*;
    #[test]
    fn focus_on_left_and_scaled_secondary_monitors() {
        for (left, top, d) in [
            (-1920, 70, 96),
            (1920, -800, 144),
            (-3840, -2160, 192),
            (0, 0, 120),
        ] {
            let work = RECT {
                left,
                top,
                right: left + 1920,
                bottom: top + 1040,
            };
            let p = Placement::layout(work, d, None);
            assert!((p.x + scale(d, PILL_W) / 2 - left - 960).abs() <= 1);
            assert_eq!(work.bottom - p.y - scale(d, PILL_H), scale(d, 12));
            let near = Placement::layout(work, d, Some((work.right - 8, work.bottom - 4)));
            assert!(near.y + scale(d, PILL_H) < work.bottom - 4);
            assert!(near.x + scale(d, PILL_W) <= work.right);
        }
    }
}

#[cfg(test)]
mod startup_tests {
    use super::*;
    #[test]
    fn run_key_quotes_spaces_and_keeps_sign_in_separate() {
        let path = Path::new(r"C:\Users\A B\Apps\Talkty.exe");
        assert_eq!(
            startup_line(path).unwrap(),
            r#""C:\Users\A B\Apps\Talkty.exe" --startup"#
        );
    }
}
