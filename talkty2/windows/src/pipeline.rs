mod stream;
use crate::{
    capture, protect,
    store::{self, Entry, Journal, Location, Meta, Retry},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use talkty_core::{
    Model, Settings,
    audio::{self, RATE},
    take::{Candidate, Control, Decision, Pauses},
    text,
};
use talkty_engine::{
    cloud,
    worker::{Hints, Plan, Pool},
};

#[derive(Clone)]
pub struct Host {
    pub dir: PathBuf,
    pub root: PathBuf,
    pool: Arc<Mutex<Pool>>,
    epoch: Arc<AtomicU64>,
}
pub enum Input {
    Mic(Option<capture::playback::Lease>),
    Retry(Retry),
    Fixture(Vec<i16>),
    PacedFixture(Vec<i16>),
    Test,
}
#[derive(Clone)]
pub enum Mode {
    Dictation,
    Draft(serde_json::Value),
}
pub struct Job {
    pub settings: Settings,
    pub mode: Mode,
    pub control: Arc<Control>,
    pub input: Input,
}
pub enum Progress {
    Listening,
    Decoding,
    Refining,
    FirstSegment(String),
}
pub struct Outcome {
    pub entry: Option<Entry>,
    pub retry: Option<Retry>,
    pub retain: bool,
    pub message: String,
    pub cancelled: bool,
}
impl Outcome {
    fn failed(message: String, retry: Option<Retry>) -> Self {
        Self {
            entry: None,
            retry,
            retain: true,
            message,
            cancelled: false,
        }
    }
}
struct Recognition {
    raw: String,
    model: Model,
    language: Option<String>,
    response_ms: Option<u64>,
    encode_ms: Option<u64>,
    requests: u8,
}
type Early = Candidate<mpsc::Receiver<Result<Recognition>>>;
#[derive(Default)]
struct Take {
    samples: Vec<i16>,
    early: Option<Early>,
    stream: stream::Stream,
    retry: Option<Retry>,
    replay: bool,
    gap: bool,
    duck_ms: Option<u64>,
}
impl Drop for Take {
    fn drop(&mut self) {
        if let Some(c) = &self.early {
            c.cancel()
        }
    }
}
fn streaming(s: &Settings) -> bool {
    s.early && !s.beam && s.model == Model::TurboLite
}

fn decoder_prompt(s: &Settings) -> String {
    let mut prompt = s.prompt();
    if s.model == Model::TurboLite && s.vocabulary && matches!(s.language.as_str(), "en" | "auto") {
        for name in ["Hephaestus", "Talkty", "PostgreSQL", "SwiftUI", "Hetzner"] {
            if !prompt.split(", ").any(|t| t.eq_ignore_ascii_case(name))
                && prompt.chars().count() + name.len() + 2 <= 200
            {
                if !prompt.is_empty() {
                    prompt.push_str(", ")
                }
                prompt.push_str(name);
            }
        }
    }
    prompt
}

impl Host {
    pub fn new(dir: PathBuf, root: PathBuf) -> Self {
        Self {
            dir,
            root,
            pool: Default::default(),
            epoch: Default::default(),
        }
    }
    pub fn model_file(&self, s: &Settings) -> PathBuf {
        let name = s.model.info().id;
        if !s.models_dir.is_empty() {
            return Path::new(&s.models_dir).join(name);
        }
        let new = self.dir.join("Models").join(name);
        let old = self.dir.with_file_name("Talkty").join("Models").join(name);
        if !new.exists() && old.exists() {
            old
        } else {
            new
        }
    }
    pub fn plan(&self, s: &Settings) -> Plan {
        let pack = self.dir.join("cuda13");
        Plan {
            root: self.root.clone(),
            cuda_pack: pack.join("cublas64_13.dll").is_file().then_some(pack),
            file: self.model_file(s),
            model: s.model,
            backend: s.backend,
            language: s.language.clone(),
        }
    }
    pub fn worker_id(&self) -> Option<u32> {
        self.pool.lock().ok()?.worker_id()
    }
    pub fn shutdown(&self) -> Result<()> {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.pool
            .lock()
            .map_err(|_| anyhow::anyhow!("Speech worker unavailable"))?
            .shutdown()
    }
    pub fn unload(&self) {
        let host = self.clone();
        let epoch = self.epoch.fetch_add(1, Ordering::AcqRel) + 1;
        thread::spawn(move || {
            if let Ok(mut pool) = host.pool.lock()
                && host.epoch.load(Ordering::Acquire) == epoch
            {
                pool.unload()
            }
        });
    }
    /// Expiring the grace period must not cancel an in-flight cloud check.
    /// A later local selection advances the epoch before acquiring the pool.
    pub fn release_retained(&self) {
        let host = self.clone();
        let epoch = host.epoch.load(Ordering::Acquire);
        thread::spawn(move || {
            if let Ok(mut pool) = host.pool.lock()
                && host.epoch.load(Ordering::Acquire) == epoch
            {
                pool.unload()
            }
        });
    }
    pub fn warm(&self, s: &Settings, report: impl FnOnce(Result<String>) + Send + 'static) {
        let host = self.clone();
        let epoch = self.epoch.fetch_add(1, Ordering::AcqRel) + 1;
        if s.model.cloud() && cloud::recently_connected() {
            report(Ok("Recent".into()));
            return;
        }
        let s = s.clone();
        thread::spawn(move || {
            if host.epoch.load(Ordering::Acquire) != epoch {
                return;
            }
            // Warming the network cannot queue behind a GPU model load. Leave
            // an already ready local session alive for short cloud excursions.
            let status = if s.model.cloud() {
                cloud::preconnect().map(|fresh| if fresh { "Connected" } else { "Recent" }.into())
            } else {
                let Ok(mut pool) = host.pool.lock() else {
                    report(Err(anyhow::anyhow!("Speech worker unavailable")));
                    return;
                };
                if host.epoch.load(Ordering::Acquire) != epoch {
                    return;
                }
                let plan = host.plan(&s);
                if !plan.file.exists() {
                    pool.unload()
                }
                pool.load_while(&plan, &|| host.epoch.load(Ordering::Acquire) == epoch)
                    .map(|backend| {
                        format!(
                            "{} ready · {}",
                            s.model.info().name,
                            format!("{backend:?}").to_uppercase()
                        )
                    })
            };
            if host.epoch.load(Ordering::Acquire) == epoch {
                report(status)
            }
        });
    }
    fn recognize(
        &self,
        s: &Settings,
        language: Option<&str>,
        pcm: &[i16],
        early: bool,
        cancel: &AtomicBool,
        first: Option<&dyn Fn(String)>,
    ) -> Result<Recognition> {
        ensure!(!cancel.load(Ordering::Acquire), "Cancelled");
        if s.model.cloud() {
            let key = protect::secret(&s.cloud_key)?;
            let r = cloud::Request {
                pcm,
                root: &self.root,
                key: &key,
                settings: s,
                cancel,
            }
            .run(early)?;
            Ok(Recognition {
                raw: r.text,
                model: r.model,
                language: None,
                response_ms: Some(r.network_ms as u64),
                encode_ms: Some(r.encode_ms),
                requests: r.attempts,
            })
        } else {
            let mut pool = self
                .pool
                .lock()
                .map_err(|_| anyhow::anyhow!("Decoder unavailable"))?;
            let text = pool.decode(
                &self.plan(s),
                pcm,
                Hints {
                    prompt: &decoder_prompt(s),
                    language,
                    beam: s.beam,
                },
                cancel,
                first,
            )?;
            Ok(Recognition {
                raw: text,
                model: s.model,
                language: pool.language(),
                response_ms: None,
                encode_ms: None,
                requests: 0,
            })
        }
    }
    fn start_early(&self, s: &Settings, language: Option<&str>, pcm: Arc<[i16]>) -> Early {
        let token = Arc::new(AtomicBool::new(false));
        let (tx, result) = mpsc::channel();
        let candidate = Candidate {
            pcm: pcm.clone(),
            token: token.clone(),
            result,
        };
        let host = self.clone();
        let s = s.clone();
        let language = language.map(str::to_owned);
        thread::spawn(move || {
            let (done, timer) = mpsc::channel::<()>();
            let deadline = token.clone();
            thread::spawn(move || {
                if timer.recv_timeout(Duration::from_secs(5))
                    == Err(mpsc::RecvTimeoutError::Timeout)
                {
                    deadline.store(true, Ordering::Release)
                }
            });
            let value = host.recognize(&s, language.as_deref(), &pcm, true, &token, None);
            drop(done);
            let _ = tx.send(value);
        });
        candidate
    }
    fn capture(&self, job: &mut Job, take: &mut Take, notify: &impl Fn(Progress)) -> Result<()> {
        let settings = &job.settings;
        let control = &job.control;
        let test = matches!(job.input, Input::Test);
        let mut saved = 0;
        let (tx, rx) = mpsc::channel();
        let flag = control.clone();
        let id = settings.microphone.clone();
        let mut lease = match &mut job.input {
            Input::Mic(guard) => guard.take(),
            _ => None,
        };
        let report = lease.as_mut().and_then(|duck| duck.receipt());
        let reader = thread::spawn(move || -> Result<bool> {
            // The mic owns the lease, including the failure path. Neither
            // journal flush nor network latency can delay volume restoration.
            let _duck = lease;
            let mic = capture::Stream::start(&id)?;
            flag.started.store(true, Ordering::Release);
            mic.run(&flag.stop, |buf| {
                flag.meter(buf);
                if !test && !flag.cancelled() {
                    tx.send(buf.to_owned()).context("Recorder closed")?
                }
                Ok(())
            })
        });
        let mut checks = Pauses::default();
        let mut ready = false;
        let mut save_error = None;
        let mut journal = if settings.model.cloud() && !test {
            match Journal::new(&self.dir, &metadata(settings)) {
                Ok(j) => Some(j),
                Err(e) => {
                    save_error = Some(e);
                    None
                }
            }
        } else {
            None
        };
        let clock = Instant::now();
        loop {
            if !ready && control.started.load(Ordering::Acquire) {
                notify(Progress::Listening);
                ready = true;
            }
            match rx.recv_timeout(Duration::from_millis(40)) {
                Ok(packet) => take.samples.extend(packet),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if test && clock.elapsed() > Duration::from_secs(8) {
                        control.stop()
                    }
                    continue;
                }
            }
            if control.cancelled() {
                continue;
            }
            if take.samples.len() >= saved + RATE * 2
                && let Some(j) = &mut journal
            {
                if let Err(e) = j.push(&take.samples[saved..]) {
                    save_error = Some(e);
                    journal = None
                }
                saved = take.samples.len();
            }
            if control.stop.load(Ordering::Acquire) {
                continue;
            }
            if !test
                && (if settings.model.cloud() {
                    settings.cloud_early
                } else {
                    settings.early
                })
            {
                if streaming(settings) {
                    take.stream.observe(self, settings, &take.samples);
                    continue;
                }
                match checks.inspect(&take.samples, settings.model.cloud()) {
                    Decision::Start(pcm) => {
                        if let Some(j) = &mut journal {
                            if let Err(e) =
                                j.push(&take.samples[saved..]).and_then(|_| j.checkpoint())
                            {
                                save_error = Some(e);
                                journal = None;
                                continue;
                            }
                            saved = take.samples.len()
                        }
                        if save_error.is_none() && !control.cancelled() {
                            if let Some(old) = take.early.take() {
                                old.cancel()
                            }
                            take.early = Some(self.start_early(settings, None, pcm));
                        }
                    }
                    Decision::Invalidate => {
                        if let Some(c) = take.early.take() {
                            c.cancel()
                        }
                    }
                    Decision::Wait => {}
                }
            }
        }
        let read = reader
            .join()
            .map_err(|_| anyhow::anyhow!("Microphone worker exited"))?;
        if control.cancelled() {
            return Ok(());
        }
        if test {
            read?;
            return Ok(());
        }
        take.duck_ms = report
            .and_then(|rx| rx.try_recv().ok())
            .and_then(Result::ok)
            .map(|r| r.elapsed.as_millis() as u64);
        notify(Progress::Decoding);
        if let Some(e) = save_error {
            return Err(e.context("Recovery unavailable. Audio kept in memory"));
        }
        if let Some(mut j) = journal
            && !take.samples.is_empty()
        {
            j.push(&take.samples[saved..])?;
            take.retry = Some(j.finish()?);
        }
        take.gap = read?;
        Ok(())
    }
    pub fn run(&self, mut job: Job, notify: impl Fn(Progress)) -> Outcome {
        let mut take = Take::default();
        let res = self.process(&mut job, &mut take, &notify);
        if job.control.cancelled() {
            if !take.replay
                && let Some(item) = &take.retry
                && item.retire().is_err()
            {
                return Outcome::failed(
                    "Could not discard cancelled take".into(),
                    take.retry.take(),
                );
            }
            return Outcome {
                entry: None,
                retry: None,
                retain: false,
                message: "Cancelled".into(),
                cancelled: true,
            };
        }
        let mut retry = take.retry.take();
        let retain = res.is_err()
            || take.gap
            || res.as_ref().ok().and_then(|x| x.as_ref()).is_some_and(|e| {
                !job.settings.model.cloud()
                    && e.duration_seconds >= 15.
                    && e.original().chars().count() <= 15
            });
        if retain && retry.is_none() && !take.samples.is_empty() {
            retry = Some(Retry {
                label: format!("{} · memory only", store::id()),
                location: Location::Memory(
                    std::mem::take(&mut take.samples).into(),
                    metadata(&job.settings),
                ),
            })
        }
        match res {
            Ok(entry) => Outcome {
                entry,
                retry,
                retain,
                cancelled: false,
                message: if take.gap {
                    "Audio gap detected. Listen in To retry.".into()
                } else if retain {
                    "Short result. Check To retry.".into()
                } else {
                    String::new()
                },
            },
            Err(e) => Outcome::failed(e.to_string(), retry),
        }
    }
    fn process(
        &self,
        job: &mut Job,
        take: &mut Take,
        notify: &impl Fn(Progress),
    ) -> Result<Option<Entry>> {
        job.settings.validate()?;
        if !matches!(job.input, Input::Test) {
            if job.settings.model.cloud() {
                ensure!(
                    !job.settings.cloud_key.is_empty(),
                    "Add your OpenRouter key in Settings"
                )
            } else {
                ensure!(
                    self.model_file(&job.settings).exists(),
                    "Download the selected model first"
                )
            }
        }
        match &mut job.input {
            Input::Mic(_) | Input::Test => {
                self.capture(job, take, notify)?;
                if matches!(job.input, Input::Test) {
                    return Ok(None);
                }
            }
            Input::PacedFixture(samples) => {
                ensure!(
                    streaming(&job.settings) && !job.settings.prompting,
                    "Local streaming only"
                );
                let clock = Instant::now();
                for packet in samples.chunks(RATE / 100) {
                    ensure!(!job.control.cancelled(), "Cancelled");
                    take.samples.extend(packet);
                    let due = Duration::from_secs_f64(take.samples.len() as f64 / RATE as f64);
                    thread::sleep(due.saturating_sub(clock.elapsed()));
                    take.stream.observe(self, &job.settings, &take.samples);
                }
                job.control.stop();
            }
            Input::Fixture(pcm) => {
                ensure!(
                    !job.settings.model.cloud() && !job.settings.prompting,
                    "Fixture must stay local"
                );
                take.samples = std::mem::take(pcm)
            }
            Input::Retry(item) => {
                take.replay = true;
                ensure!(
                    !matches!(item.location, Location::Memory(..)) || !job.settings.model.cloud(),
                    "Use a local model for memory-only audio"
                );
                let (pcm, meta) = item.read()?;
                take.samples = pcm.to_vec();
                take.retry = Some(item.clone());
                ensure!(
                    job.settings.model.supports(&meta.language),
                    "Select a model supporting the original language"
                );
                job.settings.language = meta.language;
                job.settings.prompting = meta.prompt;
                job.settings.validate()?;
            }
        }
        let s = &job.settings;
        let ctl = &job.control;
        let capture_finish_ms = ctl.stopped_at.get().map(|t| t.elapsed().as_millis() as u64);
        ensure!(!ctl.cancelled(), "Cancelled");
        ensure!(
            !take.samples.is_empty() && take.samples.iter().any(|&v| v != 0),
            "No audio. Check the selected microphone."
        );
        let pcm = if take.replay {
            &take.samples[..]
        } else {
            &take.samples[audio::spoken(&take.samples)]
        };
        let wait_started = Instant::now();
        if take.gap {
            take.stream = Default::default();
        }
        let mut reused = if streaming(s) && !take.gap && !take.replay {
            take.stream.finish(self, s, &take.samples, &ctl.cancel)
        } else {
            None
        };
        if let Some(pending) = take.early.take() {
            if pending.matches(pcm) {
                let wait = Instant::now();
                while !ctl.cancelled() && wait.elapsed() < Duration::from_secs(5) {
                    match pending.result.recv_timeout(Duration::from_millis(20)) {
                        Ok(Ok(pair)) if !pair.raw.trim().is_empty() => {
                            reused = Some(pair);
                            break;
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        _ => break,
                    }
                }
            }
            pending.cancel();
        }
        let replacements = s.vocabulary.then(|| {
            text::Replacements::with_learned(
                &s.dictionary,
                if s.learn && !s.prompting {
                    &s.learned
                } else {
                    &[]
                },
            )
        });
        let cleaned = |raw: &str| {
            let clean = text::strip(raw);
            let fixed = if let Some(r) = &replacements {
                r.apply(clean)
            } else {
                clean
            };
            text::punctuate(&fixed)
        };
        let segment = |t: String| {
            let text = cleaned(&t);
            if !text.is_empty() && !ctl.cancelled() {
                notify(Progress::FirstSegment(text))
            }
        };
        let manual = s.clipboard
            && !s.paste
            && !s.prompting
            && !take.replay
            && matches!(job.mode, Mode::Dictation);
        let first = manual.then_some(&segment as &dyn Fn(String));
        let reused_pause = reused.is_some();
        let Recognition {
            raw,
            model,
            response_ms,
            language: _,
            encode_ms,
            requests,
        } = match reused {
            Some(t) => t,
            None => self.recognize(s, None, pcm, false, &ctl.cancel, first)?,
        };
        ensure!(!ctl.cancelled(), "Cancelled");
        let recognition_wait_ms = wait_started.elapsed().as_millis() as u64;
        let cleanup = Instant::now();
        let clean = cleaned(&raw);
        ensure!(!clean.trim().is_empty(), "No speech detected");
        let mut note = String::new();
        if model != s.model {
            note = format!("Backup · {}", model.info().name)
        }
        let prompt = s.prompting && matches!(job.mode, Mode::Dictation);
        let result = if prompt {
            notify(Progress::Refining);
            match protect::secret(&s.cloud_key)
                .and_then(|k| talkty_engine::prompt::refine(&k, s, &clean, &ctl.cancel))
            {
                Ok(r) => r,
                Err(_) => {
                    note = "Prompting unavailable. Kept the transcript.".into();
                    clean.clone()
                }
            }
        } else {
            clean.clone()
        };
        if ctl.cancelled() {
            bail!("Cancelled")
        }
        Ok(Some(Entry {
            id: store::id(),
            text: result,
            pinned: false,
            processing_ms: None,
            timing: Some(store::Timing {
                capture_finish_ms,
                recognition_wait_ms,
                encode_ms,
                response_ms,
                requests,
                reused_pause,
                cleanup_ms: cleanup.elapsed().as_millis() as u64,
                audio_gap: take.gap,
                duck_ms: take.duck_ms,
                ..Default::default()
            }),
            delivery: None,
            spellings: if s.vocabulary
                && s.learn
                && !take.replay
                && !take.gap
                && matches!(job.mode, Mode::Dictation)
            {
                let mut words = talkty_core::vocabulary::observations(&text::strip(&raw));
                words.retain(|w| !s.ignored.contains(&w.to_lowercase()));
                words
            } else {
                Vec::new()
            },
            original_recognition: Some(raw),
            raw_transcription: prompt.then_some(clean),
            timestamp: chrono::Local::now().to_rfc3339(),
            duration_seconds: pcm.len() as f64 / 16000.,
            source: model.info().name.into(),
            note,
        }))
    }
}
fn metadata(s: &Settings) -> Meta {
    Meta {
        language: s.language.clone(),
        prompt: s.prompting,
        timestamp: chrono::Local::now().to_rfc3339(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_local_never_switches_to_cloud() {
        let sandbox = tempfile::tempdir().unwrap();
        let host = Host::new(sandbox.path().join("data"), sandbox.path().to_owned());
        let s = Settings {
            model: Model::Mai,
            cloud_key: "protected-for-test".into(),
            ..Default::default()
        };
        let retry = Retry {
            label: "test".into(),
            location: Location::Memory(Arc::from([1, 2]), Meta::default()),
        };
        let result = host.run(
            Job {
                settings: s,
                mode: Mode::Dictation,
                control: Arc::default(),
                input: Input::Retry(retry),
            },
            |_| {},
        );
        assert!(result.entry.is_none());
        assert!(result.message.contains("local model"));
        assert!(!host.dir.exists())
    }
    #[test]
    fn silence_never_triggers_a_request() {
        let t = tempfile::tempdir().unwrap();
        let host = Host::new(t.path().into(), t.path().into());
        let s = Settings {
            model: Model::Mai,
            cloud_key: "unused".into(),
            ..Default::default()
        };
        let mut j = Journal::new(t.path(), &metadata(&s)).unwrap();
        j.push(&[0; 16000]).unwrap();
        let item = j.finish().unwrap();
        let res = host.run(
            Job {
                settings: s,
                control: Arc::default(),
                mode: Mode::Dictation,
                input: Input::Retry(item),
            },
            |_| {},
        );
        assert!(res.message.starts_with("No audio"));
        assert!(res.entry.is_none());
        assert_eq!(store::retries(t.path()).unwrap().len(), 1)
    }
    #[test]
    fn cancelled_retry_remains_recoverable() {
        let t = tempfile::tempdir().unwrap();
        let s = Settings {
            model: Model::Mai,
            cloud_key: "unused".into(),
            ..Default::default()
        };
        let mut j = Journal::new(t.path(), &metadata(&s)).unwrap();
        j.push(&[1, 2, 3]).unwrap();
        let item = j.finish().unwrap();
        let host = Host::new(t.path().into(), t.path().into());
        let token = Arc::new(Control::default());
        token.cancel();
        let res = host.run(
            Job {
                settings: s,
                control: token,
                mode: Mode::Dictation,
                input: Input::Retry(item),
            },
            |_| {},
        );
        assert!(res.cancelled);
        assert_eq!(store::retries(t.path()).unwrap().len(), 1)
    }
}
