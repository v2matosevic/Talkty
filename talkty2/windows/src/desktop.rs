//! Hotkeys and guarded clipboard delivery. Only the complete result can request Ctrl+V.
use anyhow::{Result, bail, ensure};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{mem::size_of, ptr::null_mut, thread, time::Duration};
use windows_sys::Win32::{
    Foundation::{CloseHandle, GlobalFree, HWND},
    Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
    System::{DataExchange::*, Memory::*, Ole::CF_UNICODETEXT, Threading::*},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
pub fn shortcut(text: &str) -> Result<(u32, u32)> {
    let mut mods = MOD_NOREPEAT;
    let mut key = 0;
    for name in text.split('+').map(|s| s.trim().to_ascii_uppercase()) {
        let m = match name.as_str() {
            "CTRL" | "CONTROL" => MOD_CONTROL,
            "ALT" => MOD_ALT,
            "SHIFT" => MOD_SHIFT,
            "WIN" => MOD_WIN,
            _ => {
                ensure!(key == 0, "Specify one key with modifiers");
                key = match name.as_str() {
                    "SPACE" => VK_SPACE as u32,
                    v if v.len() == 1 && v.as_bytes()[0].is_ascii_alphanumeric() => {
                        v.as_bytes()[0] as u32
                    }
                    v if v.starts_with('F') => {
                        let n = v[1..].parse::<u32>()?;
                        ensure!((1..=24).contains(&n), "Use F1 to F24");
                        VK_F1 as u32 + n - 1
                    }
                    _ => bail!("Use Ctrl, Alt, Shift or Win plus a letter, digit, Space or F-key"),
                };
                continue;
            }
        };
        ensure!(mods & m == 0, "Repeated shortcut modifier");
        mods |= m;
    }
    ensure!(
        key != 0 && (mods != MOD_NOREPEAT || (VK_F1 as u32..=VK_F24 as u32).contains(&key)),
        "Choose a modified shortcut or F-key"
    );
    Ok((mods, key))
}
pub fn register(hwnd: isize, id: i32, text: &str) -> Result<()> {
    let (mods, key) = shortcut(text)?;
    ensure!(
        unsafe { RegisterHotKey(hwnd as HWND, id, mods, key) } != 0,
        "{text} unavailable. Choose a free shortcut."
    );
    Ok(())
}
pub fn down(key: u16) -> bool {
    unsafe { GetAsyncKeyState(key as i32) < 0 }
}
pub fn held() -> bool {
    down(VK_SPACE) && down(VK_CONTROL) && down(VK_MENU)
}
pub fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}
struct Clip;
impl Clip {
    // Background delivery can wait a little longer for a clipboard manager,
    // a screenshot or a terminal's native clipboard reader to let go.
    fn for_delivery(hwnd: isize) -> Result<Self> {
        let start = std::time::Instant::now();
        let mut wait = 4;
        loop {
            if unsafe { OpenClipboard(hwnd as HWND) } != 0 {
                return Ok(Self);
            }
            if start.elapsed() >= Duration::from_millis(240) {
                bail!("Clipboard busy")
            }
            thread::sleep(Duration::from_millis(wait));
            wait = (wait * 2).min(24);
        }
    }
    fn open(hwnd: isize) -> Result<Self> {
        for attempt in 0..4 {
            if unsafe { OpenClipboard(hwnd as HWND) } != 0 {
                return Ok(Self);
            }
            if attempt < 3 {
                thread::sleep(Duration::from_millis(12))
            }
        }
        bail!("Clipboard busy. Copy from History.")
    }
    fn read(&self) -> Option<String> {
        // SAFETY: bound the read by the size of the locked global allocation.
        unsafe {
            let h = GetClipboardData(CF_UNICODETEXT as u32);
            if h.is_null() {
                return None;
            }
            let len = GlobalSize(h) / 2;
            if len == 0 || len > 4 * 1024 * 1024 {
                return None;
            }
            let data = GlobalLock(h).cast::<u16>();
            if data.is_null() {
                return None;
            }
            let v = std::slice::from_raw_parts(data, len);
            let text =
                String::from_utf16_lossy(&v[..v.iter().position(|&x| x == 0).unwrap_or(len)]);
            GlobalUnlock(h);
            Some(text)
        }
    }
    fn put(&self, text: &str) -> Result<()> {
        self.write(text, false)
    }
    fn write(&self, text: &str, private: bool) -> Result<()> {
        ensure!(
            !text.contains('\0'),
            "Text contains an invalid clipboard character"
        );
        let data = wide(text);
        // SAFETY: ownership of movable global memory transfers only on success.
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2);
            ensure!(!h.is_null(), "Clipboard allocation failed");
            let p = GlobalLock(h).cast::<u16>();
            if p.is_null() {
                GlobalFree(h);
                bail!("Clipboard lock failed")
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            GlobalUnlock(h);
            // The transient transport should not create a Windows Win+V or
            // cloud clipboard item. An explicit Copy still behaves normally.
            let (format, marker) = if private {
                let f = RegisterClipboardFormatW(
                    wide("ExcludeClipboardContentFromMonitorProcessing").as_ptr(),
                );
                let m = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 4);
                if f == 0 || m.is_null() {
                    if !m.is_null() {
                        GlobalFree(m);
                    }
                    GlobalFree(h);
                    bail!("Private clipboard unavailable")
                }
                (f, m)
            } else {
                (0, null_mut())
            };
            if EmptyClipboard() == 0 || (private && SetClipboardData(format, marker).is_null()) {
                if !marker.is_null() {
                    GlobalFree(marker);
                }
                GlobalFree(h);
                bail!("Clipboard unavailable. Copy from History.")
            }
            if SetClipboardData(CF_UNICODETEXT as u32, h).is_null() {
                GlobalFree(h);
                bail!("Clipboard unavailable. Copy from History.")
            }
        }
        Ok(())
    }
}
impl Drop for Clip {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}
pub fn copy(hwnd: isize, text: &str) -> Result<()> {
    Clip::open(hwnd)?.put(text)
}
fn gui(thread: u32) -> Option<GUITHREADINFO> {
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    (unsafe { GetGUIThreadInfo(thread, &mut info) } != 0).then_some(info)
}
pub fn caret() -> Option<(i32, i32)> {
    let info = gui(0)?;
    if info.hwndCaret.is_null() {
        return None;
    }
    let mut p = windows_sys::Win32::Foundation::POINT {
        x: info.rcCaret.left,
        y: info.rcCaret.bottom,
    };
    (unsafe { windows_sys::Win32::Graphics::Gdi::ClientToScreen(info.hwndCaret, &mut p) } != 0)
        .then_some((p.x, p.y))
}
#[derive(Clone, Copy, Default)]
pub struct Target {
    pub window: isize,
    pub pid: u32,
    thread: u32,
    focus: isize,
    pub revision: u32,
    // Only the dashboard control that was active at Stop may hand focus back.
    return_from: Option<isize>,
}
fn window_class(window: HWND) -> String {
    if window.is_null() {
        return String::new();
    }
    let mut name = [0u16; 96];
    let n = unsafe { GetClassNameW(window, name.as_mut_ptr(), name.len() as i32) };
    String::from_utf16_lossy(&name[..n.max(0) as usize]).to_ascii_lowercase()
}
fn transient(class: &str) -> bool {
    matches!(
        class,
        "shell_traywnd"
            | "shell_secondarytraywnd"
            | "notifyiconoverflowwindow"
            | "toplevelwindowforoverflowxamlisland"
            | "tasklistthumbnailwnd"
            | "#32768"
            | "multitaskingviewframe"
            | "tooltips_class32"
            | "progman"
            | "workerw"
    )
}
fn console_root(class: &str) -> bool {
    matches!(
        class,
        "cascadia_hosting_window_class" | "consolewindowclass"
    )
}
impl Target {
    pub fn capture() -> Self {
        unsafe {
            let window = GetForegroundWindow();
            let mut pid = 0;
            let thread = GetWindowThreadProcessId(window, &mut pid);
            let valid_focus = |i: &GUITHREADINFO| {
                !i.hwndFocus.is_null()
                    && (i.hwndActive == window
                        || i.hwndFocus == window
                        || IsChild(window, i.hwndFocus) != 0)
            };
            let focus = gui(thread)
                .filter(valid_focus)
                .or_else(|| gui(0).filter(valid_focus))
                .map_or_else(
                    || {
                        if console_root(&window_class(window)) {
                            window as isize
                        } else {
                            0
                        }
                    },
                    |i| i.hwndFocus as isize,
                );
            Self {
                window: window as isize,
                pid,
                thread,
                focus,
                revision: sequence(),
                return_from: None,
            }
        }
    }
    /// Keep a native destination in memory only for this recording. No window
    /// title, document text or keystrokes are collected.
    pub fn follow(&mut self, current: Self, owner: isize) {
        if current.window != 0
            && current.window != owner
            && current.focus != 0
            && current.pid != 0
            && current.pid != std::process::id()
            && (current.window == self.window || !transient(&window_class(current.window as HWND)))
        {
            *self = current;
        }
    }
    /// Prefer the field at Stop, including when the speaker switched editors.
    /// When stopping from Talkty, use the most recent external field. Recover
    /// a transiently missing focus only in the same process, thread and window.
    pub fn at_stop(last: Self, stop: Self, owner: isize) -> Self {
        let dashboard = stop.window == owner;
        let same_window =
            stop.window == last.window && stop.pid == last.pid && stop.thread == last.thread;
        if last.window != 0
            && last.window != owner
            && last.focus != 0
            && (dashboard || stop.window == 0 || same_window && stop.focus == 0)
        {
            return Self {
                revision: stop.revision,
                return_from: dashboard.then_some(stop.focus),
                ..last
            };
        }
        stop
    }
    fn can_return_from(&self, current: Self, owner: isize) -> bool {
        current.window == owner
            && self.return_from == Some(current.focus)
            && self.window != 0
            && self.window != owner
            && self.focus != 0
    }
    fn may_settle(&self, current: Self) -> bool {
        current.window == 0
            || (current.window == self.window
                && current.pid == self.pid
                && current.thread == self.thread
                && (current.focus == 0 || current.focus == self.focus))
    }
    fn focus_for_delivery(&self, owner: isize, cancel: &AtomicBool) -> bool {
        if self.ready() {
            return true;
        }
        let current = Self::capture();
        let returning = self.can_return_from(current, owner);
        if returning {
            // Never activate an unrelated editor or a recycled handle. Only
            // restore focus from our own dashboard, not another application.
            unsafe {
                let hwnd = self.window as HWND;
                let mut pid = 0;
                let thread = GetWindowThreadProcessId(hwnd, &mut pid);
                if pid != self.pid
                    || thread != self.thread
                    || IsWindowVisible(hwnd) == 0
                    || IsIconic(hwnd) != 0
                    || (self.focus != self.window && IsChild(hwnd, self.focus as HWND) == 0)
                {
                    return false;
                }
                if cancel.load(Ordering::Acquire)
                    || !self.can_return_from(Self::capture(), owner)
                    || SetForegroundWindow(hwnd) == 0
                {
                    return false;
                }
            }
        } else if !self.may_settle(current) {
            return false;
        }
        // GetForegroundWindow and hwndFocus can briefly be NULL between
        // activations. A real different field vetoes any pending delivery.
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_millis(260) {
            if cancel.load(Ordering::Acquire) {
                return false;
            }
            let actual = Self::capture();
            if !(self.may_settle(actual) || returning && self.can_return_from(actual, owner)) {
                return false;
            }
            if self.ready() && (!returning || start.elapsed() >= Duration::from_millis(24)) {
                return true;
            }
            thread::sleep(Duration::from_millis(8));
        }
        self.ready()
    }
    fn matches(&self, new: Self) -> bool {
        self.window != 0
            && self.window == new.window
            && self.pid == new.pid
            && self.thread == new.thread
            && self.focus != 0
            && self.focus == new.focus
    }
    fn ready(&self) -> bool {
        self.matches(Self::capture()) && gui(self.thread).is_some_and(|i| i.hwndMenuOwner.is_null())
    }
}
fn elevated(pid: u32) -> bool {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return true;
        }
        let mut token = null_mut();
        let ok = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        CloseHandle(process);
        if ok == 0 {
            return true;
        }
        let mut info = TOKEN_ELEVATION::default();
        let mut n = 0;
        let success = GetTokenInformation(
            token,
            TokenElevation,
            (&mut info as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut n,
        );
        CloseHandle(token);
        success == 0 || info.TokenIsElevated != 0
    }
}
fn keys() -> [INPUT; 4] {
    [
        (VK_CONTROL, 0),
        (b'V' as u16, 0),
        (b'V' as u16, KEYEVENTF_KEYUP),
        (VK_CONTROL, KEYEVENTF_KEYUP),
    ]
    .map(|(key, flags)| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: unsafe { MapVirtualKeyW(key as u32, MAPVK_VK_TO_VSC) as u16 },
                dwFlags: flags,
                ..Default::default()
            },
        },
    })
}
/// Manual clipboard mode only. Remember the revision while holding the clipboard
/// so a user copy between the segment and final results cannot be overwritten.
pub fn first_segment(owner: isize, target: Target, text: &str) -> Result<u32> {
    let c = Clip::open(owner)?;
    ensure!(sequence() == target.revision, "Clipboard changed");
    c.put(text)?;
    publish(c, owner, text).ok_or_else(|| anyhow::anyhow!("Clipboard changed"))
}
/// A non-sensitive delivery outcome. No clipboard payload, app name or
/// window title is recorded. "Shortcut" means Windows accepted the input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Delivery {
    Copied,
    Keyboard,
    Native,
    Busy,
    ClipboardChanged,
    Protected,
    Modifiers,
    FocusChanged,
    NotEditable,
    Unconfirmed,
    InputBlocked,
    NoTarget,
    Cancelled,
}
impl Delivery {
    pub fn success(self) -> bool {
        matches!(self, Self::Copied | Self::Keyboard | Self::Native)
    }
    pub fn message(self) -> &'static str {
        match self {
            Self::Copied => "Copied",
            Self::Keyboard => "Paste shortcut sent",
            Self::Native => "Pasted",
            Self::Busy => "Clipboard busy. Copy from History.",
            Self::ClipboardChanged => "Clipboard changed. Copy from History.",
            Self::Protected => "Protected app. Use Ctrl+V.",
            Self::Modifiers => "Shortcut still down. Use Ctrl+V.",
            Self::FocusChanged => "Focus changed. Use Ctrl+V.",
            Self::NotEditable => "Read-only field. Use Ctrl+V.",
            Self::Unconfirmed => "Check paste before using Ctrl+V.",
            Self::InputBlocked => "Paste shortcut blocked. Use Ctrl+V.",
            Self::Cancelled => "Paste cancelled",
            Self::NoTarget => "No editor. Use Ctrl+V.",
        }
    }
}
fn modifiers_held() -> bool {
    [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
        .into_iter()
        .any(down)
}
/// Windows can synthesize legacy text formats on CloseClipboard, which
/// advances the sequence even though the same writer still owns identical
/// Unicode text. A post-close counter alone cannot prove outside interference.
fn publish(clip: Clip, owner: isize, text: &str) -> Option<u32> {
    let writing = sequence();
    drop(clip);
    let published = sequence();
    if !owned(owner, published) {
        return None;
    }
    if writing != published {
        let check = Clip::for_delivery(owner).ok()?;
        if !owned(owner, published) || check.read()?.as_str() != text {
            return None;
        }
        drop(check);
    }
    owned(owner, published).then_some(published)
}
fn owned(owner: isize, revision: u32) -> bool {
    sequence() == revision && unsafe { GetClipboardOwner() } == owner as HWND
}
#[derive(PartialEq, Eq, Debug)]
enum Route {
    Edit,
    Keyboard,
    Blocked,
}
fn route(focus: HWND) -> Route {
    unsafe {
        let mut class = [0u16; 96];
        let count = GetClassNameW(focus, class.as_mut_ptr(), class.len() as i32);
        if count <= 0 || IsWindowEnabled(focus) == 0 {
            return Route::Blocked;
        }
        let name = String::from_utf16_lossy(&class[..count as usize]).to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "edit" | "richedit" | "richedit20a" | "richedit20w" | "richedit50w"
        ) {
            if GetWindowLongPtrW(focus, GWL_STYLE) as i32 & (ES_READONLY | ES_PASSWORD) != 0 {
                Route::Blocked
            } else {
                Route::Edit
            }
        } else if matches!(
            name.as_str(),
            "button"
                | "static"
                | "systreeview32"
                | "syslistview32"
                | "shell_traywnd"
                | "shell_secondarytraywnd"
                | "progman"
        ) {
            Route::Blocked
        } else {
            Route::Keyboard
        }
    }
}
fn paste_to_edit(control: HWND) -> Delivery {
    // A standard Windows editor can handle a synchronous paste at the
    // actual caret, without a system-wide shortcut going to another app.
    let ok = unsafe {
        SendMessageTimeoutW(
            control,
            WM_PASTE,
            0,
            0,
            SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
            300,
            std::ptr::null_mut(),
        )
    };
    // Timeout is ambiguous. A second attempt could duplicate the text.
    if ok == 0 {
        Delivery::Unconfirmed
    } else {
        Delivery::Native
    }
}
/// Only for the synthetic smoke test. Never sends a global key or targets a
/// visible control, another thread's window, or somebody else's clipboard.
#[doc(hidden)]
pub fn verify_hidden_paste(control: isize, revision: u32) -> Result<()> {
    let field = control as HWND;
    ensure!(
        unsafe {
            GetWindowThreadProcessId(field, null_mut()) == GetCurrentThreadId()
                && IsWindowVisible(field) == 0
        } && owned(control, revision)
            && route(field) == Route::Edit,
        "Hidden field ownership changed"
    );
    ensure!(
        paste_to_edit(field) == Delivery::Native,
        "Native edit paste failed"
    );
    Ok(())
}
fn send_to_field(target: Target, owner: isize, revision: u32, cancel: &AtomicBool) -> Delivery {
    let path = route(target.focus as HWND);
    if !owned(owner, revision) {
        return Delivery::ClipboardChanged;
    }
    if !target.ready() {
        return Delivery::FocusChanged;
    }
    match path {
        Route::Blocked => Delivery::NotEditable,
        _ if cancel.load(Ordering::Acquire) => Delivery::Cancelled,
        Route::Edit => paste_to_edit(target.focus as HWND),
        Route::Keyboard => {
            let inputs = keys();
            if modifiers_held() {
                return Delivery::Modifiers;
            }
            if !target.ready() {
                return Delivery::FocusChanged;
            }
            if !owned(owner, revision) {
                return Delivery::ClipboardChanged;
            }
            if cancel.load(Ordering::Acquire) {
                return Delivery::Cancelled;
            }
            let n = unsafe { SendInput(4, inputs.as_ptr(), size_of::<INPUT>() as i32) };
            if n > 0 && n < 4 {
                // Release only keys which were actually pressed. Never repeat V.
                let start = if n == 2 { 2 } else { 3 };
                unsafe {
                    SendInput(
                        (4 - start) as u32,
                        inputs[start..].as_ptr(),
                        size_of::<INPUT>() as i32,
                    );
                }
            }
            match n {
                4 => Delivery::Keyboard,
                2 | 3 => Delivery::Unconfirmed,
                _ => Delivery::InputBlocked,
            }
        }
    }
}

