//! Own the layered HWND, meter and frame clock on a dedicated message thread.
//! A modal loop, busy dashboard, or occluded parent must never freeze the HUD.
use crate::{icons::Mark, motion::Motion, native, paint::*, view::Capsule};
use anyhow::{Context, Result, ensure};
use std::{
    ptr::{null, null_mut},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use talkty_core::take::Control;
use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};

// The default Windows wait granularity can turn a 16 ms interval into
// 31 ms. Use a thread-local one-shot clock. No system timer policy changes.
struct FrameClock(windows_sys::Win32::Foundation::HANDLE);
impl FrameClock {
    fn new() -> Self {
        use windows_sys::Win32::System::Threading::*;
        Self(unsafe {
            CreateWaitableTimerExW(
                null(),
                null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE,
            )
        })
    }
    fn wait(&self, next: Option<Instant>) -> u32 {
        use windows_sys::Win32::System::Threading::SetWaitableTimer;
        let mut ms = u32::MAX;
        if let Some(next) = next {
            let time = next.saturating_duration_since(Instant::now());
            if !self.0.is_null() && !time.is_zero() {
                let relative = -(time.as_nanos().div_ceil(100) as i64);
                if unsafe { SetWaitableTimer(self.0, &relative, 0, None, null(), 0) } != 0 {
                    return unsafe {
                        MsgWaitForMultipleObjectsEx(
                            1,
                            &self.0,
                            u32::MAX,
                            QS_ALLINPUT,
                            MWMO_INPUTAVAILABLE,
                        )
                    };
                }
            }
            ms = time.as_micros().div_ceil(1000) as u32;
        }
        unsafe { MsgWaitForMultipleObjectsEx(0, null(), ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE) }
    }
}
impl Drop for FrameClock {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

type Warning = Option<(Mark, &'static str)>;
enum Command {
    Start(Arc<Control>, Instant, bool, bool),
    Processing,
    Finish(Warning),
    Exit,
}
#[derive(Default)]
struct Feed {
    pending: bool,
    levels: [f32; 32],
    error: Option<String>,
}
type Shared = Arc<Mutex<Feed>>;

pub struct Hud {
    window: isize,
    tx: mpsc::Sender<Command>,
    thread: Option<thread::JoinHandle<()>>,
    feed: Shared,
}
impl Hud {
    pub fn transparent_check(main: HWND) -> Result<Self> {
        Self::spawn(main, Some(mpsc::channel().0))
    }
    pub fn open(main: HWND) -> Result<Self> {
        Self::spawn(main, None)
    }
    fn spawn(main: HWND, trace: Option<mpsc::Sender<Sample>>) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let (ready, init) = mpsc::sync_channel(1);
        let target = main as isize;
        let feed = Shared::default();
        let out = feed.clone();
        let thread = thread::Builder::new()
            .name("talkty-meter".into())
            .spawn(move || {
                let hwnd = match native::overlay_window(trace.is_some()) {
                    Ok(w) => w,
                    Err(e) => {
                        let _ = ready.send(Err(e));
                        return;
                    }
                };
                if ready.send(Ok(hwnd as isize)).is_ok() {
                    let mut display = Display::new(hwnd, target as HWND, out, trace);
                    display.run(rx);
                }
                unsafe {
                    DestroyWindow(hwnd);
                }
            })?;
        let window = init.recv().context("Meter thread unavailable")??;
        Ok(Self {
            window,
            tx,
            thread: Some(thread),
            feed,
        })
    }
    fn send(&self, command: Command) {
        if self.tx.send(command).is_ok() {
            unsafe {
                PostMessageW(self.window as HWND, WM_NULL, 0, 0);
            }
        }
    }
    pub fn start(&self, ctl: Arc<Control>, started: Instant, live: bool, near: bool) {
        self.send(Command::Start(ctl, started, live, near))
    }
    pub fn processing(&self) {
        self.send(Command::Processing);
    }
    pub fn finish(&self, warning: Warning) {
        self.send(Command::Finish(warning));
    }
    pub fn read(&self) -> ([f32; 32], Option<String>) {
        let mut feed = self.feed.lock().unwrap_or_else(|e| e.into_inner());
        feed.pending = false;
        (feed.levels, feed.error.take())
    }
}
impl Drop for Hud {
    fn drop(&mut self) {
        self.send(Command::Exit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Sample {
    recording: bool,
    seconds: u64,
    peak: f32,
    pixels: u64,
}
struct Display {
    hwnd: HWND,
    main: HWND,
    out: Shared,
    motion: Motion,
    canvas: Option<Canvas>,
    at: Option<native::Placement>,
    near: bool,
    next_position: Instant,
    next_pulse: Instant,
    started: Instant,
    control: Option<Arc<Control>>,
    levels: [f32; 32],
    seconds: u64,
    active: bool,
    hide_at: Option<Instant>,
    warning: Warning,
    fading: bool,
    trace: Option<mpsc::Sender<Sample>>,
}
impl Display {
    fn new(hwnd: HWND, main: HWND, out: Shared, trace: Option<mpsc::Sender<Sample>>) -> Self {
        let now = Instant::now();
        let mut motion = Motion::default();
        if trace.is_some() {
            motion.reduced = false;
        }
        Self {
            hwnd,
            main,
            out,
            motion,
            canvas: None,
            at: None,
            near: false,
            next_position: now,
            next_pulse: now,
            started: now,
            control: None,
            levels: [0.; 32],
            seconds: 0,
            active: false,
            hide_at: None,
            warning: None,
            fading: false,
            trace,
        }
    }
    fn command(&mut self, msg: Command) -> bool {
        let now = Instant::now();
        match msg {
            Command::Start(ctl, started, live, near) => {
                self.hide_at = None;
                self.fading = false;
                self.warning = None;
                self.active = true;
                self.motion.reset_take();
                self.seconds = 0;
                self.levels.fill(0.);
                self.started = started;
                self.near = near;
                self.next_position = now;
                self.next_pulse = now;
                self.control = live.then_some(ctl);
                if !live {
                    self.motion.start_processing();
                }
            }
            Command::Processing if self.active => {
                if self.control.take().is_some() {
                    self.seconds = self.started.elapsed().as_secs();
                }
                self.motion.start_processing();
            }
            Command::Processing => {}
            Command::Finish(warning) => {
                self.control = None;
                self.fading = warning.is_none() && self.active;
                self.active = false;
                self.warning = warning;
                let ms = if warning.is_some() {
                    3800
                } else if self.at.is_none() {
                    600
                } else if self.motion.reduced {
                    0
                } else {
                    140
                };
                self.hide_at = Some(now + Duration::from_millis(ms));
            }
            Command::Exit => return false,
        }
        true
    }
    fn pulse(&mut self, error: Option<String>) {
        let mut out = self.out.lock().unwrap_or_else(|e| e.into_inner());
        out.levels = self.levels;
        if error.is_some() {
            out.error = error;
        }
        if !out.pending {
            out.pending = unsafe { PostMessageW(self.main, native::PULSE, 0, 0) } != 0;
        }
    }
    fn draw(&mut self, now: Instant) -> Result<()> {
        self.motion.frame();
        if let Some(ctl) = &self.control {
            self.seconds = self.started.elapsed().as_secs();
            self.levels.rotate_left(1);
            self.levels[31] = self.motion.amplitude(ctl.peak());
        }
        let at = match self.at {
            Some(at) if now < self.next_position => at,
            previous => {
                self.next_position = now + Duration::from_millis(48);
                native::placement(self.near, previous)
            }
        };
        if self.canvas.as_ref().is_none_or(|c| !c.at_dpi(at.dpi)) {
            self.canvas = Some(Canvas::new(PILL_W, PILL_H, at.dpi)?);
        }
        let canvas = self.canvas.as_mut().unwrap();
        let recording = self.control.is_some();
        let fade = self
            .hide_at
            .filter(|_| self.warning.is_none() && !self.motion.reduced);
        let opacity = fade.map_or(255, |until| {
            let t = (until.saturating_duration_since(now).as_secs_f32() / 0.14).min(1.);
            (t * t * (3. - 2. * t) * 255.) as u8
        });
        // Rebuild pixels before each update. show_layer premultiplies them.
        Capsule {
            recording,
            working: (self.active && !recording) || self.fading,
            seconds: self.seconds,
            levels: &self.levels,
            motion: &self.motion,
            warning: self.warning,
        }
        .overlay(canvas);
        canvas.show_layer(
            self.hwnd,
            at.x,
            at.y,
            if self.trace.is_some() { 0 } else { opacity },
        )?;
        if self.at != Some(at) {
            let flags =
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW;
            ensure!(
                unsafe { SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags) } != 0,
                "Overlay placement failed"
            );
        }
        self.at = Some(at);
        if let Some(trace) = &self.trace {
            let _ = trace.send(Sample {
                recording,
                seconds: self.seconds,
                peak: self.levels[31],
                pixels: canvas.fingerprint(),
            });
        }
        if self.active && now >= self.next_pulse {
            self.pulse(None);
            self.next_pulse = now + Duration::from_millis(28);
        }
        Ok(())
    }

    fn run(&mut self, rx: mpsc::Receiver<Command>) {
        let mut due = Instant::now();
        let clock = FrameClock::new();
        loop {
            let state = clock.wait((self.active || self.hide_at.is_some()).then_some(due));
            if state == windows_sys::Win32::Foundation::WAIT_FAILED {
                self.pulse(Some("Overlay message loop failed".into()));
                break;
            }
            unsafe {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if m.message == WM_QUIT {
                        return;
                    }
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
            while let Some(e) = native::next() {
                if e.msg == WM_SETTINGCHANGE {
                    self.motion.preferences_changed();
                }
            }
            for msg in rx.try_iter() {
                if !self.command(msg) {
                    return;
                }
                due = Instant::now();
            }
            let now = Instant::now();
            if self.hide_at.is_some_and(|t| t <= now) {
                native::hide(self.hwnd);
                self.hide_at = None;
                self.at = None;
            }
            if now < due || (!self.active && self.hide_at.is_none()) {
                continue;
            }
            if let Err(e) = self.draw(now) {
                self.pulse(Some(e.to_string()));
                native::hide(self.hwnd);
                self.at = None;
                self.hide_at = None;
                self.active = false;
                self.control = None;
                continue;
            }
            due = if self.warning.is_some() {
                self.hide_at.unwrap_or(now)
            } else {
                now + Duration::from_micros(16667)
            };
        }
    }
}

/// A real NOACTIVATE layered HWND at alpha zero. Deliberately leave the
/// dashboard message queue completely unpumped while it records and decodes.
pub fn verify(main: HWND) -> Result<()> {
    let (tx, rx) = mpsc::channel();
    let hud = Hud::spawn(main, Some(tx))?;
    let ctl = Arc::new(Control::default());
    let start = Instant::now();
    hud.start(ctl.clone(), start, true, false);
    let next = || {
        rx.recv_timeout(Duration::from_secs(4).saturating_sub(start.elapsed()))
            .context("Overlay stalled with the dashboard blocked")
    };
    let silent = next()?;
    ensure!(
        silent.recording && silent.peak == 0.,
        "Missing silent start"
    );
    ctl.meter(&[27000; 160]);
    let mut heard = false;
    let mut frames = 1;
    loop {
        let frame = next()?;
        frames += 1;
        ensure!(frame.recording, "Unexpected end of take");
        heard |= frame.peak > 0. && frame.pixels != silent.pixels;
        if frame.seconds >= 1 {
            break;
        }
    }
    ensure!(heard && frames > 2, "Audio meter stuck");
    hud.processing();
    let first = loop {
        let f = next()?;
        if !f.recording {
            break f.pixels;
        }
    };
    loop {
        if next()?.pixels != first {
            break;
        }
    }
    let (_, error) = hud.read();
    ensure!(error.is_none(), "Meter failed: {error:?}");
    ensure!(
        unsafe { GetForegroundWindow() } != hud.window as HWND,
        "Meter took focus"
    );
    println!(
        "Independent overlay: {frames} frames into second one, mic level, clock and busy pixels changed."
    );
    hud.finish(None);
    Ok(())
}
