//! Output only. Keep the Windows endpoint ready on its own COM thread.
//! The recording path queues a single write before opening the microphone.
//! Release follows the WASAPI reader, never the network or UI.
use super::{Apartment, devices, take_string};
use anyhow::{Context, Result, ensure};
use std::{
    ptr::null,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Media::Audio::{Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, eConsole, eRender},
    System::Com::CLSCTX_ALL,
};

trait Volume {
    fn level(&self) -> Result<f32>;
    fn set(&self, value: f32) -> Result<()>;
}
impl Volume for IAudioEndpointVolume {
    fn level(&self) -> Result<f32> {
        Ok(unsafe { self.GetMasterVolumeLevelScalar()? })
    }
    fn set(&self, value: f32) -> Result<()> {
        unsafe {
            self.SetMasterVolumeLevelScalar(value, null())?;
        }
        Ok(())
    }
}
#[derive(Default)]
struct Output {
    devices: Option<IMMDeviceEnumerator>,
    cached: Option<(String, IAudioEndpointVolume)>,
}
impl Output {
    fn current(&mut self) -> Result<(String, IAudioEndpointVolume)> {
        if self.devices.is_none() {
            self.devices = Some(devices()?);
        }
        // Check the current default on every take. Never reuse yesterday's
        // volume or send writes to a disconnected pair of headphones.
        unsafe {
            let output = self
                .devices
                .as_ref()
                .unwrap()
                .GetDefaultAudioEndpoint(eRender, eConsole)?;
            let id = take_string(output.GetId()?)?;
            if let Some((cached, vol)) = &self.cached
                && *cached == id
            {
                return Ok((id, vol.clone()));
            }
            let vol: IAudioEndpointVolume = output.Activate(CLSCTX_ALL, None)?;
            self.cached = Some((id.clone(), vol.clone()));
            Ok((id, vol))
        }
    }
}

type Token = Arc<AtomicBool>;
const EPSILON: f32 = 0.002;
const STEPS: u8 = 5;
#[derive(Clone, Copy, Debug)]
pub struct Reading {
    pub original: f32,
    pub applied: f32,
    pub elapsed: Duration,
}
pub type Receipt = mpsc::Receiver<Result<Reading>>;
struct Request {
    token: Token,
    level: u8,
    start: Instant,
    ready: mpsc::Sender<Result<Reading>>,
}
enum Command {
    Begin(Request),
    Release(Token),
    Flush(mpsc::Sender<()>),
    Exit,
}

/// A lease may move into the microphone thread. A failed open, cancellation,
/// normal Stop and early return all release it through the same path.
pub struct Lease {
    stop: Restore,
    receipt: Option<Receipt>,
}
/// Stop can arrive before WASAPI has even finished opening. Both the UI
/// and the capture thread can release the same lease exactly once.
#[derive(Clone)]
pub struct Restore {
    token: Token,
    tx: mpsc::Sender<Command>,
}
impl Restore {
    pub fn now(&self) {
        if !self.token.swap(true, Ordering::AcqRel) {
            let _ = self.tx.send(Command::Release(self.token.clone()));
        }
    }
}
impl Lease {
    pub fn restore(&self) -> Restore {
        self.stop.clone()
    }
    pub fn receipt(&mut self) -> Option<Receipt> {
        self.receipt.take()
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.stop.now();
    }
}

