use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use reqwest::{blocking::Client, redirect::Policy};
use serde_json::{Value, json};
use std::{
    io::Read,
    path::Path,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use talkty_core::{Model, Settings, audio};

const URL: &str = "https://openrouter.ai/api/v1/audio/transcriptions";
const CHAT: &str = "https://openrouter.ai/api/v1/chat/completions";
static CLIENT: LazyLock<Result<Client, reqwest::Error>> = LazyLock::new(|| {
    Client::builder()
        .https_only(true)
        .redirect(Policy::none())
        .retry(reqwest::retry::never())
        .user_agent("Talkty/2")
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(60))
        .pool_idle_timeout(Duration::from_secs(150))
        .tcp_nodelay(true)
        .build()
});
fn client() -> Result<&'static Client> {
    CLIENT
        .as_ref()
        .map_err(|_| anyhow::anyhow!("Could not initialize TLS"))
}
pub fn prepare() {
    let _ = client();
}
// This lock serializes *only* anonymous connection probes. A real request
// never waits for a probe. Reuse the same TLS pool across all cloud models.
static PROBE: Mutex<()> = Mutex::new(());
static LAST_CONTACT: Mutex<Option<Instant>> = Mutex::new(None);
fn contacted() {
    *LAST_CONTACT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
}
pub fn recently_connected() -> bool {
    LAST_CONTACT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some_and(|t| t.elapsed() < Duration::from_secs(90))
}
/// No credentials, speech, terms or model choice go into this request.
/// Ok(true) means a new probe, Ok(false) means the last contact is recent.
pub fn preconnect() -> Result<bool> {
    let _guard = PROBE.lock().unwrap_or_else(|e| e.into_inner());
    if recently_connected() {
        return Ok(false);
    }
    let response = client()?
        .head("https://openrouter.ai/api/v1/audio/transcriptions/models")
        .timeout(Duration::from_secs(3))
        .send()
        .map_err(|_| anyhow::anyhow!("Could not reach OpenRouter"))?;
    ensure!(
        response.status().is_success(),
        "OpenRouter connection check failed"
    );
    contacted();
    Ok(true)
}
#[derive(Debug)]
pub struct Transcript {
    pub text: String,
    pub cost: Option<f64>,
    pub model: Model,
    pub network_ms: u128,
    pub encode_ms: u64,
    pub attempts: u8,
    pub format: &'static str,
}
#[derive(Debug)]
struct Temporary(u16);
impl std::fmt::Display for Temporary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.0 == 0 {
            write!(f, "Cloud connection interrupted")
        } else {
            write!(f, "Cloud temporarily unavailable (HTTP {})", self.0)
        }
    }
}
impl std::error::Error for Temporary {}
fn body(model: Model, audio: &[u8], format: &str, lang: &str, terms: &[String]) -> Value {
    let mut value = json!({"model":model.info().id,"input_audio":{"data":STANDARD.encode(audio),"format":format},"temperature":0});
    if lang != "auto" && !lang.is_empty() {
        value["language"] = json!(lang)
    }
    let terms = &terms[..terms.len().min(50)];
    if model == Model::Mai {
        let mut azure = json!({"modelOptions":{"transcribeStyle":"clean"}});
        if !terms.is_empty() {
            azure["phraseList"] = json!({"phrases":terms})
        }
        value["provider"] = json!({"options":{"azure":azure}});
    }
    if matches!(
        model,
        Model::CloudTurbo | Model::CloudLarge | Model::Gpt | Model::GptMini
    ) && !terms.is_empty()
    {
        value["prompt"] = json!(terms.join(", "));
    }
    if model == Model::Mai25 && !terms.is_empty() {
        value["keyterms"] = json!(terms)
    }
    value
}
fn checked(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Acquire), "Cancelled");
    Ok(())
}
pub(crate) fn post(
    endpoint: &'static str,
    key: &str,
    payload: Value,
    cancel: &AtomicBool,
    timeout: u64,
) -> Result<Value> {
    ensure!(!key.trim().is_empty(), "Add an OpenRouter key in Settings");
    let request = client()?
        .post(endpoint)
        .timeout(Duration::from_millis(timeout))
        .bearer_auth(key.trim())
        .json(&payload);
    drop(payload);
    checked(cancel)?;
    send(request, cancel)
}
fn send(request: reqwest::blocking::RequestBuilder, cancel: &AtomicBool) -> Result<Value> {
    checked(cancel)?;
    let response = request.send().map_err(|_| Temporary(0))?;
    checked(cancel)?;
    contacted();
    let code = response.status().as_u16();
    match code {
        200..=299 => {}
        408 | 429 | 500..=599 => return Err(Temporary(code).into()),
        401 | 403 => bail!("OpenRouter rejected the key or access"),
        402 => bail!("OpenRouter balance required"),
        _ => bail!("OpenRouter refused the request (HTTP {code})"),
    }
    let mut bytes = Vec::new();
    response
        .take(4 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|_| Temporary(0))?;
    checked(cancel)?;
    serde_json::from_slice(&bytes).context("Invalid OpenRouter response")
}
pub struct Request<'a> {
    pub root: &'a Path,
    pub key: &'a str,
    pub settings: &'a Settings,
    pub pcm: &'a [i16],
    pub cancel: &'a AtomicBool,
}
impl Request<'_> {
    /// One metered operation. Keep retries out of probes and pause recognition.
    pub fn once(&self, model: Model, early: bool) -> Result<Transcript> {
        ensure!(
            model.cloud() && model.supports(&self.settings.language),
            "Invalid cloud selection"
        );
        ensure!(!self.pcm.is_empty(), "No audio");
        checked(self.cancel)?;
        let encode = Instant::now();
        let compressed = matches!(model, Model::Mai | Model::Mai25 | Model::Scribe)
            .then(|| super::opus::encode(self.root, self.pcm, self.cancel).ok())
            .flatten();
        checked(self.cancel)?;
        let (data, format) = match compressed {
            Some(bytes) => (bytes, "opus"),
            None => (audio::wave(self.pcm), "wav"),
        };
        let value = body(
            model,
            &data,
            format,
            &self.settings.language,
            &self.settings.cloud_terms(model),
        );
        let encode_ms = encode.elapsed().as_millis() as u64;
        let clock = Instant::now();
        let result = post(
            URL,
            self.key,
            value,
            self.cancel,
            if early { 5000 } else { 60000 },
        )?;
        let text = result["text"]
            .as_str()
            .context("Transcription response missing text")?
            .trim();
        ensure!(!text.is_empty(), "No speech detected");
        Ok(Transcript {
            text: text.into(),
            model,
            cost: result["usage"]["cost"].as_f64(),
            network_ms: clock.elapsed().as_millis(),
            encode_ms,
            attempts: 1,
            format,
        })
    }
    pub fn run(&self, early: bool) -> Result<Transcript> {
        let mut attempts = 0;
        let mut t = self.run_with(early, |model, early| {
            attempts += 1;
            self.once(model, early)
        })?;
        t.attempts = attempts;
        Ok(t)
    }
    fn run_with(
        &self,
        early: bool,
        mut attempt: impl FnMut(Model, bool) -> Result<Transcript>,
    ) -> Result<Transcript> {
        let model = self.settings.model;
        ensure!(model.cloud(), "Local speech must remain local");
        match attempt(model, early) {
            Err(e) if !early && e.is::<Temporary>() => {
                checked(self.cancel)?;
                if let Some(other) = self.settings.backup.filter(|b| *b != model) {
                    attempt(other, false)
                } else {
                    for _ in 0..20 {
                        checked(self.cancel)?;
                        std::thread::sleep(Duration::from_millis(50))
                    }
                    attempt(model, false)
                }
            }
            res => res,
        }
    }
}
pub fn chat(
    key: &str,
    model: &str,
    system: &str,
    content: &str,
    cancel: &AtomicBool,
) -> Result<String> {
    let data = json!({"model":model,"messages":[{"role":"system","content":system},{"role":"user","content":content}],"temperature":0,"max_tokens":4096});
    let value = post(CHAT, key, data, cancel, 12000)?;
    let text = value["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("")
        .trim();
    ensure!(
        !text.is_empty() && value["choices"][0]["finish_reason"] != "length",
        "Prompt response incomplete"
    );
    Ok(text.to_owned())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contract() {
        let terms = vec!["Čakovec".to_string(); 66];
        let b = body(Model::Mai, &[1, 2], "opus", "auto", &terms);
        assert_eq!(b["input_audio"]["data"], "AQI=");
        assert!(b.get("language").is_none());
        let a = &b["provider"]["options"]["azure"];
        assert_eq!(a["modelOptions"]["transcribeStyle"], "clean");
        assert_eq!(a["phraseList"]["phrases"].as_array().unwrap().len(), 50);
        for &m in Model::ALL.iter().filter(|m| m.cloud() && **m != Model::Mai) {
            let b = body(m, &[1], "wav", "en", &terms);
            assert_eq!(b["language"], "en");
            assert!(b.get("provider").is_none());
        }
    }
    #[test]
    fn only_explicit_hints_reach_a_provider() {
        let mut settings = Settings::default();
        settings.learned.push("AcmeCloud".to_string());
        settings.dictionary.terms.insert(0, "Čakovec".to_string());
        for &model in Model::ALL.iter().filter(|m| m.cloud()) {
            let payload = body(model, &[1], "wav", "auto", &settings.cloud_terms(model));
            let text = payload.to_string();
            assert!(!text.contains("AcmeCloud"));
            assert_eq!(
                text.contains("Čakovec"),
                matches!(
                    model,
                    Model::Mai
                        | Model::Mai25
                        | Model::Gpt
                        | Model::GptMini
                        | Model::CloudTurbo
                        | Model::CloudLarge
                )
            );
            if matches!(
                model,
                Model::Gpt | Model::GptMini | Model::CloudTurbo | Model::CloudLarge
            ) {
                assert_eq!(payload["prompt"], "Čakovec");
            }
        }
    }
    #[test]
    fn backup_uses_its_own_vocabulary_contract() {
        let mut settings = Settings::default();
        settings.dictionary.add_hint("CompanionApp");
        let get = |m| body(m, &[1], "opus", "auto", &settings.cloud_terms(m));
        assert_eq!(get(Model::Mai25)["keyterms"][0], "CompanionApp");
        assert_eq!(
            get(Model::Mai)["provider"]["options"]["azure"]["phraseList"]["phrases"][0],
            "CompanionApp"
        );
        assert_eq!(get(Model::GptMini)["prompt"], "CompanionApp");
        assert!(get(Model::Scribe).get("keyterms").is_none());
        assert!(get(Model::Qwen).get("prompt").is_none());
        settings.vocabulary = false;
        for m in Model::ALL.iter().copied().filter(|m| m.cloud()) {
            let x = body(m, &[1], "opus", "auto", &settings.cloud_terms(m));
            assert!(!x.to_string().contains("CompanionApp"))
        }
    }
    #[test]
    fn refuses_local_and_cancel_before_network() {
        let cancel = AtomicBool::new(true);
        let settings = Settings::default();
        let r = Request {
            key: "",
            settings: &settings,
            root: Path::new("."),
            pcm: &[1],
            cancel: &cancel,
        };
        assert!(r.once(Model::Mai, false).is_err());
        cancel.store(false, Ordering::SeqCst);
        assert!(r.run(false).is_err())
    }

    #[test]
    fn simulated_http_response_and_failures() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
        };
        for code in [200, 401, 402, 403, 429, 500, 503] {
            let socket = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = socket.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = socket.accept().unwrap();
                let mut reader = BufReader::new(&stream);
                let mut n = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(size) = line.to_lowercase().strip_prefix("content-length: ") {
                        n = size.trim().parse::<usize>().unwrap()
                    }
                }
                let mut input = vec![0; n];
                reader.read_exact(&mut input).unwrap();
                let body: Value = serde_json::from_slice(&input).unwrap();
                assert_eq!(body["model"], Model::Mai.info().id);
                let text = r#"{"text":"test","usage":{"cost":0.0}}"#;
                write!(
                    stream,
                    "HTTP/1.1 {code} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                    text.len()
                )
                .unwrap();
            });
            let c = Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(3))
                .build()
                .unwrap();
            let r = send(
                c.post(format!("http://{addr}/")).json(&body(
                    Model::Mai,
                    &[1, 2],
                    "opus",
                    "en",
                    &[],
                )),
                &AtomicBool::new(false),
            );
            server.join().unwrap();
            if code == 200 {
                assert_eq!(r.unwrap()["text"], "test")
            } else {
                assert_eq!(r.unwrap_err().is::<Temporary>(), code >= 429)
            }
        }
    }
    #[test]
    fn backup_policy_respects_cancellation_and_auth() {
        let settings = Settings {
            model: Model::Mai,
            backup: Some(Model::Scribe),
            ..Default::default()
        };
        let cancel = AtomicBool::new(false);
        let r = Request {
            key: "",
            settings: &settings,
            root: Path::new("."),
            pcm: &[7],
            cancel: &cancel,
        };
        for (early, temporary, stop, n) in [
            (true, true, false, 1),
            (false, false, false, 1),
            (false, true, true, 1),
            (false, true, false, 2),
        ] {
            cancel.store(false, Ordering::Release);
            let mut calls = Vec::new();
            let _ = r.run_with(early, |m, _| {
                calls.push(m);
                if stop {
                    cancel.store(true, Ordering::Release)
                }
                if temporary {
                    Err(Temporary(503).into())
                } else {
                    bail!("Authentication or no speech")
                }
            });
            assert_eq!(calls.len(), n);
            if n == 2 {
                assert_eq!(calls, [Model::Mai, Model::Scribe])
            }
        }
    }
}
