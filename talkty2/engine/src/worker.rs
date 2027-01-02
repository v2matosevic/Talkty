//! A persistent, single-owner native decoder. PCM travels over inherited pipes,
//! never a command line or a temporary audio file. Closing stdin releases it.
use super::{sense::Sense, whisper::Whisper};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use talkty_core::{Backend, Model, audio};
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct Plan {
    pub root: PathBuf,
    pub cuda_pack: Option<PathBuf>,
    pub file: PathBuf,
    pub model: Model,
    pub backend: Backend,
    pub language: String,
}
#[derive(Serialize, Deserialize)]
enum Input {
    Load(Plan),
    Run {
        bytes: usize,
        prompt: String,
        /// Overrides the plan without reloading the model.
        language: Option<String>,
        beam: bool,
        preview: bool,
    },
    Cancel,
}
#[derive(Serialize, Deserialize)]
enum Reply {
    Complete(std::result::Result<String, String>),
    First(String),
    /// Sent before Complete.
    Language(String),
}
fn emit_first(text: String) {
    let _ = output(Reply::First(text));
}
fn output(value: Reply) -> Result<()> {
    let mut o = io::stdout().lock();
    serde_json::to_writer(&mut o, &value)?;
    writeln!(o)?;
    o.flush()?;
    Ok(())
}
enum Engine {
    Whisper(Whisper),
    Sense(Sense),
}
fn init(p: &Plan) -> Result<Engine> {
    ensure!(!p.model.cloud(), "Local models only");
    if p.model == Model::Sense {
        Ok(Engine::Sense(Sense::open(&p.root, &p.file, &p.language)?))
    } else {
        let root = if p.backend == Backend::Cuda {
            p.cuda_pack.as_ref().unwrap_or(&p.root)
        } else {
            &p.root
        };
        Ok(Engine::Whisper(Whisper::open(root, &p.file, p.backend)?))
    }
}
fn receive(reader: &mut impl BufRead) -> Result<Input> {
    let mut line = String::new();
    reader.take(64 * 1024).read_line(&mut line)?;
    ensure!(line.ends_with('\n'), "Pipe closed");
    Ok(serde_json::from_str(&line)?)
}
pub fn serve() -> Result<()> {
    let mut input = BufReader::new(io::stdin());
    let Input::Load(plan) = receive(&mut input)? else {
        bail!("Expected decoder configuration")
    };
    let mut engine = match init(&plan) {
        Ok(e) => e,
        Err(e) => {
            output(Reply::Complete(Err(e.to_string())))?;
            return Ok(());
        }
    };
    // Warm up decoder kernels once per load, without a real recording or any
    // external calls. Keep the warm-up on the worker, off the desktop thread.
    if let Engine::Whisper(w) = &mut engine {
        let _ = w.decode(
            &[0; 8000],
            &plan.language,
            "",
            false,
            &AtomicBool::new(false),
        );
    }
    output(Reply::Complete(Ok(String::new())))?;
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut last = None::<Arc<AtomicBool>>;
        while let Ok(message) = receive(&mut input) {
            match message {
                Input::Run {
                    bytes,
                    prompt,
                    language,
                    beam,
                    preview,
                } => {
                    if bytes > 512 * 1024 * 1024 || bytes % 2 != 0 {
                        break;
                    }
                    let mut data = vec![0; bytes];
                    if input.read_exact(&mut data).is_err() {
                        break;
                    }
                    let flag = Arc::new(AtomicBool::new(false));
                    last = Some(flag.clone());
                    if tx
                        .send((data, prompt, language, beam, flag, preview))
                        .is_err()
                    {
                        break;
                    }
                }
                Input::Cancel => {
                    if let Some(token) = &last {
                        token.store(true, Ordering::Release)
                    }
                }
                _ => break,
            }
        }
        if let Some(token) = last {
            token.store(true, Ordering::Release)
        }
    });
    for (data, prompt, language, beam, flag, preview) in rx {
        let pcm = audio::pcm(&data)?;
        let result = match &mut engine {
            Engine::Whisper(w) => w.decode_with_first(
                &pcm,
                language.as_deref().unwrap_or(&plan.language),
                &prompt,
                beam,
                &flag,
                preview.then_some(emit_first),
            ),
            Engine::Sense(s) => s.decode(&pcm),
        };
        if let Engine::Whisper(w) = &engine
            && result.is_ok()
            && let Some(language) = w.language()
        {
            output(Reply::Language(language))?;
        }
        output(Reply::Complete(result.map_err(|e| e.to_string())))?;
    }
    Ok(())
}

