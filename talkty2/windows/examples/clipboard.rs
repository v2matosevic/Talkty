//! Windows smoke test. Default to a distinct noninteractive window station.
//! Shared modes require an empty clipboard, use only a synthetic baseline and
//! clean up only the test-owned clipboard, including on early errors.
//! --real-shortcut requires separate approval. It targets only its temporary
//! child process and uses the same plain-text backup and focus guards.
use anyhow::{Result, ensure};
use std::ptr::{null, null_mut};
use talkty::desktop::{self, wide};
use windows_sys::Win32::System::{DataExchange::*, Memory::*};
use windows_sys::Win32::{
    System::{StationsAndDesktops::*, Threading::GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::UnregisterHotKey, WindowsAndMessaging::*},
};
use zeroize::Zeroizing;
// A shared-desktop probe now only runs on an empty clipboard. Under the
// clipboard lock it installs its own synthetic baseline. This independent
// rollback guard is armed before the production delivery path runs.
const BASELINE: &str = "Talkty clipboard verification · synthetic baseline";
struct ScratchClipboard(isize);
fn write_fixture(text: &str) -> Result<()> {
    let source = wide(text);
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, source.len() * 2);
        ensure!(!h.is_null(), "Clipboard test allocation failed");
        let p = GlobalLock(h).cast::<u16>();
        if p.is_null() {
            windows_sys::Win32::Foundation::GlobalFree(h);
            anyhow::bail!("Clipboard test lock failed")
        }
        std::ptr::copy_nonoverlapping(source.as_ptr(), p, source.len());
        GlobalUnlock(h);
        if EmptyClipboard() == 0 || SetClipboardData(13, h).is_null() {
            windows_sys::Win32::Foundation::GlobalFree(h);
            anyhow::bail!("Clipboard fixture failed")
        }
    }
    Ok(())
}
impl ScratchClipboard {
    fn begin(owner: isize) -> Result<Self> {
        unsafe {
            ensure!(OpenClipboard(owner as _) != 0, "Clipboard busy");
            let result = if CountClipboardFormats() == 0 {
                write_fixture(BASELINE)
            } else {
                Err(anyhow::anyhow!("Clipboard not empty. No changes made."))
            };
            CloseClipboard();
            result?;
        }
        Ok(Self(owner))
    }
    fn finish(&mut self) -> Result<()> {
        if self.0 == 0 {
            return Ok(());
        }
        unsafe {
            if GetClipboardOwner() != self.0 as _ {
                self.0 = 0;
                return Ok(());
            }
            ensure!(OpenClipboard(self.0 as _) != 0, "Clipboard busy at cleanup");
            let ok = GetClipboardOwner() != self.0 as _
                || (EmptyClipboard() != 0 && CountClipboardFormats() == 0);
            CloseClipboard();
            ensure!(ok, "Could not clear the test's own clipboard");
            self.0 = 0;
        }
        Ok(())
    }
}
impl Drop for ScratchClipboard {
    fn drop(&mut self) {
        if let Err(err) = self.finish() {
            eprintln!("Synthetic fixture cleanup failed: {err}");
        }
    }
}