// A delayed restoration can race a very short following take. Accept only the
// exact transition our own restore performed, never someone else's later copy.
static RESTORED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn acceptable(expected: u32, actual: u32, restoration: u64, own: bool) -> bool {
    expected == actual
        || own && restoration != 0 && restoration == ((expected as u64) << 32 | actual as u64)
}
pub fn dispatch(owner: isize, target: Target, text: &str, paste: bool, restore: bool) -> Delivery {
    dispatch_until(owner, target, text, paste, restore, &AtomicBool::new(false))
}
fn preflight(owner: isize, target: Target, cancel: &AtomicBool) -> Option<Delivery> {
    if owner == target.window
        || target.pid == std::process::id()
        || target.window == 0
        || target.pid == 0
        || target.focus == 0
        || transient(&window_class(target.window as HWND))
    {
        return Some(Delivery::NoTarget);
    }
    if elevated(target.pid) {
        return Some(Delivery::Protected);
    }
    let start = std::time::Instant::now();
    while modifiers_held() && start.elapsed() < Duration::from_millis(850) {
        if cancel.load(Ordering::Acquire) {
            return Some(Delivery::Cancelled);
        }
        thread::sleep(Duration::from_millis(8));
    }
    if modifiers_held() {
        Some(Delivery::Modifiers)
    } else if !target.focus_for_delivery(owner, cancel) {
        Some(Delivery::FocusChanged)
    } else {
        None
    }
}
pub fn dispatch_until(
    owner: isize,
    target: Target,
    text: &str,
    paste: bool,
    restore: bool,
    cancel: &AtomicBool,
) -> Delivery {
    let current = || {
        acceptable(
            target.revision,
            sequence(),
            RESTORED.load(Ordering::Acquire),
            unsafe { GetClipboardOwner() } == owner as HWND,
        )
    };
    if cancel.load(Ordering::Acquire) {
        return Delivery::Cancelled;
    }
    if !current() {
        return Delivery::ClipboardChanged;
    }
    // Do not put anything on the clipboard while waiting for Alt, a menu,
    // or a focus handoff. A newer user copy always wins.
    let manual = if paste {
        preflight(owner, target, cancel)
    } else {
        None
    };
    if cancel.load(Ordering::Acquire) {
        return Delivery::Cancelled;
    }
    let Ok(clip) = Clip::for_delivery(owner) else {
        return Delivery::Busy;
    };
    if !current() {
        return Delivery::ClipboardChanged;
    }
    let previous = if paste && restore { clip.read() } else { None };
    if cancel.load(Ordering::Acquire) {
        return Delivery::Cancelled;
    }
    if clip.write(text, paste).is_err() {
        return Delivery::Busy;
    }
    let Some(revision) = publish(clip, owner, text) else {
        return Delivery::ClipboardChanged;
    };
    if !paste {
        return Delivery::Copied;
    }
    let outcome = manual.unwrap_or_else(|| send_to_field(target, owner, revision, cancel));
    if !outcome.success() && !owned(owner, revision) {
        return Delivery::ClipboardChanged;
    }
    if outcome.success()
        && let Some(old) = previous
    {
        thread::spawn(move || {
            // Terminal applications may read the clipboard asynchronously.
            if outcome == Delivery::Keyboard {
                thread::sleep(Duration::from_millis(850));
            }
            if owned(owner, revision)
                && let Ok(c) = Clip::for_delivery(owner)
                && owned(owner, revision)
                && c.put(&old).is_ok()
                && let Some(restored) = publish(c, owner, &old)
            {
                RESTORED.store(
                    ((revision as u64) << 32) | restored as u64,
                    std::sync::atomic::Ordering::Release,
                );
            }
        });
    }
    outcome
}
pub fn deliver(
    owner: isize,
    target: Target,
    text: &str,
    paste: bool,
    restore: bool,
) -> Result<&'static str> {
    let outcome = dispatch(owner, target, text, paste, restore);
    ensure!(outcome.success(), "{}", outcome.message());
    Ok(outcome.message())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_proven_restore_can_follow_a_revision_change() {
        let own = (21u64 << 32) | 24;
        assert!(acceptable(21, 21, 0, false));
        assert!(acceptable(21, 24, own, true));
        assert!(!acceptable(21, 24, own, false));
        assert!(!acceptable(21, 25, own, true));
        assert!(!acceptable(20, 24, own, true));
    }
    #[test]
    fn cancelled_delivery_stops_before_touching_clipboard() {
        assert_eq!(
            dispatch_until(
                0,
                Target::default(),
                "synthetic",
                true,
                true,
                &AtomicBool::new(true)
            ),
            Delivery::Cancelled
        );
        for class in [
            "shell_traywnd",
            "notifyiconoverflowwindow",
            "#32768",
            "shell_secondarytraywnd",
        ] {
            assert!(transient(class));
        }
        assert!(!transient("chrome_widgetwin_1"));
        assert!(!console_root("chrome_widgetwin_1"));
        assert!(console_root("cascadia_hosting_window_class"));
    }
    #[test]
    fn transient_focus_is_not_a_new_destination() {
        let target = Target {
            window: 77,
            pid: 8,
            thread: 12,
            focus: 32,
            ..Default::default()
        };
        assert!(target.may_settle(Target::default()));
        assert!(target.may_settle(Target { focus: 0, ..target }));
        assert!(!target.may_settle(Target {
            window: 79,
            ..target
        }));
        assert!(!target.may_settle(Target {
            focus: 33,
            ..target
        }));
        assert!(!target.may_settle(Target { pid: 42, ..target }));
        assert!(target.matches(Target::at_stop(target, Target::default(), 97)));
        assert!(!target.matches(Target::default()));
    }
    #[test]
    fn safe_shortcuts() {
        assert_eq!(shortcut("Alt+Q").unwrap().1, 81);
        for bad in ["Q", "Ctrl", "Ctrl+Ctrl+T", "Alt+X+Z", "F31", ""] {
            assert!(shortcut(bad).is_err())
        }
    }
    #[test]
    fn focus_change_protects_paste() {
        let t = Target {
            pid: 42,
            window: 1,
            thread: 2,
            focus: 3,
            revision: 0,
            return_from: None,
        };
        assert!(t.matches(t));
        let own = Target {
            window: 77,
            revision: 21,
            ..t
        };
        let switched = Target {
            window: 3,
            focus: 55,
            ..t
        };
        assert_eq!(Target::at_stop(t, own, 77).window, t.window);
        assert_eq!(Target::at_stop(t, own, 77).revision, 21);
        assert_eq!(Target::at_stop(t, switched, 77).focus, 55);
        assert_eq!(Target::at_stop(own, t, 77).window, t.window);
        assert!(!t.matches(Target { focus: 4, ..t }));
        assert!(!t.matches(Target { pid: 55, ..t }))
    }

    #[test]
    fn returning_from_dashboard_requires_a_matching_stop() {
        let original = Target {
            window: 10,
            pid: 111,
            thread: 1,
            focus: 4,
            ..Default::default()
        };
        let next = Target {
            window: 11,
            pid: 222,
            thread: 2,
            focus: 6,
            ..Default::default()
        };
        let dashboard = Target {
            window: 99,
            pid: std::process::id(),
            focus: 9,
            revision: 12,
            ..Default::default()
        };
        let mut last = original;
        last.follow(next, 99);
        last.follow(dashboard, 99);
        let destination = Target::at_stop(last, dashboard, 99);
        assert!(destination.matches(next));
        assert_eq!(destination.revision, 12);
        assert!(destination.can_return_from(dashboard, 99));
        assert!(!destination.can_return_from(
            Target {
                focus: 10,
                ..dashboard
            },
            99
        ));
        assert!(!destination.can_return_from(original, 99));
        // Opening Talkty *after* stopping elsewhere must not steal focus.
        assert!(!Target::at_stop(original, next, 99).can_return_from(dashboard, 99));
        assert!(Target::at_stop(next, Target { focus: 0, ..next }, 99).matches(next));
        assert!(
            !Target::at_stop(
                next,
                Target {
                    focus: 0,
                    ..original
                },
                99
            )
            .matches(next)
        );
    }
}
