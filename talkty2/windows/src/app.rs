use crate::{
    native::{self, Edit},
    paint::*,
    view::*,
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    path::PathBuf,
    ptr::null_mut,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use talkty::{
    capture,
    desktop::{self, Target},
    downloads, integrations,
    pipeline::{Host, Input, Job, Mode, Outcome, Progress},
    protect,
    store::{self, Entry, Location, Retry},
};
use talkty_core::{Backend, Check, Model, Planning, Settings, take::Control};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{
        Input::KeyboardAndMouse::*,
        Shell::{NIM_ADD, NIM_DELETE},
        WindowsAndMessaging::*,
    },
};
use zeroize::Zeroizing;
type Callback = Box<dyn FnOnce(&mut App) + Send>;
#[derive(Clone)]
struct Sender {
    window: isize,
    channel: mpsc::Sender<Callback>,
}
impl Sender {
    fn send(&self, task: impl FnOnce(&mut App) + Send + 'static) {
        if self.channel.send(Box::new(task)).is_ok() {
            unsafe {
                PostMessageW(self.window as HWND, native::WAKE, 0, 0);
            }
        }
    }
    fn note(&self, t: String, warn: bool) {
        self.send(move |app| app.note(t, warn))
    }
}
struct Session {
    settings: Settings,
    control: Arc<Control>,
    mode: Mode,
    target: Target,
    hold: bool,
    started: Instant,
    checked_focus: Option<Instant>,
    preparing_at_start: bool,
    restore: Option<capture::playback::Restore>,
    last_frame: Option<Instant>,
    max_gap: Option<u64>,
    retry: Option<usize>,
    stopped: Option<Instant>,
}
struct App {
    verifying: bool,
    importing: bool,
    hud: Option<crate::hud::Hud>,
    playback: Option<capture::playback::Playback>,
    next_main_frame: Instant,
    hover_tracking: bool,
    delivery_cancel: Option<Arc<AtomicBool>>,
    hwnd: HWND,
    v: View,
    edits: Vec<Edit>,
    tx: Sender,
    rx: mpsc::Receiver<Callback>,
    session: Option<Session>,
    jobs: usize,
    transfer: Option<Arc<AtomicBool>>,
    tray: bool,
    keys: Vec<i32>,
    running: bool,
    saves: mpsc::Sender<Save>,
    pending: usize,
    last_use: Instant,
    sleeping: bool,
    warm_id: u64,
    retain_until: Option<Instant>,
}
enum Save {
    Settings(Box<Settings>),
    History(Vec<Entry>, Option<Retry>),
}
fn io_queue(dir: PathBuf, tx: Sender) -> mpsc::Sender<Save> {
    let (out, rx) = mpsc::channel::<Save>();
    thread::spawn(move || {
        for op in rx {
            let result = match op {
                Save::Settings(s) => {
                    store::save_settings(&dir, &s).context("Could not save settings")
                }
                Save::History(entries, item) => {
                    let saved = store::save_history(&dir, &entries);
                    match saved {
                        Ok(()) => {
                            if let Some(r) = item {
                                r.retire()
                                    .context("History saved but recovery is still on disk")
                            } else {
                                Ok(())
                            }
                        }
                        Err(e) => {
                            if let Some(item) = item {
                                tx.send(move |a| a.retain(item))
                            }
                            Err(e.context("History save failed. Check recovery."))
                        }
                    }
                }
            };
            tx.send(move |a| {
                a.pending = a.pending.saturating_sub(1);
                if let Err(e) = result {
                    a.note(e.to_string(), true)
                }
            });
        }
    });
    out
}
pub fn run(startup: bool, show: bool) -> Result<()> {
    let Some(_instance) = native::acquire(startup)? else {
        return Ok(());
    };
    let Some(hwnd) = native::create(false)? else {
        return Ok(());
    };
    let dir = store::root()?;
    let s =
        store::load_settings(&dir).context("Could not read settings. Your file was preserved.")?;
    let history =
        store::history(&dir).context("Cannot open encrypted history. Your file was preserved.")?;
    let retries = store::startup_retries(&dir)?;
    let runtime = std::env::current_exe()?
        .parent()
        .context("Application directory unavailable")?
        .to_owned();
    let mut v = View::new(Host::new(dir.clone(), runtime), s, history, retries);
    v.pending = integrations::outbox(&dir).len();
    v.login = native::login();
    let hud = crate::hud::Hud::open(hwnd)?;
    let mut app = App::new(hwnd, v, native::tray(hwnd, NIM_ADD));
    app.hud = Some(hud);
    app.prepare_playback();
    let first_run = !dir.join("settings.json").is_file()
        && app.v.history.is_empty()
        && !app.v.s.model.cloud()
        && !app.v.host.model_file(&app.v.s).exists();
    if first_run {
        app.v.runtime = "Set up".into();
    }
    app.navigate(if first_run {
        Page::Models(false)
    } else {
        Page::Home
    })?;
    if let Err(e) = app.keys() {
        app.note(e.to_string(), true)
    }
    if show || first_run || (!startup && !app.v.s.start_minimized) || !app.tray || app.v.warn {
        app.open_window()?
    }
    if !first_run {
        app.warm();
    }
    unsafe {
        SetTimer(hwnd, 2, 30000, None);
    }
    let mut msg = MSG::default();
    while app.running {
        let got = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
        if got < 0 {
            bail!("Window message error")
        }
        if got == 0 {
            break;
        }
        if msg.message != WM_KEYDOWN || !app.keyboard(msg.wParam as u16) {
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        while let Some(e) = native::next() {
            if let Err(err) = app.event(e) {
                app.note(err.to_string(), true)
            }
            if !app.running {
                break;
            }
        }
        // The taskbar and Alt+Tab need the new front buffer even when no
        // visible HWND has asked for a paint since capture began.
        if app.running && native::dirty() {
            app.paint_main()?;
        }
    }
    native::tray(hwnd, NIM_DELETE);
    app.unregister();
    drop(app.playback.take());
    app.edits.clear();
    drop(app.hud.take());
    unsafe {
        DestroyWindow(hwnd);
    }
    app.v.host.shutdown()
}
impl App {
    fn new(hwnd: HWND, v: View, tray: bool) -> Self {
        let (channel, rx) = mpsc::channel();
        let tx = Sender {
            window: hwnd as isize,
            channel,
        };
        let saves = io_queue(v.host.dir.clone(), tx.clone());
        Self {
            verifying: false,
            importing: false,
            hud: None,
            playback: None,
            next_main_frame: Instant::now(),
            hover_tracking: false,
            delivery_cancel: None,
            hwnd,
            v,
            tx,
            rx,
            edits: vec![],
            session: None,
            jobs: 0,
            transfer: None,
            tray,
            keys: vec![],
            running: true,
            saves,
            pending: 0,
            last_use: Instant::now(),
            sleeping: false,
            warm_id: 0,
            retain_until: None,
        }
    }
    fn paint_main(&mut self) -> Result<()> {
        native::paint(self.hwnd, |c| self.v.render(c))
    }
    fn open_window(&mut self) -> Result<()> {
        // Publish the current state before Windows restores the tray window.
        self.paint_main()?;
        if self.verifying {
            unsafe {
                ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        } else {
            native::show(self.hwnd);
        }
        if self.session.is_some() {
            unsafe {
                SetTimer(
                    self.hwnd,
                    1,
                    if self.hud.is_some() { 100 } else { 16 },
                    None,
                );
            }
        }
        Ok(())
    }
    fn event(&mut self, e: native::Event) -> Result<()> {
        let native::Event { window, msg, w, l } = e;
        let main = window == self.hwnd;
        match msg {
            WM_PAINT if main => self.paint_main()?,
            native::FRAME if main && native::dirty() => self.paint_main()?,
            WM_SETTINGCHANGE if main => {
                self.v.motion.preferences_changed();
                native::invalidate(self.hwnd);
            }
            WM_DPICHANGED => {
                if main {
                    native::round(window);
                    self.remember_words();
                    self.editors()?
                }
            }
            windows_sys::Win32::UI::Controls::WM_MOUSELEAVE if main => {
                self.hover_tracking = false;
                if self.v.hover.take().is_some() {
                    native::invalidate(window)
                }
            }
            WM_MOUSEMOVE if main => {
                if !self.hover_tracking {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: window,
                        dwHoverTime: 0,
                    };
                    self.hover_tracking = unsafe { TrackMouseEvent(&mut track) != 0 };
                }
                let hover = self.v.hit(native::point(window, l));
                if hover.is_some() {
                    unsafe {
                        SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                    }
                }
                if hover != self.v.hover {
                    self.v.hover = hover;
                    native::invalidate(window)
                }
            }
            WM_LBUTTONUP if main => {
                if let Some(act) = self.v.hit(native::point(window, l)) {
                    self.action(act)?
                }
            }
            WM_MOUSEWHEEL if main => {
                let down = ((w >> 16) as i16) < 0;
                if self.v.page == Page::Home {
                    self.v.scroll_history(if down { 1 } else { -1 });
                    self.v.focus = None;
                    self.v.hover = None;
                    native::invalidate(self.hwnd)
                } else if let Some(a) = self.v.buttons.iter().find_map(|&(_, a)| match a {
                    Act::Scroll(n) if (n > 0) == down => Some(a),
                    _ => None,
                }) {
                    self.action(a)?
                }
            }
            WM_COMMAND
                if matches!(self.v.page, Page::Lexicon(_))
                    && w >> 16 == EN_CHANGE as usize
                    && self.edits.iter().any(|e| e.h == l as HWND) =>
            {
                if let Page::Lexicon(tab) = self.v.page {
                    self.word_fields(tab);
                }
                self.v.offset = 0;
                self.v.focus = None;
                native::invalidate(window);
            }
            WM_COMMAND if self.v.page == Page::Home && w >> 16 == EN_CHANGE as usize => {
                if let Some(edit) = self.edits.first() {
                    self.v.query = edit.text();
                    self.v.selected =
                        (!self.v.query.is_empty() && !self.v.filtered().is_empty()).then_some(0);
                    self.v.offset = 0;
                    self.v.focus = None;
                    native::invalidate(window)
                }
            }
            WM_CLOSE if main => self.action(Act::Hide)?,
            WM_HOTKEY => match w {
                1 => self.toggle(false)?,
                2 if !self.v.active => self.toggle(true)?,
                4 => self.cancel(),
                5 if !self.v.active && self.v.s.paste_last && self.v.s.clipboard => {
                    self.repeat_last()
                }
                _ => {}
            },
            // The HUD posts a coalesced pulse. No WM_TIMER delivery is needed
            // to see changes even with a busy input queue.
            native::PULSE if main => {
                if let Some(hud) = &self.hud {
                    let (levels, error) = hud.read();
                    if self.v.recording {
                        self.v.levels = levels;
                    }
                    if let Some(e) = error {
                        self.note(e, true);
                    }
                }
                self.tick();
            }
            WM_TIMER if w == 1 => self.tick(),
            WM_TIMER if w == 3 => {
                if !self.v.motion.moving() {
                    unsafe {
                        KillTimer(self.hwnd, 3);
                    }
                }
                native::invalidate(self.hwnd);
            }
            WM_TIMER if w == 5 => {
                unsafe {
                    KillTimer(self.hwnd, 5);
                }
                native::invalidate(self.hwnd);
            }
            WM_TIMER if w == 6 => {
                if !self.v.loading {
                    unsafe {
                        KillTimer(self.hwnd, 6);
                    }
                } else if unsafe { IsWindowVisible(self.hwnd) != 0 && IsIconic(self.hwnd) == 0 } {
                    self.v.motion.frame();
                    self.v.update_spinner(self.hwnd);
                }
            }
            WM_TIMER if w == 7 => {
                unsafe {
                    KillTimer(self.hwnd, 7);
                }
                if let Some(until) = self.retain_until
                    && self.v.s.model.cloud()
                {
                    let left = until.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        self.retain_until = None;
                        self.v.host.release_retained();
                    } else {
                        // Windows may coalesce a timer slightly ahead of its deadline.
                        unsafe {
                            SetTimer(self.hwnd, 7, left.as_millis().max(1) as u32, None);
                        }
                    }
                }
            }
            WM_TIMER if w == 2 => {
                if !self.v.s.model.cloud()
                    && !self.v.active
                    && !self.sleeping
                    && self.v.s.unload
                    && self.v.runtime != "Set up"
                    && self.last_use.elapsed() >= Duration::from_secs(900)
                {
                    self.v.host.unload();
                    self.v.runtime = "Idle".into();
                    self.v.ready_ms = None;
                    self.v.loading = false;
                    native::invalidate(self.hwnd);
                    self.sleeping = true
                }
            }
            native::OPEN => self.open_window()?,
            native::TASKBAR if main => self.tray = native::tray(self.hwnd, NIM_ADD),
            native::TRAY => match l as u32 {
                WM_LBUTTONUP => self.open_window()?,
                WM_RBUTTONUP => {
                    let items = [
                        "Open Talkty",
                        "Start / stop recording",
                        "Models",
                        "Settings",
                        "Search history   Ctrl+F",
                        "Copy last transcript",
                        "Quit Talkty 2",
                    ]
                    .map(String::from);
                    if let Some(i) = native::menu(self.hwnd, &items, None) {
                        match i {
                            0 => self.open_window()?,
                            1 => self.toggle(false)?,
                            2 | 3 => {
                                self.open_window()?;
                                self.navigate(if i == 2 {
                                    Page::Models(self.v.s.model.cloud())
                                } else {
                                    Page::Settings
                                })?
                            }
                            4 => {
                                self.open_window()?;
                                self.find_history()?;
                            }
                            5 => {
                                self.action(Act::Copy(0, false))?;
                                if !self.v.active {
                                    self.settle("Copied last transcript", false);
                                }
                            }
                            6 => self.action(Act::Quit)?,
                            _ => {}
                        }
                    }
                }
                _ => {}
            },
            native::WAKE => {
                while let Ok(task) = self.rx.try_recv() {
                    task(self)
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn keyboard(&mut self, key: u16) -> bool {
        if let Page::Lexicon(tab) = self.v.page
            && let Some(i) = self
                .edits
                .iter()
                .position(|edit| edit.h == unsafe { GetFocus() })
        {
            if key == VK_RETURN {
                if tab == Book::Rules && i == 0 && self.edits[1].text().is_empty() {
                    self.focus_word(1)
                } else if let Err(e) = self.action(Act::SaveWord) {
                    self.note(e.to_string(), true)
                }
                return true;
            }
            if key == VK_ESCAPE && !self.v.active {
                if let Err(e) = self.action(Act::ClearWord) {
                    self.note(e.to_string(), true)
                }
                return true;
            }
        }
        if key == b'F' as u16 && desktop::down(VK_CONTROL) && !desktop::down(VK_MENU) {
            if let Err(e) = self.find_history() {
                self.note(e.to_string(), true)
            }
            return true;
        }
        if self.v.page == Page::Home
            && self
                .edits
                .first()
                .is_some_and(|e| unsafe { GetFocus() } == e.h)
        {
            if matches!(key, VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT) {
                let by = match key {
                    VK_UP => -1,
                    VK_DOWN => 1,
                    VK_PRIOR => -(HISTORY_ROWS as i32),
                    _ => HISTORY_ROWS as i32,
                };
                self.v.move_result(by);
                self.v.hover = None;
                native::invalidate(self.hwnd);
                return true;
            }
            if key == VK_RETURN {
                if let Some(i) = self
                    .v
                    .filtered()
                    .get(self.v.selected.unwrap_or(self.v.offset))
                    .copied()
                {
                    let action = if desktop::down(VK_CONTROL) {
                        Act::Go(Page::Detail(i))
                    } else {
                        Act::Copy(i, false)
                    };
                    if let Err(e) = self.action(action) {
                        self.note(e.to_string(), true)
                    }
                }
                return true;
            }
        }
        if key == VK_ESCAPE {
            if self.session.is_some() {
                self.cancel()
            } else if self.v.page != Page::Home {
                let _ = self.navigate(if self.v.tab() == 3 && self.v.page != Page::Settings {
                    Page::Settings
                } else {
                    Page::Home
                });
            } else if !self.v.query.is_empty() {
                let _ = self.action(Act::ClearQuery);
            } else if self.v.pins_only {
                let _ = self.action(Act::Pins);
            } else {
                self.v.focus = None;
                native::invalidate(self.hwnd)
            }
            return true;
        }
        if key == VK_TAB {
            let n = self.edits.len() + self.v.buttons.len();
            if n == 0 {
                return true;
            }
            let focus = unsafe { GetFocus() };
            let i = self
                .edits
                .iter()
                .position(|e| e.h == focus)
                .or(self.v.focus.map(|i| i + self.edits.len()));
            let next = if desktop::down(VK_SHIFT) {
                (i.unwrap_or(0) + n - 1) % n
            } else {
                i.map_or(0, |i| (i + 1) % n)
            };
            if next < self.edits.len() {
                unsafe {
                    SetFocus(self.edits[next].h);
                }
                self.v.focus = None
            } else {
                unsafe {
                    SetFocus(self.hwnd);
                }
                self.v.focus = Some(next - self.edits.len())
            }
            native::invalidate(self.hwnd);
            return true;
        }
        if (key == VK_RETURN || key == VK_SPACE)
            && unsafe { GetFocus() } == self.hwnd
            && let Some(i) = self.v.focus
            && let Some(&(_, a)) = self.v.buttons.get(i)
        {
            if let Err(e) = self.action(a) {
                self.note(e.to_string(), true)
            }
            return true;
        }
        false
    }
    fn find_history(&mut self) -> Result<()> {
        if self.v.page != Page::Home {
            self.navigate(Page::Home)?
        }
        self.v.focus = None;
        self.v.selected = (!self.v.filtered().is_empty()).then_some(self.v.offset);
        native::invalidate(self.hwnd);
        if let Some(edit) = self.edits.first() {
            unsafe {
                if !self.verifying {
                    SetFocus(edit.h);
                }
                SendMessageW(edit.h, windows_sys::Win32::UI::Controls::EM_SETSEL, 0, -1);
            }
        }
        Ok(())
    }
    fn remember_words(&mut self) {
        if self.v.page == Page::Words && self.edits.len() == 2 {
            let draft = [self.edits[0].text(), self.edits[1].text()];
            let original = self.v.fields();
            self.v.word_draft =
                (draft[0] != original[0].text || draft[1] != original[1].text).then_some(draft);
        }
    }
    fn editors(&mut self) -> Result<()> {
        self.edits.clear();
        for (i, mut f) in self.v.fields().into_iter().enumerate() {
            if self.v.page == Page::Words
                && let Some(draft) = &self.v.word_draft
            {
                f.text = draft[i].clone()
            }
            self.edits.push(Edit::create(self.hwnd, i, f)?)
        }
        Ok(())
    }
    fn refresh_models(&mut self) {
        let host = self.v.host.clone();
        let mut s = self.v.s.clone();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let installed = Model::ALL
                .iter()
                .copied()
                .filter(|m| !m.cloud())
                .filter(|&m| {
                    s.select(m);
                    host.model_file(&s).exists()
                })
                .collect();
            let cuda = host.root.join("cublas64_13.dll").is_file()
                || host.dir.join("cuda13/cublas64_13.dll").is_file();
            tx.send(move |a| {
                a.v.installed = installed;
                a.v.cuda = cuda;
                native::invalidate(a.hwnd)
            });
        });
    }
    fn navigate(&mut self, page: Page) -> Result<()> {
        self.remember_words();
        if let Page::Lexicon(tab) = self.v.page {
            self.word_fields(tab);
        }
        let selection = if matches!(self.v.page, Page::Detail(_)) && page == Page::Spell {
            self.edits
                .iter()
                .find(|e| unsafe { GetFocus() } == e.h)
                .and_then(Edit::selection)
                .or_else(|| self.edits.iter().find_map(Edit::selection))
        } else {
            None
        };
        if matches!(page, Page::Models(false) | Page::Settings | Page::Speed) {
            self.refresh_models()
        }
        self.v.page = page;
        self.v.selected = None;
        self.v.motion.to(self.v.tab());
        if self.v.motion.sliding() {
            unsafe {
                SetTimer(self.hwnd, 3, 16, None);
            }
        }
        self.v.offset = 0;
        self.v.hover = None;
        self.v.focus = None;
        if !self.v.active && !self.v.loading {
            self.v.status.clear();
            self.v.warn = false
        }
        self.editors()?;
        if let Some(selected) = selection {
            unsafe {
                SetWindowTextW(self.edits[0].h, desktop::wide(&selected).as_ptr());
                if !self.verifying {
                    SetFocus(self.edits[1].h);
                }
            }
        }
        if page == Page::Permissions {
            let key = if self.keys.contains(&1) {
                format!("{} registered", self.v.s.shortcut)
            } else {
                "Shortcut unavailable".into()
            };
            let dir = self.v.host.dir.clone();
            let tx = self.tx.clone();
            let clip = if self.v.s.clipboard {
                "Checking…"
            } else {
                "Disabled in Talkty"
            };
            self.v.access = ["Checking…".into(), key, clip.into(), "Checking…".into()];
            thread::spawn(move || {
                let mic = native::microphone_policy();
                let ok = if clip == "Checking…" {
                    unsafe {
                        use windows_sys::Win32::System::DataExchange::{
                            CloseClipboard, OpenClipboard,
                        };
                        if OpenClipboard(null_mut()) != 0 {
                            CloseClipboard();
                            "Available"
                        } else {
                            "Busy. Check again."
                        }
                    }
                } else {
                    clip
                };
                let storage = native::storage_probe(&dir);
                tx.send(move |a| {
                    if a.v.page == Page::Permissions {
                        a.v.access[0] = mic.into();
                        a.v.access[2] = ok.into();
                        a.v.access[3] = if storage.is_ok() {
                            "Read and write OK"
                        } else {
                            "Unavailable"
                        }
                        .into();
                        if let Err(e) = storage {
                            a.note(format!("Cannot protect data: {e}"), true)
                        }
                        native::invalidate(a.hwnd);
                    }
                });
            });
        }
        if page == Page::Audio {
            let tx = self.tx.clone();
            thread::spawn(move || match capture::microphones() {
                Ok(d) => tx.send(move |a| {
                    a.v.devices = d;
                    native::invalidate(a.hwnd)
                }),
                Err(e) => tx.note(e.to_string(), true),
            });
        }
        if page == Page::Destination {
            self.v.targets.clear();
            let tx = self.tx.clone();
            thread::spawn(move || {
                let result = integrations::destinations();
                tx.send(move |a| {
                    if a.v.page == Page::Destination {
                        match result {
                            Ok(d) => {
                                a.v.targets = d;
                                native::invalidate(a.hwnd)
                            }
                            Err(e) => a.note(e.to_string(), true),
                        }
                    }
                });
            });
        }
        native::invalidate(self.hwnd);
        Ok(())
    }
    fn note(&mut self, t: impl Into<String>, warn: bool) {
        self.v.status = t.into();
        self.v.warn = warn;
        native::invalidate(self.hwnd)
    }
    fn unregister(&mut self) {
        for id in self.keys.drain(..) {
            unsafe {
                UnregisterHotKey(self.hwnd, id);
            }
        }
    }
    fn keys(&mut self) -> Result<()> {
        self.unregister();
        let s = &self.v.s;
        let mut fail = None;
        for (id, name, on) in [
            (1, s.shortcut.as_str(), true),
            (2, "Ctrl+Alt+Space", s.hold),
            (5, "Alt+Shift+Q", s.paste_last && s.clipboard),
        ] {
            if on {
                match desktop::register(self.hwnd as isize, id, name) {
                    Ok(()) => self.keys.push(id),
                    Err(e) => fail = Some(e),
                }
            }
        }
        if let Some(e) = fail { Err(e) } else { Ok(()) }
    }
    fn warm(&mut self) {
        let started = Instant::now();
        self.last_use = started;
        self.sleeping = false;
        self.warm_id += 1;
        let id = self.warm_id;
        let tx = self.tx.clone();
        let model = self.v.s.model;
        self.v.ready_ms = None;
        unsafe {
            KillTimer(self.hwnd, 6);
            if !model.cloud() {
                KillTimer(self.hwnd, 7);
                self.retain_until = None;
            } else if self.retain_until.is_none() {
                self.retain_until = Some(started + Duration::from_secs(90));
                SetTimer(self.hwnd, 7, 90_000, None);
            }
        }
        self.v.loading =
            !(self.v.needs_key() || model.cloud() && talkty_engine::cloud::recently_connected());
        self.v.runtime = if self.v.loading || self.v.needs_key() {
            String::new()
        } else {
            "Cloud".into()
        };
        if self.v.loading && !self.v.motion.reduced {
            unsafe {
                SetTimer(self.hwnd, 6, 32, None);
            }
        }
        native::invalidate(self.hwnd);
        if self.v.needs_key() {
            return;
        }
        self.v.host.warm(&self.v.s, move |result| {
            let elapsed = started.elapsed().as_millis() as u64;
            tx.send(move |a| {
                // A -> B -> A and backend/language changes can return out of order.
                if a.warm_id != id || a.v.s.model != model {
                    return;
                }
                unsafe {
                    KillTimer(a.hwnd, 6);
                }
                a.v.loading = false;
                a.v.ready_ms = result.as_ref().ok().map(|_| elapsed);
                a.v.runtime = match &result {
                    Ok(_) if model.cloud() => "Cloud".into(),
                    Ok(t) => t.rsplit(" · ").next().unwrap_or("Local").into(),
                    Err(_) if model.cloud() && talkty_engine::cloud::recently_connected() => {
                        "Cloud".into()
                    }
                    Err(_) => String::new(),
                };
                native::invalidate(a.hwnd);
                if !a.v.active
                    && !a.v.warn
                    && let Err(e) = result
                    && a.v.runtime.is_empty()
                {
                    a.note(e.to_string(), true);
                }
            })
        });
    }
    fn repeat_last(&mut self) {
        if !self.v.s.clipboard {
            return;
        }
        let Some(entry) = self.v.history.first() else {
            self.note("No transcript yet.", true);
            return;
        };
        let text = entry.text.clone();
        let owner = self.hwnd as isize;
        let target = Target::capture();
        let restore = self.v.s.restore;
        let tx = self.tx.clone();
        if target.window == owner {
            self.note("Focus a text field in another app.", true);
            return;
        }
        self.v.active = true;
        let cancel = Arc::new(AtomicBool::new(false));
        self.delivery_cancel = Some(cancel.clone());
        if !self.verifying {
            unsafe {
                RegisterHotKey(self.hwnd, 4, MOD_NOREPEAT, VK_ESCAPE as u32);
            }
        }
        thread::spawn(move || {
            let outcome = desktop::dispatch_until(owner, target, &text, true, restore, &cancel);
            let result = if outcome.success() {
                Ok(())
            } else {
                Err(outcome.message())
            };
            tx.send(move |a| match result {
                Ok(_) => a.settle("Last transcript sent", false),
                Err(e) => a.settle(e.to_string(), true),
            });
        });
    }
    fn tick(&mut self) {
        if self.v.recording
            && !self.verifying
            && !self.v.test
            && let Some(s) = &mut self.session
            && s.settings.paste
            && matches!(s.mode, Mode::Dictation)
            && s.checked_focus
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(60))
        {
            s.checked_focus = Some(Instant::now());
            s.target.follow(Target::capture(), self.hwnd as isize);
        }
        let now = Instant::now();
        if self
            .session
            .as_ref()
            .is_some_and(|s| s.hold && !desktop::held())
            && self.v.recording
        {
            self.stop()
        }
        if self.session.is_some() || self.v.working {
            self.v.motion.frame();
            let old_second = self.v.seconds;
            if let Some(s) = &self.session
                && self.v.recording
            {
                self.v.seconds = s.started.elapsed().as_secs();
                if self.hud.is_none() {
                    self.v.levels.rotate_left(1);
                    self.v.levels[31] = self.v.motion.amplitude(s.control.peak());
                }
            }
            if now >= self.next_main_frame {
                let shown = unsafe { IsWindowVisible(self.hwnd) != 0 && IsIconic(self.hwnd) == 0 };
                if let Some(session) = &mut self.session {
                    if shown {
                        if let Some(last) = session.last_frame.replace(now) {
                            session.max_gap = Some(
                                session
                                    .max_gap
                                    .unwrap_or_default()
                                    .max(now.duration_since(last).as_millis() as u64),
                            );
                        }
                    } else {
                        session.last_frame = None;
                    }
                }
                if shown || self.v.seconds != old_second {
                    self.next_main_frame = now + Duration::from_millis(28);
                    native::refresh_region(self.hwnd, self.v.live_region(), |c| {
                        self.v.live_frame(c)
                    })
                }
            }
        }
    }
    fn save(&mut self, item: Save) {
        if self.saves.send(item).is_ok() {
            self.pending += 1
        } else {
            self.note("Storage worker unavailable.", true)
        }
    }
    fn save_settings(&mut self) {
        self.save(Save::Settings(Box::new(self.v.s.clone())));
        native::invalidate(self.hwnd)
    }
    fn refresh_learned(&mut self) {
        self.v.s.learned = store::personal_spellings(&self.v.s, &self.v.history);
    }
    fn save_history(&mut self, r: Option<Retry>) {
        self.refresh_learned();
        self.save(Save::History(self.v.history.clone(), r));
        native::invalidate(self.hwnd)
    }
    fn retain(&mut self, r: Retry) {
        self.v.retries.retain(|i| {
            i.label != r.label
                && !(matches!(i.location, Location::Memory(..))
                    && matches!(r.location, Location::Memory(..)))
        });
        self.v.retries.insert(0, r);
        self.resize_search();
    }
    fn resize_search(&self) {
        if self.v.page == Page::Home
            && let Some(edit) = self.edits.first()
        {
            let d = native::dpi(self.hwnd);
            unsafe {
                MoveWindow(
                    edit.h,
                    scale(d, 59),
                    scale(d, 191),
                    scale(d, if self.v.retries.is_empty() { 302 } else { 231 }),
                    scale(d, 22),
                    1,
                );
            }
        }
    }
}

impl App {
    fn prepare_playback(&mut self) {
        if self.v.s.duck && !self.verifying && self.playback.is_none() {
            self.playback = capture::playback::Playback::start().ok();
        }
    }
    fn toggle(&mut self, hold: bool) -> Result<()> {
        if self.session.is_some() {
            if self.v.recording {
                self.stop()
            }
            return Ok(());
        }
        let mode = if let Some(target) = self.v.draft.clone() {
            Mode::Draft(target)
        } else {
            Mode::Dictation
        };
        self.start(Input::Mic(None), mode, hold, None)
    }
    fn start(
        &mut self,
        mut input: Input,
        mode: Mode,
        hold: bool,
        retry: Option<usize>,
    ) -> Result<()> {
        ensure!(!self.v.active, "Finish the current take first.");
        let test = matches!(input, Input::Test);
        if !test && self.v.needs_key() {
            self.settle("Add a key in Settings > Cloud", true);
            return Ok(());
        }
        if matches!(input, Input::Mic(_) | Input::Test)
            && native::microphone_policy() == "Blocked in Windows"
        {
            self.navigate(Page::Permissions)?;
            bail!("Microphone blocked. Open Microphone settings to allow desktop apps.")
        }
        let live = matches!(input, Input::Test | Input::Mic(_));
        // Post before model checks, target capture, starting a job or opening
        // the input device. A microphone test never touches playback.
        if self.v.s.duck
            && !self.verifying
            && let Input::Mic(lease) = &mut input
        {
            self.prepare_playback();
            *lease = self
                .playback
                .as_ref()
                .and_then(|p| p.lower(self.v.s.volume).ok());
        }
        let control = Arc::new(Control::default());
        if !test
            && !self.verifying
            && !self.v.loading
            && (self.sleeping
                || (self.v.s.model.cloud() && !talkty_engine::cloud::recently_connected()))
        {
            self.warm()
        }
        self.last_use = Instant::now();
        let job = Job {
            settings: self.v.s.clone(),
            mode,
            control,
            input,
        };
        self.jobs += 1;
        self.show_take(&job, hold, retry);
        let host = self.v.host.clone();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let token = job.control.clone();
            let replay = matches!(job.input, Input::Retry(_));
            let result = host.run(job, |status| {
                let token = token.clone();
                tx.send(move |a| {
                    if a.session
                        .as_ref()
                        .is_some_and(|s| Arc::ptr_eq(&s.control, &token))
                    {
                        a.progress(status)
                    }
                });
            });
            tx.send(move |a| {
                a.jobs = a.jobs.saturating_sub(1);
                if a.session
                    .as_ref()
                    .is_some_and(|s| Arc::ptr_eq(&s.control, &token))
                {
                    a.finish(result)
                } else if !replay
                    && !result.cancelled
                    && let Some(r) = result.retry
                    && r.retire().is_err()
                {
                    a.retain(r);
                    a.note("Could not discard cancelled audio.", true)
                }
            });
        });
        let esc = self.verifying
            || unsafe { RegisterHotKey(self.hwnd, 4, MOD_NOREPEAT, VK_ESCAPE as u32) } != 0;
        if !esc {
            self.note(
                "Escape unavailable. Use the recording button to cancel.",
                true,
            )
        } else {
            self.note(
                if live {
                    "Opening microphone…"
                } else {
                    "Reading recovery…"
                },
                false,
            )
        }
        if live && self.v.draft.is_some() && !test {
            self.v.draft = None
        }
        unsafe {
            SetTimer(
                self.hwnd,
                1,
                if self.hud.is_some() { 100 } else { 16 },
                None,
            );
        }
        Ok(())
    }
    fn show_take(&mut self, job: &Job, hold: bool, retry: Option<usize>) {
        let test = matches!(job.input, Input::Test);
        let live = test || matches!(job.input, Input::Mic(_));
        self.session = Some(Session {
            control: job.control.clone(),
            mode: job.mode.clone(),
            restore: match &job.input {
                Input::Mic(Some(lease)) => Some(lease.restore()),
                _ => None,
            },
            settings: job.settings.clone(),
            target: if live && !test && !self.verifying {
                Target::capture()
            } else {
                Target::default()
            },
            hold,
            started: Instant::now(),
            checked_focus: None,
            preparing_at_start: self.v.loading,
            last_frame: None,
            max_gap: None,
            retry,
            stopped: None,
        });
        self.v.active = true;
        self.v.recording = live;
        self.v.test = test;
        self.v.working = !live;
        self.v.seconds = 0;
        self.v.levels = [0.; 32];
        self.v.motion.reset_take();
        if !live {
            self.v.motion.start_processing();
        }
        self.next_main_frame = Instant::now();
        if let (Some(hud), Some(session)) = (&self.hud, &self.session) {
            hud.start(
                session.control.clone(),
                session.started,
                live,
                session.settings.near_cursor,
            );
        }
        native::invalidate(self.hwnd);
    }
    fn progress(&mut self, p: Progress) {
        let Some(s) = &self.session else { return };
        if s.control.cancelled() {
            return;
        }
        match p {
            Progress::Listening if self.v.recording => self.note(
                if self.v.test {
                    "Mic test · no audio stored"
                } else {
                    "Recording · Escape to cancel"
                },
                false,
            ),
            Progress::Decoding => {
                if let Some(hud) = &self.hud {
                    hud.processing();
                }
                self.v.recording = false;
                self.v.working = true;
                self.v.motion.start_processing();
                self.note(
                    if self.v.loading && !s.settings.model.cloud() {
                        "Loading model…"
                    } else {
                        "Transcribing…"
                    },
                    false,
                )
            }
            Progress::Refining => self.note("Refining prompt…", false),
            Progress::FirstSegment(text) if !self.verifying && s.stopped.is_some() => {
                let target = s.target;
                if let Ok(revision) = desktop::first_segment(self.hwnd as isize, target, &text) {
                    if let Some(session) = &mut self.session {
                        session.target.revision = revision;
                    }
                    self.note("First segment copied. Finishing transcription…", false)
                }
            }
            _ => {}
        }
    }
    fn stop(&mut self) {
        if let Some(s) = &mut self.session {
            s.stopped = Some(Instant::now());
            s.control.stop();
            if let Some(restore) = &s.restore {
                restore.now();
            }
            if let Some(hud) = &self.hud {
                hud.processing();
            }
            let stopped = if self.verifying {
                Target::default()
            } else {
                Target::capture()
            };
            s.target = if matches!(s.mode, Mode::Dictation) {
                Target::at_stop(s.target, stopped, self.hwnd as isize)
            } else {
                stopped
            };
            self.v.recording = false;
            self.v.working = true;
            self.v.motion.start_processing();
            self.note("Finishing recording…", false)
        }
    }
    fn cancel(&mut self) {
        if let Some(session) = self.session.take() {
            session.control.cancel();
            if let Some(restore) = &session.restore {
                restore.now();
            }
            self.settle("Cancelled", false);
        } else if let Some(cancel) = &self.delivery_cancel {
            // The transcript is already in History, but a pending focus
            // handoff can still be cancelled until the input is sent.
            cancel.store(true, Ordering::Release);
        }
    }
    fn settle(&mut self, text: impl Into<String>, warn: bool) {
        self.delivery_cancel = None;
        if !self.verifying {
            unsafe {
                UnregisterHotKey(self.hwnd, 4);
            }
        }
        self.v.active = false;
        self.v.recording = false;
        self.v.working = false;
        self.v.test = false;
        self.last_use = Instant::now();
        self.note(text, warn);
        if let Some(hud) = &self.hud {
            hud.finish(self.v.warning());
        }
        unsafe {
            KillTimer(self.hwnd, 1);
        }
    }
    fn finish(&mut self, mut result: Outcome) {
        let Some(session) = self.session.take() else {
            return;
        };
        self.v.recording = false;
        self.v.working = false;
        if result.cancelled || session.control.cancelled() {
            if session.retry.is_none()
                && !result.cancelled
                && let Some(item) = &result.retry
                && item.retire().is_err()
            {
                self.retain(item.clone())
            }
            self.settle("Cancelled", false);
            return;
        }
        let Some(mut item) = result.entry.take() else {
            if let Some(r) = result.retry {
                self.retain(r)
            }
            if self.v.test && result.message.is_empty() {
                self.settle("Microphone check finished", false)
            } else {
                self.settle(result.message, true)
            }
            return;
        };
        if session.settings.model.cloud() && self.v.s.model == session.settings.model {
            // A successful transcription is stronger evidence than a HEAD probe.
            self.v.runtime = "Cloud".into();
            if self.v.loading {
                self.warm_id += 1;
                self.v.loading = false;
                unsafe {
                    KillTimer(self.hwnd, 6);
                }
            }
        }
        if let Some(t) = &mut item.timing {
            t.last_prepare_ms = self.v.ready_ms;
            t.preparing_at_start = session.preparing_at_start;
            t.max_dashboard_gap_ms = session.max_gap;
            t.first_packet_ms = session
                .control
                .first_packet
                .get()
                .map(|p| p.saturating_duration_since(session.started).as_millis() as u64);
        }
        item.processing_ms = session.stopped.map(|t| t.elapsed().as_millis() as u64);
        let replay = session.retry.is_some();
        if let Some(i) = session.retry
            && i < self.v.retries.len()
        {
            self.v.retries.remove(i);
            self.resize_search();
        }
        if result.retain
            && let Some(r) = result.retry.take()
        {
            self.retain(r)
        }
        let review = if item
            .raw_transcription
            .as_ref()
            .is_some_and(|x| *x != item.text)
            && session.settings.fidelity != Check::Off
        {
            Some(item.clone())
        } else {
            None
        };
        let text = item.text.clone();
        let entry_id = item.id.clone();
        if !result.message.is_empty() {
            item.note = result.message.clone()
        }
        let note = item.note.clone();
        let tx = self.tx.clone();
        let owner = self.hwnd as isize;
        let s = session.settings;
        let dir = self.v.host.dir.clone();
        self.v.working = true;
        let cancel = session.control.cancel.clone();
        if !replay && matches!(session.mode, Mode::Dictation) && s.clipboard {
            self.delivery_cancel = Some(cancel.clone());
        } else if !self.verifying {
            unsafe {
                UnregisterHotKey(self.hwnd, 4);
            }
        }
        self.v.status = "Delivering…".into();
        thread::spawn(move || {
            let mut reason = None;
            let delivery: Result<String> = if replay {
                Ok("Retry saved to History".into())
            } else {
                match session.mode {
                    Mode::Dictation => {
                        if s.clipboard {
                            let outcome = desktop::dispatch_until(
                                owner,
                                session.target,
                                &text,
                                s.paste,
                                s.restore,
                                &cancel,
                            );
                            if outcome.success() {
                                Ok(outcome.message().into())
                            } else {
                                reason = Some(outcome);
                                Err(anyhow::anyhow!(outcome.message()))
                            }
                        } else {
                            Ok("In History".into())
                        }
                    }
                    Mode::Draft(dest) => integrations::save_draft(&dir, &dest, &text)
                        .and_then(|path| integrations::submit(&path)),
                }
            };
            let elapsed = session.stopped.map(|t| t.elapsed().as_millis());
            let warn = delivery.is_err() || !note.is_empty();
            let mut message = delivery.unwrap_or_else(|e| e.to_string());
            if !note.is_empty() {
                message.push_str(" · ");
                message.push_str(&note)
            }
            if let Some(ms) = elapsed
                && !warn
            {
                message.push_str(&format!(" · {ms} ms"))
            }
            tx.send(move |a| {
                if reason == Some(desktop::Delivery::Cancelled) {
                    a.settle("Paste cancelled", false);
                    return;
                }
                if let Some(reason) = reason
                    && let Some(entry) = a.v.history.iter_mut().find(|e| e.id == entry_id)
                {
                    entry.delivery = Some(reason);
                    a.save_history(None);
                }
                a.settle(message, warn);
            });
            let pending = integrations::outbox(&dir).len();
            tx.send(move |a| {
                a.v.pending = pending;
                native::invalidate(a.hwnd)
            });
            if let Some(entry) = review
                && let Ok(messages) = crate::review::check(&dir, &s, &entry)
                && s.fidelity == Check::Review
                && !messages.is_empty()
            {
                tx.send(move |a| {
                    if !a.v.active {
                        a.note(messages.join("  "), true)
                    }
                })
            }
        });
        let keep_position =
            self.v.page == Page::Home && (self.v.offset > 0 || self.v.selected.is_some());
        let visible = !self.v.pins_only && item.matches(&self.v.query);
        let opened = if let Page::Detail(i) = self.v.page {
            self.v.history.get(i).map(|e| e.id.clone())
        } else {
            None
        };
        self.v.history.insert(0, item);
        store::retain_recent(&mut self.v.history);
        // Keep the opened transcript selected rather than switching it to the new result.
        if let Page::Detail(i) = self.v.page {
            if opened.is_some() && self.v.history.get(i + 1).map(|e| &e.id) == opened.as_ref() {
                self.v.page = Page::Detail(i + 1)
            } else {
                let _ = self.navigate(Page::Home);
            }
        }
        if visible && keep_position {
            if let Some(row) = self.v.selected {
                self.v.selected = Some((row + 1).min(self.v.filtered().len().saturating_sub(1)));
                self.v.move_result(0);
            } else {
                self.v.scroll_history(1);
            }
        } else if visible && self.v.page == Page::Home {
            self.v.offset = 0;
            self.v.motion.arrive();
            if self.v.motion.moving() {
                unsafe {
                    SetTimer(self.hwnd, 3, 16, None);
                }
            }
        }
        self.save_history(result.retry);
        native::invalidate(self.hwnd);
    }
    fn action(&mut self, a: Act) -> Result<()> {
        // The importer replaces settings and history together. Keep navigation
        // live without letting a concurrent write clobber either snapshot.
        if self.importing
            && !matches!(
                a,
                Act::Go(_)
                    | Act::Status
                    | Act::Copy(..)
                    | Act::Hide
                    | Act::Minimize
                    | Act::Scroll(_)
                    | Act::Find
                    | Act::Pins
                    | Act::ClearQuery
            )
        {
            self.note("Wait for the import to finish.", true);
            return Ok(());
        }
        if self.v.active && !(can_during_take(a, self.v.page) || a == Act::Test && self.v.test) {
            self.note("Finish this take to change that.", true);
            return Ok(());
        }
        match a {
            Act::Go(p) => self.navigate(p)?,
            Act::Pin(i) => {
                let entry = self.v.history.get_mut(i).context("No transcript")?;
                entry.pinned = !entry.pinned;
                let pinned = entry.pinned;
                self.v.scroll_history(0);
                self.save_history(None);
                self.note(if pinned { "Pinned" } else { "Unpinned" }, false)
            }
            Act::Pins => {
                self.v.pins_only = !self.v.pins_only;
                self.v.selected = None;
                self.v.offset = 0;
                self.v.focus = None
            }
            Act::Find => self.find_history()?,
            Act::ShowDefaults => {
                self.v.show_defaults = !self.v.show_defaults;
                self.v.offset = 0;
                self.v.focus = None;
            }
            Act::AddSuggestion(i) => {
                if let Some(word) = SUGGESTIONS.get(i)
                    && self.v.page == Page::Lexicon(Book::Hints)
                {
                    self.v.word_inputs[0] = word.to_string();
                    self.v.editing = None;
                    self.editors()?;
                    self.edit_word(Act::SaveWord)?;
                }
            }
            Act::EditWord(_) | Act::ForgetWord(_) | Act::ClearWord | Act::SaveWord => {
                self.edit_word(a)?
            }
            Act::ClearQuery => {
                self.v.query.clear();
                self.v.offset = 0;
                if let Some(edit) = self.edits.first() {
                    unsafe {
                        SetWindowTextW(edit.h, desktop::wide("").as_ptr());
                    }
                }
                self.find_history()?
            }
            Act::Scroll(d) => {
                if self.v.page == Page::Home {
                    self.v.scroll_history(d)
                } else {
                    self.v.offset = self.v.offset.saturating_add_signed(d as isize)
                }
                self.v.hover = None;
                self.v.focus = None
            }
            Act::Hide => {
                if self.tray {
                    native::hide(self.hwnd)
                } else {
                    unsafe {
                        ShowWindow(self.hwnd, SW_MINIMIZE);
                    }
                }
            }
            Act::Minimize => unsafe {
                ShowWindow(self.hwnd, SW_MINIMIZE);
            },
            Act::Quit => {
                self.remember_words();
                if self.v.word_draft.is_some()
                    && !native::alert(self.hwnd, "Quit without saving your word changes?")
                {
                    return Ok(());
                }
                ensure!(
                    !self.v.active && self.jobs == 0 && self.pending == 0 && !self.v.downloading,
                    "Wait for the current job to finish before quitting."
                );
                if !self
                    .v
                    .retries
                    .iter()
                    .any(|r| matches!(r.location, Location::Memory(..)))
                    || native::alert(
                        self.hwnd,
                        "A recording is only in memory. Quit and lose that recording?",
                    )
                {
                    self.running = false
                }
            }
            Act::Record => self.toggle(false)?,
            Act::Cancel => {
                if self.v.recording {
                    self.stop()
                } else {
                    self.cancel()
                }
            }
            Act::Test => {
                if self.v.active {
                    self.cancel()
                } else {
                    self.start(Input::Test, Mode::Dictation, false, None)?
                }
            }
            Act::Copy(i, raw) => {
                let entry = self.v.history.get(i).context("No transcript")?;
                desktop::copy(
                    self.hwnd as isize,
                    if raw { entry.original() } else { &entry.text },
                )?;
                self.v.motion.confirm_copy(i);
                unsafe {
                    SetTimer(self.hwnd, 5, 780, None);
                }
                self.note("Copied", false)
            }
            Act::Clear => {
                if native::alert(
                    self.hwnd,
                    "Clear unpinned history? Pinned entries and retries will stay.",
                ) {
                    self.v.history.retain(|e| e.pinned);
                    self.v.offset = 0;
                    self.save_history(None)
                }
            }
            Act::Remove(i) => {
                if i < self.v.history.len()
                    && native::alert(self.hwnd, "Delete this transcript from Talkty 2?")
                {
                    self.v.history.remove(i);
                    self.save_history(None);
                    self.navigate(Page::Home)?
                }
            }
            Act::Play(i) => {
                let item = self.v.retries.get(i).context("Missing recording")?.clone();
                let tx = self.tx.clone();
                thread::spawn(move || match item.read() {
                    Ok((samples, _)) => {
                        use windows_sys::Win32::Media::Audio::{
                            PlaySoundW, SND_MEMORY, SND_NODEFAULT, SND_NOSTOP, SND_SYNC,
                        };
                        let wav = talkty_core::audio::wave(&samples);
                        if unsafe {
                            PlaySoundW(
                                wav.as_ptr().cast(),
                                null_mut(),
                                SND_MEMORY | SND_NODEFAULT | SND_SYNC | SND_NOSTOP,
                            )
                        } == 0
                        {
                            tx.note("Unable to play this recording.".into(), true)
                        }
                    }
                    Err(e) => tx.note(e.to_string(), true),
                });
            }
            Act::Retry(i) => {
                let item = self.v.retries.get(i).context("Missing recording")?.clone();
                if !self.v.s.model.cloud()
                    || native::alert(
                        self.hwnd,
                        "Send this saved recording to the selected cloud provider? Charges may apply.",
                    )
                {
                    self.start(Input::Retry(item), Mode::Dictation, false, Some(i))?
                }
            }
            Act::Forget(i) => {
                if i < self.v.retries.len()
                    && native::alert(
                        self.hwnd,
                        "Permanently discard this recording from Talkty 2?",
                    )
                {
                    self.v.retries[i].retire()?;
                    self.v.retries.remove(i);
                    self.resize_search();
                    self.v.offset = 0;
                }
            }
            Act::Select(m) => {
                self.v.s.select(m);
                self.v.warn = false;
                self.warm();
                self.save_settings();
                if m.cloud() && self.v.s.cloud_key.is_empty() {
                    self.navigate(Page::Cloud)?;
                    self.note("Save your OpenRouter key before recording.", false)
                } else {
                    self.note("", false)
                }
            }
            Act::Download(model) => self.download(model)?,
            Act::Paused => {
                if let Some(token) = &self.transfer {
                    token.store(true, Ordering::Release)
                }
            }
            Act::Choose(kind) => self.choose(kind)?,
            Act::Toggle(t) => self.setting(t)?,
            Act::Reset => {
                if native::alert(
                    self.hwnd,
                    "Replace your spelling hints and corrections with the original coding dictionary?",
                ) {
                    self.v.word_draft = None;
                    self.v.s.dictionary = talkty_core::CODING.clone();
                    self.save_settings();
                    self.editors()?
                }
            }
            Act::Apply => self.apply()?,
            Act::Import => self.import()?,
            Act::Destination(i) => {
                self.v.draft = self.v.targets.get(i).cloned();
                self.navigate(Page::Home)?
            }
            Act::Cursor => {
                self.v.draft = None;
                self.navigate(Page::Home)?
            }
            Act::Resend => {
                let path = integrations::outbox(&self.v.host.dir)
                    .into_iter()
                    .next()
                    .context("No pending draft")?;
                self.v.active = true;
                let tx = self.tx.clone();
                let dir = self.v.host.dir.clone();
                thread::spawn(move || {
                    let result = integrations::submit(&path);
                    let pending = integrations::outbox(&dir).len();
                    tx.send(move |a| {
                        a.v.pending = pending;
                        a.v.active = false;
                        match result {
                            Ok(t) => a.note(t, false),
                            Err(e) => a.note(e.to_string(), true),
                        }
                    });
                });
            }
            Act::Privacy => native::microphone_settings()?,
            Act::CheckVersion => self.check_version(),
            Act::OpenRelease => native::open_release(),
            Act::Status => {
                if !self.v.status.is_empty() {
                    unsafe {
                        MessageBoxW(
                            self.hwnd,
                            desktop::wide(&self.v.status).as_ptr(),
                            desktop::wide("Talkty 2").as_ptr(),
                            MB_OK,
                        );
                    }
                }
            }
        }
        native::invalidate(self.hwnd);
        Ok(())
    }
}