struct Session {
    plan: Plan,
    pipe: ChildStdin,
    responses: mpsc::Receiver<Reply>,
    language: Option<String>,
    child: Option<Child>,
}
impl Drop for Session {
    fn drop(&mut self) {
        // Stdin closes as the session drops. Reap natural exit off the UI thread.
        if let Some(mut child) = self.child.take() {
            thread::spawn(move || {
                let _ = child.wait();
            });
        }
    }
}
impl Session {
    fn start(plan: Plan, current: &dyn Fn() -> bool) -> Result<Self> {
        let mut cmd = Command::new(std::env::current_exe()?);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let mut child = cmd
            .arg("--speech-worker")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let pipe = child.stdin.take().context("Worker input")?;
        let output = child.stdout.take().context("Worker output")?;
        let (tx, responses) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                let Ok(result) = serde_json::from_str::<Reply>(&line) else {
                    break;
                };
                if tx.send(result).is_err() {
                    break;
                }
            }
        });
        let mut session = Self {
            plan,
            pipe,
            responses,
            language: None,
            child: Some(child),
        };
        session.send(&Input::Load(session.plan.clone()), &[])?;
        // The worker cannot see EOF during LoadLibrary or model creation. If
        // startup stalls or selection changes, retire only this private child
        // before selecting a fallback. Never leave loaders competing for I/O.
        if let Err(e) = session.await_ready(current, Duration::from_secs(60)) {
            session.abort_startup()?;
            return Err(e);
        }
        Ok(session)
    }
    fn await_ready(&self, current: &dyn Fn() -> bool, budget: Duration) -> Result<()> {
        await_ready(&self.responses, current, budget)
    }
    fn abort_startup(&mut self) -> Result<()> {
        if let Some(child) = self.child.as_mut() {
            if child.try_wait()?.is_none() {
                if let Err(err) = child.kill()
                    && child.try_wait()?.is_none()
                {
                    return Err(err.into());
                }
                child.wait()?;
            }
            self.child = None;
        }
        Ok(())
    }
    fn send(&mut self, command: &Input, data: &[u8]) -> Result<()> {
        let mut message = serde_json::to_vec(command)?;
        message.push(b'\n');
        self.pipe.write_all(&message)?;
        self.pipe.write_all(data)?;
        self.pipe.flush()?;
        Ok(())
    }
    fn wait(
        &mut self,
        cancel: &AtomicBool,
        budget: Duration,
        first: Option<&dyn Fn(String)>,
    ) -> Result<Result<String>> {
        let start = Instant::now();
        let mut cancelled = false;
        self.language = None;
        loop {
            match self.responses.recv_timeout(Duration::from_millis(25)) {
                Ok(Reply::Complete(res)) => return Ok(res.map_err(anyhow::Error::msg)),
                Ok(Reply::Language(language)) => self.language = Some(language),
                Ok(Reply::First(text)) => {
                    if !cancel.load(Ordering::Acquire)
                        && let Some(emit) = first
                    {
                        emit(text)
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    bail!("Speech worker exited. Your recording can be retried.")
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if !cancelled && cancel.load(Ordering::Acquire) {
                self.send(&Input::Cancel, &[])?;
                cancelled = true
            }
            if start.elapsed() > budget {
                bail!("Speech worker timed out")
            }
        }
    }
}
fn await_ready(
    responses: &mpsc::Receiver<Reply>,
    current: &dyn Fn() -> bool,
    budget: Duration,
) -> Result<()> {
    let start = Instant::now();
    loop {
        ensure!(current(), "Model selection changed");
        let remaining = budget.saturating_sub(start.elapsed());
        ensure!(!remaining.is_zero(), "Speech worker startup timed out");
        match responses.recv_timeout(remaining.min(Duration::from_millis(25))) {
            Ok(Reply::Complete(Ok(_))) => {
                ensure!(current(), "Model selection changed");
                return Ok(());
            }
            Ok(Reply::Complete(Err(e))) => bail!("{e}"),
            Ok(_) => bail!("Unexpected worker output during startup"),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                bail!("Speech worker exited while loading")
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}
/// Per-recording options. They never reload the model.
pub struct Hints<'a> {
    pub prompt: &'a str,
    /// Overrides the plan's language.
    pub language: Option<&'a str>,
    pub beam: bool,
}
#[derive(Default)]
pub struct Pool {
    active: Option<Session>,
}
impl Pool {
    /// Diagnostics can distinguish a reused model from a quick reload.
    pub fn worker_id(&self) -> Option<u32> {
        self.active.as_ref()?.child.as_ref().map(Child::id)
    }
    pub fn unload(&mut self) {
        self.active = None
    }
    /// The application is done using the executable. Close the private input
    /// pipe first, then wait for the worker and its DLLs to exit naturally.
    /// Regular interactive model changes still use nonblocking unload().
    pub fn shutdown(&mut self) -> Result<()> {
        if let Some(mut session) = self.active.take() {
            let child = session.child.take();
            drop(session);
            if let Some(mut child) = child {
                child
                    .wait()
                    .context("Waiting for the speech worker to exit")?;
            }
        }
        Ok(())
    }
    /// Language of the latest successful local decode, if the model reports it.
    pub fn language(&self) -> Option<String> {
        self.active.as_ref()?.language.clone()
    }
    pub fn load(&mut self, p: &Plan) -> Result<Backend> {
        self.load_while(p, &|| true)
    }
    pub fn load_while(&mut self, p: &Plan, current: &dyn Fn() -> bool) -> Result<Backend> {
        ensure!(current(), "Model selection changed");
        if let Some(s) = &self.active {
            let mut actual = p.clone();
            if p.backend == Backend::Auto || p.model == Model::Sense {
                actual.backend = s.plan.backend
            }
            if s.plan == actual {
                return Ok(s.plan.backend);
            }
        }
        ensure!(p.file.exists(), "Download {} first", p.model.info().name);
        self.unload();
        let choices: &[_] = if p.model == Model::Sense {
            &[Backend::Cpu]
        } else if p.backend == Backend::Auto {
            &[Backend::Cuda, Backend::Vulkan, Backend::Cpu]
        } else {
            std::slice::from_ref(&p.backend)
        };
        let mut reason = String::new();
        for &backend in choices {
            ensure!(current(), "Model selection changed");
            if backend == Backend::Cuda
                && p.backend == Backend::Auto
                && p.cuda_pack.is_none()
                && !p.root.join("cublasLt64_13.dll").is_file()
            {
                continue;
            }
            let plan = Plan {
                backend,
                ..p.clone()
            };
            match Session::start(plan, current) {
                Ok(session) => {
                    self.active = Some(session);
                    return Ok(backend);
                }
                Err(e) => reason = format!("{backend:?} failed: {e}"),
            }
        }
        bail!("{reason}")
    }
    pub fn decode(
        &mut self,
        p: &Plan,
        pcm: &[i16],
        hints: Hints,
        cancel: &AtomicBool,
        first: Option<&dyn Fn(String)>,
    ) -> Result<String> {
        ensure!(!cancel.load(Ordering::Acquire), "Cancelled");
        self.load_while(p, &|| !cancel.load(Ordering::Acquire))?;
        ensure!(!cancel.load(Ordering::Acquire), "Cancelled");
        let s = self.active.as_mut().context("Speech worker unavailable")?;
        let req = Input::Run {
            bytes: pcm.len() * 2,
            prompt: hints.prompt.to_owned(),
            language: hints.language.map(str::to_owned),
            beam: hints.beam,
            preview: first.is_some(),
        };
        let result = s
            .send(&req, &audio::bytes(pcm))
            .and_then(|_| s.wait(cancel, Duration::from_secs(30), first));
        match result {
            Ok(res) => res,
            Err(e) => {
                self.unload();
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_stale_load_must_not_fall_back() {
        let (tx, rx) = mpsc::channel();
        tx.send(Reply::Complete(Ok(String::new()))).unwrap();
        assert!(await_ready(&rx, &|| false, Duration::from_secs(1)).is_err());
        assert!(await_ready(&rx, &|| true, Duration::from_secs(1)).is_ok());
    }
    #[test]
    fn startup_deadline_is_independent_of_decode() {
        let (_tx, rx) = mpsc::channel();
        let err = await_ready(&rx, &|| true, Duration::ZERO).unwrap_err();
        assert!(err.to_string().contains("startup timed out"));
    }
}