struct Reduction<V: Volume> {
    output: V,
    endpoint: String,
    original: f32,
    applied: f32,
    owner: Token,
    steps: u8,
}
impl<V: Volume> Reduction<V> {
    fn update(&mut self, value: f32) -> Result<bool> {
        if (self.output.level()? - self.applied).abs() > EPSILON {
            return Ok(false);
        }
        self.output.set(value)?;
        self.applied = value;
        // The driver can round a scalar. A concurrent user edit wins.
        let actual = self.output.level()?;
        if (actual - value).abs() > EPSILON {
            return Ok(false);
        }
        self.applied = actual;
        Ok(true)
    }
    fn restore(&mut self) -> Result<bool> {
        let target = if self.steps <= 1 {
            self.original
        } else {
            self.applied + (self.original - self.applied) / self.steps as f32
        };
        if !self.update(target)? {
            return Ok(false);
        }
        self.steps = self.steps.saturating_sub(1);
        Ok(self.steps > 0)
    }
    fn restore_now(&mut self) {
        self.steps = 1;
        let _ = self.restore();
    }
}
struct Mixer<V: Volume> {
    active: Option<Reduction<V>>,
}
impl<V: Volume> Mixer<V> {
    fn begin(&mut self, id: String, volume: V, req: &Request) -> Result<Reading> {
        ensure!(
            !req.token.load(Ordering::Acquire),
            "Recording already ended"
        );
        if self.active.as_ref().is_some_and(|s| s.endpoint != id)
            && let Some(mut old) = self.active.take()
        {
            old.restore_now();
        }
        let current = volume.level()?;
        let original = self
            .active
            .as_ref()
            .filter(|s| (s.applied - current).abs() <= EPSILON)
            .map_or(current, |s| s.original);
        let target = original * f32::from(req.level.min(100)) / 100.;
        ensure!(
            !req.token.load(Ordering::Acquire),
            "Recording already ended"
        );
        let mut state = Reduction {
            output: volume,
            endpoint: id,
            original,
            applied: current,
            owner: req.token.clone(),
            steps: 0,
        };
        if original <= 0.01 || req.level >= 100 {
            if let Some(mut old) = self.active.take() {
                old.restore_now();
            }
            return Ok(Reading {
                original,
                applied: original,
                elapsed: req.start.elapsed(),
            });
        }
        // An overlapping recording takes over the same baseline. An old
        // release message may arrive later and must never unduck its successor.
        if (target - current).abs() > EPSILON {
            match state.update(target) {
                Ok(true) => {}
                Ok(false) => {
                    self.active = None;
                    anyhow::bail!("Volume changed externally");
                }
                Err(e) => {
                    state.restore_now();
                    return Err(e);
                }
            }
        }
        let reading = Reading {
            original,
            applied: state.applied,
            elapsed: req.start.elapsed(),
        };
        self.active = Some(state);
        Ok(reading)
    }
    fn release(&mut self, token: &Token) {
        if let Some(s) = &mut self.active
            && Arc::ptr_eq(&s.owner, token)
        {
            s.steps = STEPS;
        }
    }
    fn restoring(&self) -> bool {
        self.active.as_ref().is_some_and(|s| s.steps > 0)
    }
    fn advance(&mut self) {
        if let Some(mut state) = self.active.take() {
            match state.restore() {
                Ok(true) => self.active = Some(state),
                Ok(false) => {}
                Err(_) => state.restore_now(),
            }
        }
    }
}
impl<V: Volume> Drop for Mixer<V> {
    fn drop(&mut self) {
        if let Some(ref mut state) = self.active {
            state.restore_now();
        }
    }
}