impl App {
    fn word_fields(&mut self, tab: Book) {
        let start = match tab {
            Book::Hints => 0,
            Book::Rules => 1,
            Book::Learned => return,
        };
        for (i, edit) in self.edits.iter().enumerate() {
            self.v.word_inputs[start + i] = edit.text();
        }
    }
    fn focus_word(&mut self, index: usize) {
        if !self.verifying
            && let Some(edit) = self.edits.get(index)
        {
            unsafe {
                SetFocus(edit.h);
                SendMessageW(edit.h, windows_sys::Win32::UI::Controls::EM_SETSEL, 0, -1);
            }
        }
    }
    fn edit_word(&mut self, action: Act) -> Result<()> {
        let Page::Lexicon(tab) = self.v.page else {
            return Ok(());
        };
        if self.v.word_draft.is_some() && tab != Book::Learned && !matches!(action, Act::ClearWord)
        {
            self.navigate(Page::Words)?;
            self.note("Save the open draft first.", true);
            return Ok(());
        }
        let mut settings = self.v.s.clone();
        let d = &mut settings.dictionary;
        let mut cleared = false;
        if let Act::EditWord(i) = action {
            match tab {
                Book::Hints => {
                    self.v.word_inputs[0] = d.terms.get(i).context("Spelling unavailable")?.clone()
                }
                Book::Rules => {
                    let (key, value) = d.replace.iter().nth(i).context("Rule unavailable")?;
                    self.v.word_inputs[1] = key.clone();
                    self.v.word_inputs[2] = value.clone();
                }
                Book::Learned => return Ok(()),
            }
            self.v.editing = Some((tab, i));
            self.editors()?;
            self.focus_word(usize::from(tab == Book::Rules));
            return Ok(());
        }
        if let Act::ForgetWord(i) = action {
            let item = match tab {
                Book::Hints => d.terms.get(i),
                Book::Rules => d.replace.keys().nth(i),
                Book::Learned => self.v.s.learned.get(i),
            }
            .context("Word unavailable")?
            .clone();
            let label = if tab == Book::Learned {
                "Stop learning"
            } else {
                "Remove"
            };
            if !native::alert(self.hwnd, &format!("{label} “{item}”?")) {
                return Ok(());
            }
            match tab {
                Book::Hints => {
                    d.priority.retain(|w| !w.eq_ignore_ascii_case(&item));
                    d.terms.remove(i);
                }
                Book::Rules => {
                    d.replace.remove(&item);
                    d.exact.retain(|name| name != &item);
                }
                Book::Learned => {
                    store::mute_word(&mut settings, &item)?;
                    self.configure(settings)?;
                    for entry in &mut self.v.history {
                        entry.spellings.retain(|s| s != &item);
                    }
                    self.v.offset = 0;
                    self.save_history(None);
                    return Ok(());
                }
            }
        } else if action == Act::SaveWord {
            self.word_fields(tab);
            let edited = self.v.editing.filter(|(book, _)| *book == tab).map(|p| p.1);
            match tab {
                Book::Hints => {
                    let word = self.v.word_inputs[0].trim();
                    ensure!(
                        !word.is_empty() && word.chars().count() <= 96,
                        "Use 1–96 characters"
                    );
                    if let Some(i) = edited
                        && i < d.terms.len()
                    {
                        let edited = d.terms.remove(i);
                        d.priority.retain(|x| !x.eq_ignore_ascii_case(&edited));
                    }
                    d.add_hint(word);
                }
                Book::Rules => {
                    let k = self.v.word_inputs[1].trim();
                    let v = self.v.word_inputs[2].trim();
                    let old = edited.and_then(|i| d.replace.keys().nth(i)).cloned();
                    d.set_rule(k, v, old.as_deref())?;
                }
                Book::Learned => return Ok(()),
            }
            settings.vocabulary = true;
        } else {
            cleared = true;
        }
        if !cleared {
            self.configure(settings)?;
        }
        match tab {
            Book::Hints => self.v.word_inputs[0].clear(),
            Book::Rules => {
                self.v.word_inputs[1].clear();
                self.v.word_inputs[2].clear();
            }
            Book::Learned => {}
        }
        self.v.editing = None;
        self.v.offset = 0;
        self.v.hover = None;
        self.v.focus = None;
        self.editors()?;
        self.focus_word(0);
        if !self.v.active {
            self.note("", false);
        }
        Ok(())
    }