struct Backup {
    owner: isize,
    revision: u32,
    text: Option<Zeroizing<String>>,
}
impl Backup {
    fn snapshot(owner: isize) -> Result<Self> {
        unsafe {
            ensure!(OpenClipboard(owner as _) != 0, "Clipboard busy");
            let snapshot = (|| -> Result<_> {
                ensure!(
                    GetClipboardOwner() == owner as _,
                    "Another copy took ownership. No changes."
                );
                let mut format = EnumClipboardFormats(0);
                let empty = CountClipboardFormats() == 0;
                ensure!(empty || format != 0, "Cannot inspect available formats");
                while format != 0 {
                    ensure!(
                        matches!(format, 1 | 7 | 13 | 16),
                        "Clipboard contains more than plain text. Skipping write."
                    );
                    format = EnumClipboardFormats(format);
                }
                let text = if empty {
                    None
                } else {
                    let h = GetClipboardData(13);
                    ensure!(!h.is_null(), "Clipboard has no Unicode text");
                    let len = GlobalSize(h) / 2;
                    ensure!(len > 0 && len < 4 * 1024 * 1024, "Unexpected text size");
                    let p = GlobalLock(h).cast::<u16>();
                    ensure!(!p.is_null(), "Clipboard unavailable");
                    let data = std::slice::from_raw_parts(p, len);
                    let text = String::from_utf16(
                        &data[..data.iter().position(|&x| x == 0).unwrap_or(len)],
                    );
                    GlobalUnlock(h);
                    Some(Zeroizing::new(text?))
                };
                Ok(Self {
                    owner,
                    revision: desktop::sequence(),
                    text,
                })
            })();
            CloseClipboard();
            snapshot
        }
    }
    fn restore(&self) -> Result<()> {
        unsafe {
            if GetClipboardOwner() != self.owner as _ {
                return Ok(());
            }
            ensure!(
                OpenClipboard(self.owner as _) != 0,
                "Clipboard busy on fixture restoration"
            );
            let result =
                if GetClipboardOwner() != self.owner as _ || desktop::sequence() != self.revision {
                    Ok(())
                } else if let Some(text) = &self.text {
                    write_fixture(text)
                } else if EmptyClipboard() != 0 {
                    Ok(())
                } else {
                    Err(anyhow::anyhow!("Cannot restore empty fixture"))
                };
            CloseClipboard();
            result
        }
    }
}
fn check_hotkey() -> Result<()> {
    unsafe {
        let edit = CreateWindowExW(
            0,
            wide("EDIT").as_ptr(),
            null(),
            WS_POPUP | ES_AUTOHSCROLL as u32,
            0,
            0,
            320,
            40,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        ensure!(!edit.is_null(), "Create isolated test control");
        desktop::register(edit as isize, 11, "Ctrl+Alt+Q")?;
        ensure!(UnregisterHotKey(edit, 11) != 0, "Release test shortcut");
        DestroyWindow(edit);
        Ok(())
    }
}
fn check() -> Result<()> {
    unsafe {
        let edit = CreateWindowExW(
            0,
            wide("EDIT").as_ptr(),
            null(),
            WS_POPUP | ES_AUTOHSCROLL as u32,
            0,
            0,
            320,
            40,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        ensure!(!edit.is_null(), "Create isolated test control");
        let mut scratch = ScratchClipboard::begin(edit as isize)?;
        let mut old = Backup::snapshot(edit as isize)?;
        ensure!(
            old.text.as_ref().is_some_and(|t| t.as_str() == BASELINE),
            "No synthetic baseline"
        );
        let mut target = desktop::Target::default();
        target.revision = old.revision;
        let value = "Dobar dan, Šibenik. Use TypeScript.";
        let result = (|| -> Result<()> {
            let committed = desktop::deliver(edit as isize, target, value, false, false);
            old.revision = desktop::sequence();
            committed?;
            ensure!(GetClipboardOwner() == edit, "Clipboard changed");
            SendMessageW(edit, WM_PASTE, 0, 0);
            let mut text = [0u16; 300];
            let n = GetWindowTextW(edit, text.as_mut_ptr(), 300);
            ensure!(
                String::from_utf16_lossy(&text[..n as usize]) == value,
                "Paste into EDIT failed"
            );
            // A nonempty field catches the difference between insertion at the
            // caret and blindly appending or replacing the whole document.
            for (seed, end) in [("A[]Z", 2), ("A[old]Z", 5)] {
                ensure!(SetWindowTextW(edit, wide(seed).as_ptr()) != 0, "Seed EDIT");
                SendMessageW(edit, windows_sys::Win32::UI::Controls::EM_SETSEL, 2, end);
                ensure!(
                    desktop::sequence() == old.revision && GetClipboardOwner() == edit,
                    "Clipboard changed during test"
                );
                desktop::verify_hidden_paste(edit as isize, old.revision)?;
                let n = GetWindowTextW(edit, text.as_mut_ptr(), 300);
                ensure!(
                    String::from_utf16_lossy(&text[..n as usize]) == format!("A[{value}]Z"),
                    "Paste did not respect the caret or selection"
                );
            }
            ensure!(
                desktop::deliver(edit as isize, target, "changed", false, false).is_err(),
                "Guard did not reject stale clipboard"
            );
            Ok(())
        })();
        old.restore()?;
        if GetClipboardOwner() == edit || CountClipboardFormats() == 0 {
            let after = Backup::snapshot(edit as isize)?;
            ensure!(
                old.text.as_deref() == after.text.as_deref(),
                "Clipboard restoration could not be verified"
            );
            println!("Synthetic baseline restored and verified.");
        } else {
            println!("New clipboard owner. Its contents were preserved.");
        }
        scratch.finish()?;
        DestroyWindow(edit);
        result?;
        println!(
            "Hotkey, Unicode, direct paste, caret insertion, selection and stale revision guard passed."
        );
        Ok(())
    }
}
// Separate executable instance so the normal self-paste guard remains intact.
// No arbitrary strings, window handles, or external app names are accepted.
const SYNTHETIC: &str = "Šibenik and TypeScript";
fn keyboard_window() -> Result<()> {
    use std::io::Write;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus, VK_CONTROL};
    unsafe {
        let module = GetModuleHandleW(null());
        let class = wide("Talkty.Temporary.PasteProbe");
        let wc = WNDCLASSW {
            hInstance: module,
            lpfnWndProc: Some(DefWindowProcW),
            lpszClassName: class.as_ptr(),
            hbrBackground: windows_sys::Win32::Graphics::Gdi::GetSysColorBrush(
                windows_sys::Win32::Graphics::Gdi::COLOR_WINDOW,
            ),
            ..Default::default()
        };
        ensure!(RegisterClassW(&wc) != 0, "Probe class");
        let root = CreateWindowExW(
            WS_EX_APPWINDOW,
            class.as_ptr(),
            wide("Talkty · Ctrl+V test").as_ptr(),
            WS_POPUP | WS_CAPTION | WS_CLIPCHILDREN,
            (GetSystemMetrics(SM_CXSCREEN) - 374) / 2,
            (GetSystemMetrics(SM_CYSCREEN) - 90) / 2,
            374,
            90,
            null_mut(),
            null_mut(),
            module,
            null(),
        );
        ensure!(!root.is_null(), "Probe window");
        let edit = CreateWindowExW(
            0,
            wide("EDIT").as_ptr(),
            wide("A[]Z").as_ptr(),
            WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL as u32,
            16,
            16,
            332,
            30,
            root,
            null_mut(),
            module,
            null(),
        );
        ensure!(!edit.is_null(), "Probe field");
        SendMessageW(edit, windows_sys::Win32::UI::Controls::EM_SETSEL, 2, 2);
        // Model a custom editor that consumes Ctrl+V and pastes at its caret.
        ShowWindow(root, SW_SHOW);
        SetForegroundWindow(root);
        SetFocus(root);
        ensure!(SetTimer(root, 1, 2500, None) != 0, "No probe timeout");
        // Activation can complete asynchronously. Signal ready only from
        // the running native message loop, after it actually has focus.
        PostMessageW(root, WM_APP + 1, 0, 0);
        let mut ready = false;
        let mut count = 0;
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if (msg.hwnd == root && msg.message == WM_TIMER && msg.wParam == 1)
                || (msg.hwnd == root && msg.message == WM_CLOSE)
                || (ready && GetForegroundWindow() != root)
            {
                break;
            }
            if !ready
                && GetForegroundWindow() == root
                && windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus() == root
            {
                ready = true;
                println!("{}", root as isize);
                std::io::stdout().flush()?;
            }
            if msg.hwnd == root
                && msg.message == WM_KEYDOWN
                && msg.wParam == b'V' as usize
                && GetKeyState(VK_CONTROL as i32) < 0
            {
                count += 1;
                SendMessageW(edit, WM_PASTE, 0, 0);
            }
            if msg.hwnd == root
                && msg.message == WM_KEYUP
                && msg.wParam == VK_CONTROL as usize
                && count > 0
            {
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let mut data = [0u16; 128];
        let n = GetWindowTextW(edit, data.as_mut_ptr(), data.len() as i32);
        let ok = count == 1
            && String::from_utf16_lossy(&data[..n as usize]) == format!("A[{SYNTHETIC}]Z");
        DestroyWindow(root);
        ensure!(ready, "Foreground unavailable, no input attempted");
        ensure!(ok, "Probe did not receive exactly one complete insertion");
    }
    Ok(())
}
fn real_shortcut() -> Result<()> {
    use std::io::{BufRead, BufReader};
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    unsafe {
        let owner = CreateWindowExW(
            0,
            wide("EDIT").as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            16,
            16,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        ensure!(!owner.is_null(), "Clipboard test window failed");
        let mut scratch = ScratchClipboard::begin(owner as isize)?;
        let mut old = Backup::snapshot(owner as isize)?;
        ensure!(
            old.text.as_ref().is_some_and(|t| t.as_str() == BASELINE),
            "No synthetic baseline"
        );
        ensure!(
            ![VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
                .into_iter()
                .any(desktop::down),
            "Modifiers in use. Skipping test."
        );
        let mut probe = Command::new(std::env::current_exe()?)
            .arg("--controlled-window")
            .creation_flags(0x08000000)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        let pid = probe.id();
        let stdout = probe.stdout.take().unwrap();
        let sent = (|| -> Result<()> {
            let mut line = String::new();
            ensure!(
                BufReader::new(stdout).read_line(&mut line)? > 0,
                "No foreground handshake. No clipboard write or Ctrl+V."
            );
            let hwnd = line.trim().parse::<isize>()?;
            let target = desktop::Target::capture();
            ensure!(
                hwnd != 0
                    && target.pid == pid
                    && target.window == hwnd
                    && GetForegroundWindow() == hwnd as _
                    && target.revision == old.revision,
                "The controlled helper lost focus or clipboard changed. No input sent."
            );
            let outcome = desktop::dispatch(owner as isize, target, SYNTHETIC, true, false);
            if GetClipboardOwner() == owner {
                old.revision = desktop::sequence();
            }
            ensure!(
                outcome == desktop::Delivery::Keyboard,
                "Unexpected paste outcome {outcome:?}"
            );
            let private = RegisterClipboardFormatW(
                wide("ExcludeClipboardContentFromMonitorProcessing").as_ptr(),
            );
            ensure!(
                private != 0 && IsClipboardFormatAvailable(private) != 0,
                "Missing private clipboard marker"
            );
            Ok(())
        })();
        let result = probe.wait();
        let ours = GetClipboardOwner() == owner && desktop::sequence() == old.revision;
        if ours {
            old.restore()?;
            if GetClipboardOwner() == owner || CountClipboardFormats() == 0 {
                let after = Backup::snapshot(owner as isize)?;
                ensure!(
                    old.text.as_deref() == after.text.as_deref(),
                    "Restore mismatch"
                );
                println!("Synthetic baseline restored and verified.");
            } else {
                println!("New clipboard owner preserved.");
            }
        } else {
            println!("Did not replace a newer clipboard.");
        }
        scratch.finish()?;
        DestroyWindow(owner);
        sent?;
        ensure!(
            result?.success(),
            "Keyboard delivery not confirmed by helper"
        );
        println!(
            "Real Ctrl+V reached only the test window. Exactly one Unicode insertion at the caret."
        );
    }
    Ok(())
}

fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--controlled-window") {
        return keyboard_window();
    }
    if std::env::args().nth(1).as_deref() == Some("--real-shortcut") {
        return real_shortcut();
    }
    // Hotkey registration is a property of the interactive input desktop.
    // Test it there, without any clipboard operations. The helper exits
    // before this process attaches its clipboard worker to a private station.
    std::thread::spawn(check_hotkey)
        .join()
        .map_err(|_| anyhow::anyhow!("Hotkey thread failed"))??;
    if std::env::args().nth(1).as_deref() == Some("--shared-text") {
        return check();
    }

    unsafe {
        let name = wide(&format!("TalktyTest{}", uuid::Uuid::new_v4().simple()));
        let station = GetProcessWindowStation();
        let previous = GetThreadDesktop(GetCurrentThreadId());
        // Normal desktop accounts may create an unnamed station. Refuse
        // any route back to the interactive clipboard.
        let temp = CreateWindowStationW(null(), 0, 0x0000037f, null());
        ensure!(
            !temp.is_null(),
            "CreateWindowStation: {}",
            std::io::Error::last_os_error()
        );
        let mut flags = USEROBJECTFLAGS::default();
        ensure!(
            GetUserObjectInformationW(
                temp,
                UOI_FLAGS,
                (&mut flags as *mut USEROBJECTFLAGS).cast(),
                size_of::<USEROBJECTFLAGS>() as u32,
                null_mut()
            ) != 0
                && flags.dwFlags & WSF_VISIBLE as u32 == 0,
            "Not a private window station"
        );
        ensure!(
            !temp.is_null() && temp != station && SetProcessWindowStation(temp) != 0,
            "SetProcessWindowStation: {}",
            std::io::Error::last_os_error()
        );
        let isolated = temp as isize;
        let desk = CreateDesktopW(name.as_ptr(), null(), null(), 0, 0x000f01ff, null());
        let target = desk as isize;
        let test = if desk.is_null() || desk == previous {
            Err(anyhow::anyhow!(
                "No isolated desktop: {}",
                std::io::Error::last_os_error()
            ))
        } else {
            // The test thread can own windows or an IME after creating an
            // EDIT. Exit it on its private desktop, without moving the caller.
            std::thread::spawn(move || -> Result<()> {
                ensure!(
                    SetThreadDesktop(target as _) != 0,
                    "Private thread desktop failed: {}",
                    std::io::Error::last_os_error()
                );
                ensure!(
                    GetProcessWindowStation() as isize == isolated
                        && GetThreadDesktop(GetCurrentThreadId()) as isize == target,
                    "Unexpected window station"
                );
                check()
            })
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("Clipboard test thread panicked")))
        };
        ensure!(
            SetProcessWindowStation(station) != 0,
            "Restore test process"
        );
        ensure!(
            GetThreadDesktop(GetCurrentThreadId()) == previous
                && GetProcessWindowStation() == station,
            "Original caller desktop changed"
        );
        if !desk.is_null() && desk != previous {
            CloseDesktop(desk);
        }
        CloseWindowStation(temp);
        test?;
    }
    println!("Interactive hotkey and private window station clipboard checks passed.");
    Ok(())
}