pub struct Playback {
    tx: mpsc::Sender<Command>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Playback {
    pub fn start() -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let handle = thread::Builder::new()
            .name("talkty-playback".into())
            .spawn(move || {
                let Ok(_apartment) = Apartment::new() else {
                    return;
                };
                let mut output = Output::default();
                let _ = output.current();
                let mut mixer = Mixer { active: None };
                let mut idle = Vec::<mpsc::Sender<()>>::new();
                loop {
                    if mixer.active.is_none() {
                        for reply in idle.drain(..) {
                            let _ = reply.send(());
                        }
                    }
                    // Restore smoothly. A new Start interrupts the ramp immediately.
                    let cmd = if mixer.restoring() {
                        match rx.recv_timeout(Duration::from_millis(10)) {
                            Ok(msg) => msg,
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                mixer.advance();
                                continue;
                            }
                        }
                    } else {
                        let Ok(msg) = rx.recv() else {
                            break;
                        };
                        msg
                    };
                    match cmd {
                        Command::Begin(req) => {
                            let result = output
                                .current()
                                .and_then(|(id, vol)| mixer.begin(id, vol, &req));
                            if result.is_err() {
                                output = Output::default();
                            }
                            let _ = req.ready.send(result);
                        }
                        Command::Release(token) => mixer.release(&token),
                        Command::Flush(reply) => idle.push(reply),
                        Command::Exit => break,
                    }
                }
            })?;
        Ok(Self {
            tx,
            thread: Some(handle),
        })
    }
    pub fn lower(&self, level: u8) -> Result<Lease> {
        let start = Instant::now();
        let token = Token::default();
        let (ready, rx) = mpsc::channel();
        self.tx
            .send(Command::Begin(Request {
                token: token.clone(),
                level,
                start,
                ready,
            }))
            .context("Playback worker unavailable")?;
        Ok(Lease {
            stop: Restore {
                token,
                tx: self.tx.clone(),
            },
            receipt: Some(rx),
        })
    }
    /// A diagnostic barrier. No recording or UI operation waits on a ramp.
    pub fn when_idle(&self) -> Result<()> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Command::Flush(tx))
            .context("Playback worker unavailable")?;
        rx.recv_timeout(Duration::from_secs(3))
            .context("Playback busy")?;
        Ok(())
    }
}
impl Drop for Playback {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Exit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    #[derive(Clone)]
    struct Fake(Rc<RefCell<(f32, Vec<f32>)>>);
    impl Volume for Fake {
        fn level(&self) -> Result<f32> {
            Ok(self.0.borrow().0)
        }
        fn set(&self, value: f32) -> Result<()> {
            let mut data = self.0.borrow_mut();
            data.0 = value;
            data.1.push(value);
            Ok(())
        }
    }
    fn setup() -> (Fake, Mixer<Fake>, Request) {
        (
            Fake(Rc::new(RefCell::new((0.6, vec![])))),
            Mixer { active: None },
            request(),
        )
    }
    fn request() -> Request {
        Request {
            token: Token::default(),
            level: 30,
            start: Instant::now(),
            ready: mpsc::channel().0,
        }
    }
    #[test]
    fn immediate_stop_and_reader_cleanup_release_once() {
        let (tx, rx) = mpsc::channel();
        let lease = Lease {
            stop: Restore {
                token: Token::default(),
                tx,
            },
            receipt: None,
        };
        let on_stop = lease.restore();
        on_stop.now();
        drop(lease);
        assert!(on_stop.token.load(Ordering::Acquire));
        assert!(matches!(rx.try_recv(), Ok(Command::Release(_))));
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn one_write_then_smooth_return() {
        let (v, mut mixer, r) = setup();
        let level = mixer.begin("speakers".into(), v.clone(), &r).unwrap();
        assert!((level.applied - 0.18).abs() < 0.0001);
        assert_eq!(v.0.borrow().1.len(), 1);
        mixer.release(&r.token);
        for _ in 0..STEPS {
            mixer.advance();
        }
        assert!(mixer.active.is_none());
        let data = v.0.borrow();
        assert_eq!(data.0, 0.6);
        assert!(data.1.windows(2).all(|p| p[0] < p[1]));
    }
    #[test]
    fn new_take_preempts_release_without_compounding() {
        let (v, mut mixer, r) = setup();
        mixer.begin("speakers".into(), v.clone(), &r).unwrap();
        mixer.release(&r.token);
        mixer.advance();
        let b = request();
        let result = mixer.begin("speakers".into(), v.clone(), &b).unwrap();
        assert!((result.applied - 0.18).abs() < 0.0001);
        mixer.release(&r.token);
        assert!(!mixer.restoring());
        drop(mixer);
        assert_eq!(v.level().unwrap(), 0.6);
    }
    #[test]
    fn manual_adjustment_wins_even_during_release() {
        let (v, mut mixer, r) = setup();
        mixer.begin("speakers".into(), v.clone(), &r).unwrap();
        mixer.release(&r.token);
        mixer.advance();
        v.set(0.39).unwrap();
        mixer.advance();
        drop(mixer);
        assert_eq!(v.level().unwrap(), 0.39);
    }
    #[test]
    fn release_before_worker_wakes_never_ducks() {
        let (v, mut mixer, r) = setup();
        r.token.store(true, Ordering::Release);
        assert!(mixer.begin("speakers".into(), v.clone(), &r).is_err());
        assert!(v.0.borrow().1.is_empty());
    }
    #[test]
    fn new_endpoint_preserves_each_devices_own_level() {
        let (v, mut mixer, r) = setup();
        let (other, _, b) = setup();
        other.set(0.85).unwrap();
        mixer.begin("speakers".into(), v.clone(), &r).unwrap();
        mixer.begin("headphones".into(), other.clone(), &b).unwrap();
        assert_eq!(v.level().unwrap(), 0.6);
        assert!((other.level().unwrap() - 0.255).abs() < 0.0001);
        drop(mixer);
        assert_eq!(other.level().unwrap(), 0.85);
    }
}