    fn apply(&mut self) -> Result<()> {
        let mut s = self.v.s.clone();
        let value = |i: usize| self.edits[i].text().trim().to_owned();
        let mut next = None;
        match self.v.page {
            Page::Help => {
                s.onboarding = false;
                next = Some(Page::Home)
            }
            Page::Words => {
                let mut dictionary = talkty_core::Dictionary::parse(&value(0), &value(1))?;
                dictionary.priority = s
                    .dictionary
                    .priority
                    .iter()
                    .filter(|w| dictionary.terms.contains(w))
                    .cloned()
                    .collect();
                s.dictionary = dictionary;
            }
            Page::Spell => {
                let key = value(0);
                let replacement = value(1);
                // A spelling correction is a local rule. Only Hints opts a term
                // into a provider's request.
                s.dictionary.set_rule(&key, &replacement, None)?;
                self.v.editing = None;
                s.vocabulary = true;
                next = Some(Page::Home);
            }
            Page::Audio => {
                s.shortcut = value(0);
                desktop::shortcut(&s.shortcut)?;
            }
            Page::Cloud => {
                let secret = Zeroizing::new(value(0));
                if !secret.is_empty() {
                    s.cloud_key = protect::store(&secret)?
                }
                s.prompt_model = value(1);
                ensure!(!s.prompt_model.is_empty(), "Choose a prompt model.");
            }
            _ => return Ok(()),
        }
        s.validate()?;
        self.configure(s)?;
        if self.v.page == Page::Words {
            self.v.word_draft = None;
            self.v.editing = None;
        } else if self.v.page == Page::Spell
            && let Some(draft) = &mut self.v.word_draft
        {
            // Keep the new correction when the earlier word draft is saved later.
            let (key, value) = (self.edits[0].text(), self.edits[1].text());
            let (key, value) = (key.trim(), value.trim());
            draft[1].push_str(&format!("\r\n!{key} = {value}"));
        }
        if let Some(page) = next {
            self.navigate(page)?
        } else {
            self.editors()?
        }
        self.note("Changes applied", false);
        Ok(())
    }
    fn configure(&mut self, s: Settings) -> Result<()> {
        s.validate()?;
        let prev = std::mem::replace(&mut self.v.s, s);
        if (prev.shortcut != self.v.s.shortcut
            || prev.hold != self.v.s.hold
            || prev.paste_last != self.v.s.paste_last)
            && let Err(e) = self.keys()
        {
            self.v.s = prev;
            let _ = self.keys();
            return Err(e);
        }
        self.prepare_playback();
        if self.v.s.model.cloud() && self.v.s.cloud_key != prev.cloud_key {
            self.warm();
        }
        self.save_settings();
        Ok(())
    }
    fn setting(&mut self, t: Toggle) -> Result<()> {
        use Toggle::*;
        let mut s = self.v.s.clone();
        match t {
            Login => {
                native::set_login(!self.v.login)?;
                self.v.login = native::login();
                return Ok(());
            }
            Minimize => s.start_minimized = !s.start_minimized,
            Hold => s.hold = !s.hold,
            AutoPaste => {
                s.paste = !s.paste;
                if s.paste {
                    s.clipboard = true
                }
            }
            Clipboard => {
                s.clipboard = !s.clipboard;
                if !s.clipboard {
                    s.paste = false;
                    s.paste_last = false;
                }
            }
            PasteLast => {
                ensure!(s.clipboard, "Enable Clipboard first");
                s.paste_last = !s.paste_last;
            }
            Restore => s.restore = !s.restore,
            Duck => s.duck = !s.duck,
            Near => s.near_cursor = !s.near_cursor,
            Unload => s.unload = !s.unload,
            Early => s.early = !s.early,
            CloudEarly => s.cloud_early = !s.cloud_early,
            Vocab => s.vocabulary = !s.vocabulary,
            Learn => s.learn = !s.learn,
            Prompt => s.prompting = !s.prompting,
            Beam => s.beam = !s.beam,
        }
        self.configure(s)
    }
    fn choose(&mut self, choice: Choice) -> Result<()> {
        let mut s = self.v.s.clone();
        let menu = |options: &[&str], i: Option<usize>| {
            native::menu(
                self.hwnd,
                &options.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                i,
            )
        };
        match choice {
            Choice::Lang => {
                let lang = s
                    .model
                    .info()
                    .languages
                    .split_whitespace()
                    .collect::<Vec<_>>();
                let labels: Vec<_> = lang
                    .iter()
                    .map(|x| match *x {
                        "auto" => "Auto detect".into(),
                        "bs" => "Bosnian (bs)".into(),
                        "hr" => "Croatian (hr)".into(),
                        "en" => "English (en)".into(),
                        "de" => "German (de)".into(),
                        "it" => "Italian (it)".into(),
                        _ => x.to_uppercase(),
                    })
                    .collect();
                if let Some(i) = native::menu(
                    self.hwnd,
                    &labels,
                    lang.iter().position(|x| *x == s.language),
                ) {
                    s.language = lang[i].to_string();
                    s.select(s.model);
                }
            }
            Choice::Engine => {
                let all = [Backend::Auto, Backend::Cuda, Backend::Vulkan, Backend::Cpu];
                if let Some(i) = menu(
                    &["Automatic (CUDA, Vulkan, CPU)", "CUDA", "Vulkan", "CPU"],
                    all.iter().position(|&b| b == s.backend),
                ) {
                    s.backend = all[i];
                }
            }
            Choice::Mic => {
                let mut options = vec!["Windows default".to_string()];
                options.extend(self.v.devices.iter().map(|p| p.1.clone()));
                let selected = self
                    .v
                    .devices
                    .iter()
                    .position(|p| p.0 == s.microphone)
                    .map_or(0, |i| i + 1);
                if let Some(i) = native::menu(self.hwnd, &options, Some(selected)) {
                    s.microphone = if i == 0 {
                        String::new()
                    } else {
                        self.v.devices[i - 1].0.clone()
                    }
                }
            }
            Choice::Volume => {
                let vs = [0u8, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100];
                if let Some(i) = native::menu(
                    self.hwnd,
                    &vs.iter().map(|v| format!("{v}%")).collect::<Vec<_>>(),
                    vs.iter().position(|&x| x == s.volume),
                ) {
                    s.volume = vs[i]
                }
            }
            Choice::Backup => {
                let mut options = vec!["Off"];
                let models: Vec<_> = Model::ALL
                    .iter()
                    .copied()
                    .filter(|&m| m.cloud() && m != s.model && m.supports(&s.language))
                    .collect();
                options.extend(models.iter().map(|m| m.info().name));
                if let Some(i) = menu(
                    &options,
                    Some(
                        models
                            .iter()
                            .position(|m| Some(*m) == s.backup)
                            .map_or(0, |i| i + 1),
                    ),
                ) {
                    s.backup = if i == 0 { None } else { Some(models[i - 1]) }
                }
            }
            Choice::Planning => {
                if let Some(i) = menu(
                    &["Off", "Hints only (paid)", "Skip if already clear (paid)"],
                    Some(s.planning as usize),
                ) {
                    s.planning = [Planning::Off, Planning::Hints, Planning::Full][i]
                }
            }
            Choice::Fidelity => {
                if let Some(i) = menu(
                    &["Off", "Record only (paid)", "Review (paid)"],
                    Some(s.fidelity as usize),
                ) {
                    s.fidelity = [Check::Off, Check::Record, Check::Review][i]
                }
            }
        }
        self.configure(s)?;
        if matches!(choice, Choice::Lang | Choice::Engine) {
            self.warm()
        }
        Ok(())
    }
    fn import(&mut self) -> Result<()> {
        ensure!(self.pending == 0, "Wait for settings to finish saving.");
        ensure!(
            self.v.word_draft.is_none(),
            "Save your changes in Words before importing."
        );
        if !native::alert(
            self.hwnd,
            "Copy Talkty 1 settings, cloud key, vocabulary, history and saved recordings? This replaces matching Talkty 2 settings. Your Talkty 1 files, shortcuts and integrations stay untouched.",
        ) {
            return Ok(());
        }
        let dir = self.v.host.dir.clone();
        let existing = self.v.s.clone();
        let entries = self.v.history.clone();
        let tx = self.tx.clone();
        self.v.active = true;
        self.importing = true;
        self.note("Importing Talkty 1 data…", false);
        thread::spawn(move || {
            let result = store::import_v1(&dir.with_file_name("Talkty"), &dir, &existing, entries);
            let retries = store::startup_retries(&dir);
            tx.send(move |a| {
                a.importing = false;
                a.v.active = false;
                if let Ok(items) = retries {
                    a.v.retries
                        .retain(|r| matches!(r.location, Location::Memory(..)));
                    a.v.retries.extend(items)
                }
                match result {
                    Err(e) => a.note(format!("Import stopped. {e}"), true),
                    Ok((s, entries, report)) => {
                        a.v.s = s;
                        a.v.history = entries;
                        a.refresh_learned();
                        a.warm();
                        let _ = a.navigate(Page::Home);
                        a.note(format!("Import complete. {report}"), !report.is_empty())
                    }
                }
            });
        });
        Ok(())
    }
    fn download(&mut self, m: Option<Model>) -> Result<()> {
        ensure!(self.transfer.is_none(), "A download is already running.");
        let path = if let Some(m) = m {
            let mut config = self.v.s.clone();
            config.select(m);
            self.v.host.model_file(&config)
        } else {
            self.v.host.dir.join("cuda13")
        };
        let flag = Arc::new(AtomicBool::new(false));
        self.transfer = Some(flag.clone());
        self.v.downloading = true;
        let tx = self.tx.clone();
        self.note("Starting download…", false);
        thread::spawn(move || {
            let out = downloads::install(&path, m, &flag, |n, total| {
                let label = if n == 0 {
                    "Verifying download…".to_string()
                } else if total > 0 {
                    format!(
                        "Downloading   {}%   ·   {} MB",
                        100 * n / total,
                        n / 1000000
                    )
                } else {
                    format!("Downloading   {} MB", n / 1000000)
                };
                tx.note(label, false)
            });
            tx.send(move |a| {
                a.transfer = None;
                a.v.downloading = false;
                match out {
                    Ok(()) => {
                        if a.v.runtime == "Set up"
                            && let Some(model) = m
                            && !a.v.active
                        {
                            a.v.s.select(model);
                            a.save_settings();
                        }
                        a.refresh_models();
                        a.note("Download verified.", false);
                        if !a.v.active && m.is_none_or(|m| m == a.v.s.model) {
                            a.warm()
                        }
                    }
                    Err(e) => a.note(format!("Download stopped. {e}"), true),
                }
            });
        });
        Ok(())
    }
    fn check_version(&mut self) {
        let tx = self.tx.clone();
        self.note("Checking Windows releases…", false);
        thread::spawn(move || {
            let check = || -> Result<String> {
                let response = reqwest::blocking::Client::builder()
                    .https_only(true)
                    .timeout(Duration::from_secs(8))
                    .build()?
                    .get("https://raw.githubusercontent.com/v2matosevic/Talkty/main/version.json")
                    .send()?
                    .error_for_status()?
                    .json::<serde_json::Value>()?;
                Ok(response["version"]
                    .as_str()
                    .context("No release version")?
                    .to_owned())
            };
            let result = check();
            tx.send(move |a| match result {
                Err(e) => a.note(e.to_string(), true),
                Ok(v) => {
                    let Some(newer) = newer_version(&v) else {
                        a.note("Invalid release version.", true);
                        return;
                    };
                    a.v.update = newer;
                    if newer {
                        a.note(format!("Talkty {v} is available."), false);
                    } else {
                        a.note(
                            concat!("Talkty ", env!("CARGO_PKG_VERSION"), " is up to date."),
                            false,
                        );
                    }
                }
            });
        });
    }
}

/// Drive actual window messages through the offscreen test app.
fn pump_until(app: &mut App, done: impl Fn(&App) -> bool) -> Result<()> {
    let clock = Instant::now();
    loop {
        let mut m = MSG::default();
        while unsafe { PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) } != 0 {
            unsafe {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        while let Some(e) = native::next() {
            app.event(e)?
        }
        if native::dirty() {
            app.paint_main()?;
        }
        if done(app) {
            break;
        }
        ensure!(
            clock.elapsed() < Duration::from_secs(90),
            "Desktop flow did not finish"
        );
        unsafe {
            MsgWaitForMultipleObjectsEx(0, std::ptr::null(), 100, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
    }
    Ok(())
}
fn drive(app: &mut App) -> Result<()> {
    pump_until(app, |a| {
        a.pending == 0 && !a.v.active && a.jobs == 0 && !a.v.loading
    })?;
    app.paint_main()?;
    // An off-screen window can have an empty update region. Explicitly dispatch
    // its normal WM_PAINT before addressing controls by physical coordinates.
    unsafe {
        SendMessageW(app.hwnd, WM_PAINT, 0, 0);
    }
    while let Some(e) = native::next() {
        app.event(e)?
    }
    Ok(())
}
fn press(a: &App, x: i32, y: i32) {
    let d = native::dpi(a.hwnd);
    unsafe {
        SendMessageW(
            a.hwnd,
            WM_LBUTTONUP,
            0,
            ((scale(d, y) << 16) | scale(d, x)) as isize,
        );
    }
}
fn click(a: &mut App, x: i32, y: i32) -> Result<()> {
    press(a, x, y);
    drive(a)
}

/// Real model row clicks in a separate offscreen window. Only an anonymous
/// HEAD may leave this process. No audio, account lookup or saved profile.
pub fn exercise_switch(args: Vec<PathBuf>) -> Result<()> {
    let expiry = args.len() == 3 && args[2].as_os_str() == "--expire";
    ensure!(
        args.len() == 2 || expiry,
        "Use --verify-switch <model-directory> <output-directory> [--expire]"
    );
    let sandbox = tempfile::tempdir()?;
    let window = native::create(true)?.context("Window registration failed")?;
    let runtime = std::env::current_exe()?
        .parent()
        .context("Runtime")?
        .to_owned();
    let host = Host::new(sandbox.path().join("check"), runtime);
    // On a diagnostic failure, release the private worker before temporary
    // fixtures can be cleaned up, just as on successful application Quit.
    struct Shutdown(Host);
    impl Drop for Shutdown {
        fn drop(&mut self) {
            let _ = self.0.shutdown();
        }
    }
    let _shutdown = Shutdown(host.clone());
    let s = Settings {
        model: Model::Turbo,
        language: "auto".into(),
        models_dir: args[0].to_string_lossy().to_string(),
        cloud_key: protect::store("synthetic-not-an-account")?,
        paste: false,
        clipboard: false,
        ..Default::default()
    };
    ensure!(host.model_file(&s).is_file(), "Missing Turbo model");
    let mut app = App::new(window, View::new(host, s, vec![], vec![]), false);
    app.verifying = true;
    app.hud = Some(crate::hud::Hud::transparent_check(window)?);
    app.v.installed.push(Model::Turbo);
    app.navigate(Page::Models(false))?;
    unsafe {
        ShowWindow(window, SW_SHOWNOACTIVATE);
    }
    drive(&mut app)?;
    let mut steps = Vec::new();
    let mut worker = None;
    for (model, y) in [
        (Model::Turbo, 305),
        (Model::Mai25, 305),
        (Model::Mai, 235),
        (Model::Turbo, 305),
    ] {
        let cloud = model.cloud();
        if app.v.page != Page::Models(cloud) {
            click(&mut app, if cloud { 190 } else { 70 }, 134)?;
        }
        ensure!(
            app.v.hit((100, y)) == Some(Act::Select(model)),
            "Wrong model target"
        );
        let start = Instant::now();
        press(&app, 100, y);
        let mut recording_frame = None;
        if model == Model::Mai25 {
            // Start the real display path before processing the asynchronous
            // network reply. No job is run, so there is no microphone, audio
            // upload, paste or volume mutation. Only a synthetic peak is fed.
            while let Some(e) = native::next() {
                app.event(e)?;
            }
            ensure!(
                app.v.loading && app.v.s.model == model,
                "No connecting phase"
            );
            let job = Job {
                input: Input::Mic(None),
                control: Arc::new(Control::default()),
                settings: app.v.s.clone(),
                mode: Mode::Dictation,
            };
            app.show_take(&job, false, None);
            app.paint_main()?;
            let frame = Canvas::new(W, H, native::dpi(window))?;
            let sample = || {
                frame.print_client(window);
                frame.region_fingerprint([223, 12, 88, 30])
            };
            let silent = sample();
            job.control.meter(&[27000; 160]);
            pump_until(&mut app, |a| {
                a.v.recording && a.v.levels.iter().any(|p| *p > 0.) && sample() != silent
            })?;
            recording_frame = Some(start.elapsed().as_millis() as u64);
            ensure!(
                app.v.page == Page::Models(true) && app.v.active,
                "Lost active cloud screen"
            );
        }
        pump_until(&mut app, |a| {
            a.v.s.model == model && !a.v.loading && (a.v.ready_ms.is_some() || a.v.warn)
        })?;
        let painted = start.elapsed().as_millis() as u64;
        if model == Model::Mai25 {
            ensure!(
                app.v.recording && app.v.active,
                "Connection reply clobbered recording"
            );
            app.cancel();
        }
        drive(&mut app)?;
        let settled = start.elapsed().as_millis() as u64;
        ensure!(
            app.v.s.model == model && !app.v.loading && !app.v.warn,
            "Switch failed: {}",
            app.v.status
        );
        let ms = app.v.ready_ms.context("Missing ready signal")?;
        let pid = app.v.host.worker_id().context("No local worker")?;
        ensure!(
            *worker.get_or_insert(pid) == pid,
            "Returning to Turbo reloaded the worker"
        );
        ensure!(app.retain_until.is_some() == cloud, "Wrong model retention");
        let step = serde_json::json!({"model":model,"engine":app.v.runtime,"readyMs":ms,"readyFrameMs":painted,"recordingFrameMs":recording_frame,"settledMs":settled,"worker":pid});
        println!("{step}");
        steps.push(step);
    }
    // A cached cloud completion can be sitting in the callback queue when
    // we switch again. Only the final local selection may own the badge.
    app.action(Act::Select(Model::Mai))?;
    app.action(Act::Select(Model::Mai25))?;
    app.action(Act::Select(Model::Turbo))?;
    drive(&mut app)?;
    ensure!(
        !app.v.s.model.cloud()
            && app.v.runtime != "Cloud"
            && app.v.ready_ms.is_some()
            && app.v.host.worker_id() == worker,
        "Stale model completion"
    );
    if expiry {
        let start = Instant::now();
        app.action(Act::Select(Model::Mai25))?;
        drive(&mut app)?;
        ensure!(app.v.host.worker_id() == worker, "Worker not retained");
        while app.retain_until.is_some() {
            let time_left = Duration::from_secs(95).saturating_sub(start.elapsed());
            ensure!(!time_left.is_zero(), "Retention never expired");
            unsafe {
                MsgWaitForMultipleObjectsEx(
                    0,
                    std::ptr::null(),
                    time_left.as_millis() as u32,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
            }
            pump_until(&mut app, |_| true)?;
        }
        pump_until(&mut app, |a| a.v.host.worker_id().is_none())?;
        let expired = start.elapsed().as_millis() as u64;
        ensure!(expired >= 90_000, "Local worker expired early");
        app.action(Act::Select(Model::Turbo))?;
        drive(&mut app)?;
        ensure!(
            app.v.host.worker_id().is_some() && app.v.host.worker_id() != worker,
            "No fresh local worker after expiry"
        );
        steps.push(serde_json::json!({"releasedMs":expired,"reloadMs":app.v.ready_ms,"worker":app.v.host.worker_id()}));
    }
    app.v.host.shutdown()?;
    std::fs::create_dir_all(&args[1])?;
    std::fs::write(
        args[1].join("switch.json"),
        serde_json::to_string_pretty(&steps)?,
    )?;
    Ok(())
}

/// Disposable offline session. No tray, microphone, global hotkey, clipboard or user profile.
pub fn exercise(args: Vec<PathBuf>) -> Result<()> {
    let full_turbo = args.len() == 4 && args[3].as_os_str() == "--turbo";
    let model = if full_turbo {
        Model::Turbo
    } else {
        Model::TurboLite
    };
    ensure!(
        args.len() == 3 || full_turbo,
        "Use --verify-flow <models-dir> <voice0.wav> <evidence directory> [--turbo]"
    );
    let scratch = tempfile::tempdir()?;
    let window = native::create(true)?.context("Window registration failed")?;
    let dir = scratch.path().join("test");
    let runtime = std::env::current_exe()?
        .parent()
        .context("Application directory")?
        .to_owned();
    let host = Host::new(dir.clone(), runtime);
    let settings = Settings {
        models_dir: args[0].to_string_lossy().to_string(),
        model,
        language: if full_turbo { "auto" } else { "en" }.into(),
        paste: false,
        clipboard: false,
        ..Default::default()
    };
    let mut app = App::new(window, View::new(host, settings, vec![], vec![]), false);
    app.verifying = true;
    std::fs::create_dir_all(&args[2])?;
    let samples = talkty_core::audio::read_wave(&std::fs::read(&args[1])?)?;
    ensure!(
        samples.len() <= 12 * 16000,
        "Use the supplied synthetic test clip"
    );
    app.navigate(Page::Home)?;
    unsafe {
        ShowWindow(window, SW_SHOWNOACTIVATE);
    }
    fn working_set() -> Result<usize> {
        use windows_sys::Win32::System::{
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            Threading::GetCurrentProcess,
        };
        let mut data = PROCESS_MEMORY_COUNTERS::default();
        let ok = unsafe {
            K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut data,
                size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            )
        };
        ensure!(ok != 0, "Memory counter unavailable");
        Ok(data.WorkingSetSize)
    }
    drive(&mut app)?;
    click(&mut app, 199, 78)?;
    ensure!(
        app.v.page == Page::Models(false),
        "Model tab failed, page={:?}, hit={:?}, status={}",
        app.v.page,
        app.v.hit((199, 78)),
        app.v.status
    );
    click(&mut app, 345, 78)?;
    ensure!(app.v.page == Page::Lexicon(Book::Hints), "Words tab failed");
    click(&mut app, 68, 564)?;
    ensure!(app.v.page == Page::Words, "Vocabulary tab failed");
    let terms = app.edits[0].text();
    unsafe {
        SetWindowTextW(
            app.edits[0].h,
            desktop::wide(&format!("Čakovec\r\n{terms}")).as_ptr(),
        );
    }
    click(&mut app, 466, 566)?;
    ensure!(
        store::load_settings(&dir)?
            .hints()
            .first()
            .is_some_and(|s| s == "Čakovec"),
        "Spelling hints were not saved"
    );
    click(&mut app, 80, 74)?;
    ensure!(app.v.page == Page::Home, "Home tab failed");
    // A restore must publish a live recording without a mouse move or
    // animation timer. Run only on the offscreen fixture, never a user's HWND.
    {
        app.v.motion.reduced = true;
        app.v.motion.to(0);
        let dpi = native::dpi(window);
        let before = Canvas::new(W, H, dpi)?;
        app.paint_main()?;
        before.print_client(window);
        native::hide(window);
        app.v.seconds = 3;
        app.v.recording = true;
        app.v.active = true;
        app.v.levels = [0.6; 32];
        app.event(native::Event {
            window,
            msg: native::OPEN,
            w: 0,
            l: 0,
        })?;
        let restored = Canvas::new(W, H, dpi)?;
        restored.print_client(window);
        let mut expected = Canvas::new(W, H, dpi)?;
        app.v.render(&mut expected);
        ensure!(
            !before.same_pixels(&restored) && restored.same_pixels(&expected),
            "Stale dashboard on restore before the next timer or mouse event"
        );
        restored.png(&args[2].join("restore.png"))?;
        // Simulate direct OS restoration, bypassing our tray handler. The
        // cached taskbar preview and the restored client must both be fresh.
        native::hide(window);
        app.v.recording = false;
        app.v.working = true;
        app.v.seconds = 4;
        app.note("Transcribing…", false);
        ensure!(
            native::dirty(),
            "Hidden state change failed to dirty the frame"
        );
        native::refresh_region(window, app.v.live_region(), |c| app.v.live_frame(c));
        app.event(native::Event {
            window,
            msg: native::FRAME,
            w: 0,
            l: 0,
        })?;
        let hidden = Canvas::new(W, H, dpi)?;
        hidden.print_client(window);
        app.v.render(&mut expected);
        ensure!(
            !hidden.same_pixels(&restored) && hidden.same_pixels(&expected),
            "Stale hidden preview"
        );
        unsafe {
            ShowWindow(window, SW_SHOWNOACTIVATE);
        }
        let shell_restore = Canvas::new(W, H, dpi)?;
        shell_restore.print_client(window);
        ensure!(
            shell_restore.same_pixels(&expected),
            "Stale client on shell restore"
        );
        shell_restore.png(&args[2].join("taskbar-restore.png"))?;
        app.v.working = false;
        app.v.recording = false;
        app.v.active = false;
        app.v.motion.preferences_changed();
        drive(&mut app)?;
    }
    let shell_bytes = working_set()?;
    let mut times = vec![];
    for round in 0..3 {
        let start = Instant::now();
        app.start(
            Input::Fixture(samples.clone()),
            Mode::Dictation,
            false,
            None,
        )?;
        if round == 0 {
            // The real worker is busy. UI navigation cannot wait on it.
            let d = native::dpi(app.hwnd);
            for (x, page) in [
                (199, Page::Models(false)),
                (345, Page::Lexicon(Book::Hints)),
                (451, Page::Settings),
                (80, Page::Home),
            ] {
                app.event(native::Event {
                    window: app.hwnd,
                    msg: WM_PAINT,
                    w: 0,
                    l: 0,
                })?;
                app.event(native::Event {
                    window: app.hwnd,
                    msg: WM_LBUTTONUP,
                    w: 0,
                    l: ((scale(d, 76) << 16) | scale(d, x)) as isize,
                })?;
                ensure!(
                    app.v.page == page && app.v.active,
                    "Mouse navigation during recognition failed"
                );
            }
            let draft = format!("Šibenik\r\nČakovec\r\n{terms}");
            for page in [
                Page::Models(true),
                Page::Words,
                Page::Settings,
                Page::Behavior,
                Page::Speed,
                Page::General,
                Page::Home,
            ] {
                app.action(Act::Go(page))?;
                ensure!(
                    app.v.page == page && app.v.active,
                    "Tab blocked while recognizing"
                );
                if page == Page::Words {
                    unsafe {
                        SetWindowTextW(app.edits[0].h, desktop::wide(&draft).as_ptr());
                    }
                }
            }
            app.action(Act::Go(Page::Words))?;
            ensure!(
                app.edits[0].text() == draft,
                "Tab change lost draft vocabulary"
            );
            app.action(Act::Apply)?;
            ensure!(
                app.v.s.hints().first().is_some_and(|s| s == "Šibenik")
                    && app
                        .session
                        .as_ref()
                        .unwrap()
                        .settings
                        .hints()
                        .first()
                        .is_some_and(|s| s == "Čakovec"),
                "Saving vocabulary changed a running take"
            );
            app.action(Act::Go(Page::Home))?;
            app.action(Act::Toggle(Toggle::Duck))?;
            ensure!(
                app.session.as_ref().unwrap().settings.duck != app.v.s.duck,
                "In-flight options changed"
            );
            app.action(Act::Select(Model::Mai))?;
            ensure!(app.v.s.model == model, "Changed the active model");
        }
        drive(&mut app)?;
        times.push(start.elapsed().as_millis());
        ensure!(!app.v.warn, "{}", app.v.status);
    }
    let loaded = store::history(&dir)?;
    ensure!(
        loaded.len() == 3
            && loaded
                .iter()
                .all(|e| e.text.to_lowercase().contains("do not publish")
                    && e.text.contains("Friday")),
        "History or instruction mismatch"
    );
    unsafe {
        SetWindowTextW(app.edits[0].h, desktop::wide("Friday").as_ptr());
    }
    drive(&mut app)?;
    ensure!(app.v.query == "Friday", "History search failed");
    app.v.selected = Some(0);
    app.v.move_result(1);
    ensure!(app.v.selected == Some(1), "Next history result failed");
    app.v.move_result(-1);
    ensure!(app.v.selected == Some(0), "Previous history result failed");
    click(&mut app, 442, 258)?;
    ensure!(store::history(&dir)?[0].pinned, "Pin did not persist");
    click(&mut app, 465, 201)?;
    ensure!(
        app.v.pins_only && app.v.filtered() == [0],
        "Star filter mismatch"
    );
    click(&mut app, 465, 201)?;
    ensure!(
        !app.v.pins_only && app.v.filtered().len() == 3,
        "Did not restore search"
    );
    click(&mut app, 136, 256)?;
    ensure!(app.v.page == Page::Detail(0), "Opening history failed");
    let phrase = app.edits[0].text();
    let pos = phrase
        .find("Friday")
        .context("Missing selected test word")?;
    let index = phrase[..pos].encode_utf16().count();
    unsafe {
        SendMessageW(
            app.edits[0].h,
            windows_sys::Win32::UI::Controls::EM_SETSEL,
            index,
            (index + 6) as isize,
        );
    }
    click(&mut app, 375, 564)?;
    ensure!(
        app.v.page == Page::Spell && app.edits[0].text() == "Friday",
        "Selection was not carried to spelling"
    );
    app.find_history()?;
    drive(&mut app)?;
    ensure!(
        app.v.page == Page::Home && app.v.query == "Friday",
        "Search was reset"
    );

    let mut canvas = Canvas::new(W, H, native::dpi(window))?;
    app.v.render(&mut canvas);
    native::dump(&canvas, &app.edits, &args[2].join("flow.png"))?;
    let mut journal = store::Journal::new(
        &dir,
        &store::Meta {
            language: "en".into(),
            ..Default::default()
        },
    )?;
    for block in samples.chunks(16000) {
        journal.push(block)?
    }
    journal.finish()?;
    app.v.retries = store::retries(&dir)?;
    drive(&mut app)?;
    click(&mut app, 482, 200)?;
    ensure!(app.v.page == Page::Retry, "Retry navigation failed");
    click(&mut app, 382, 224)?;
    ensure!(
        store::retries(&dir)?.is_empty() && store::history(&dir)?.len() == 4,
        "Retry was not retired following durable history"
    );
    app.start(
        Input::Fixture(samples.clone()),
        Mode::Dictation,
        false,
        None,
    )?;
    app.cancel();
    drive(&mut app)?;
    ensure!(
        app.v.status == "Cancelled" && store::history(&dir)?.len() == 4,
        "Cancelled result escaped"
    );
    app.start(
        Input::Fixture(samples.clone()),
        Mode::Dictation,
        false,
        None,
    )?;
    app.cancel();
    app.action(Act::Go(Page::Detail(1)))?;
    let opened_id = app.v.history[1].id.clone();
    app.start(Input::Fixture(samples), Mode::Dictation, false, None)?;
    drive(&mut app)?;
    ensure!(
        app.v.page == Page::Detail(2) && app.v.history[2].id == opened_id,
        "A new result replaced the open transcript"
    );
    ensure!(
        store::history(&dir)?.len() == 5 && app.jobs == 0,
        "Stale completion interfered with next recording"
    );
    click(&mut app, 335, 74)?;
    ensure!(app.v.page == Page::Lexicon(Book::Hints), "Missing Words");
    unsafe {
        SetWindowTextW(app.edits[0].h, desktop::wide("StudioName").as_ptr());
    }
    drive(&mut app)?;
    click(&mut app, 491, 193)?;
    let saved = store::load_settings(&dir)?;
    ensure!(
        saved.prompt().starts_with("StudioName")
            && saved.cloud_terms(Model::Mai)[0] == "StudioName",
        "Personal hint did not reach both budgets"
    );
    click(&mut app, 166, 135)?;
    ensure!(
        app.v.page == Page::Lexicon(Book::Rules),
        "No replacement editor"
    );
    unsafe {
        SetWindowTextW(app.edits[0].h, desktop::wide("replace me").as_ptr());
        SetWindowTextW(app.edits[1].h, desktop::wide("ExactCase").as_ptr());
    }
    drive(&mut app)?;
    click(&mut app, 493, 191)?;
    let saved = store::load_settings(&dir)?;
    ensure!(
        talkty_core::text::Replacements::new(&saved.dictionary).apply("Replace me".into())
            == "ExactCase"
            && !saved.hints().contains(&"ExactCase".to_string()),
        "Replacement not local or wrong case"
    );
    click(&mut app, 280, 130)?;
    ensure!(
        app.v.page == Page::Lexicon(Book::Learned),
        "Learning controls unavailable"
    );
    click(&mut app, 491, 189)?;
    ensure!(
        !store::load_settings(&dir)?.learn,
        "Private learning toggle did not persist"
    );
    click(&mut app, 491, 189)?;
    ensure!(
        store::load_settings(&dir)?.learn,
        "Failed to re-enable learning"
    );
    ensure!(
        loaded.iter().take(3).any(
            |e| e.timing.as_ref().is_some_and(|t| t.response_ms.is_none()
                && t.requests == 0
                && t.recognition_wait_ms > 0)
        ),
        "Missing encrypted local timing"
    );
    let report = serde_json::json!({"timings":store::timing_report(&loaded),"restored":["tray","taskbar"],"vocabulary":["personal","rules","learning"],"shell_bytes":shell_bytes,"shell_after_bytes":working_set()?,"flow_ms":times,"durable_history":5,"cancelled":2,"retried":1,"model":model,"language":app.v.s.language,"first":loaded[0].text});
    std::fs::write(
        args[2].join("flow.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    app.edits.clear();
    app.v.host.shutdown()
}

fn can_during_take(a: Act, p: Page) -> bool {
    match a {
        Act::Go(_)
        | Act::Hide
        | Act::Minimize
        | Act::Copy(..)
        | Act::Pin(_)
        | Act::Pins
        | Act::Find
        | Act::ClearQuery
        | Act::SaveWord
        | Act::ShowDefaults
        | Act::AddSuggestion(_)
        | Act::EditWord(_)
        | Act::ClearWord
        | Act::Scroll(_)
        | Act::Cancel
        | Act::Record
        | Act::Status
        | Act::Privacy
        | Act::Paused
        | Act::Cursor
        | Act::Destination(_)
        | Act::CheckVersion
        | Act::Reset => true,
        Act::Apply => matches!(p, Page::Words | Page::Spell | Page::Help | Page::Cloud),
        Act::Toggle(t) => !matches!(t, Toggle::Hold | Toggle::PasteLast),
        Act::Choose(kind) => !matches!(kind, Choice::Lang | Choice::Engine),
        _ => false,
    }
}
#[cfg(test)]
mod activity_tests {
    use super::*;
    #[test]
    fn browsing_is_available_when_busy() {
        for page in [
            Page::Home,
            Page::Models(false),
            Page::Models(true),
            Page::Words,
            Page::Lexicon(Book::Hints),
            Page::Lexicon(Book::Rules),
            Page::Lexicon(Book::Learned),
            Page::Settings,
            Page::Detail(1),
            Page::Audio,
            Page::Speed,
            Page::General,
        ] {
            assert!(can_during_take(Act::Go(page), Page::Home));
            assert!(!can_during_take(Act::Select(Model::Mai), page));
            assert!(!can_during_take(Act::Import, page));
        }
        assert!(can_during_take(Act::Apply, Page::Words));
    }
}

fn newer_version(remote: &str) -> Option<bool> {
    let numeric = |s: &str| -> Option<[u32; 3]> {
        s.split('.')
            .map(str::parse::<u32>)
            .collect::<Result<Vec<_>, _>>()
            .ok()?
            .try_into()
            .ok()
    };
    Some(numeric(remote)? > numeric(env!("CARGO_PKG_VERSION"))?)
}
#[cfg(test)]
mod update_tests {
    use super::*;
    #[test]
    fn same_older_and_malformed_versions_never_offer_an_update() {
        assert_eq!(newer_version(env!("CARGO_PKG_VERSION")), Some(false));
        assert_eq!(newer_version("1.6.1"), Some(false));
        assert_eq!(newer_version("99.10.0"), Some(true));
        for v in ["2.0", "9.0.0.1", "3.0.0-beta.1", "latest", ""] {
            assert_eq!(newer_version(v), None);
        }
    }
}
