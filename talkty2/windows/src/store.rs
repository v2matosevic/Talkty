//! Separate per-user data area. Version one is read only, and only imported
//! on an explicit action. Never replace unreadable history with an empty list.
use crate::protect;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};
use talkty_core::{Backend, Check, Model, Settings, audio};

pub fn root() -> Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("APPDATA").context("Missing Windows app data")?)
            .join("Talkty2"),
    )
}
pub fn atomic(path: &Path, data: &[u8]) -> Result<()> {
    let parent = path.parent().context("Missing parent")?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}
fn optional(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
/// Numeric diagnostics stay in the same encrypted envelope as History.
/// No raw audio, words, device or application identifiers.
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Timing {
    pub first_packet_ms: Option<u64>,
    pub duck_ms: Option<u64>,
    pub last_prepare_ms: Option<u64>,
    pub preparing_at_start: bool,
    pub capture_finish_ms: Option<u64>,
    pub recognition_wait_ms: u64,
    pub encode_ms: Option<u64>,
    pub response_ms: Option<u64>,
    pub requests: u8,
    pub reused_pause: bool,
    pub cleanup_ms: u64,
    pub max_dashboard_gap_ms: Option<u64>,
    pub audio_gap: bool,
}
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Entry {
    pub pinned: bool,
    pub processing_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timing: Option<Timing>,
    // Candidate words remain inside the same DPAPI envelope as their take.
    // Old entries and imports deliberately don't participate retroactively.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub spellings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery: Option<crate::desktop::Delivery>,
    pub text: String,
    pub original_recognition: Option<String>,
    pub raw_transcription: Option<String>,
    pub timestamp: String,
    pub duration_seconds: f64,
    pub source: String,
    pub note: String,
    pub id: String,
}
impl Entry {
    pub fn original(&self) -> &str {
        self.original_recognition
            .as_deref()
            .or(self.raw_transcription.as_deref())
            .unwrap_or(&self.text)
    }
    pub fn matches(&self, q: &str) -> bool {
        q.is_empty()
            || [
                self.text.as_str(),
                self.original(),
                self.raw_transcription.as_deref().unwrap_or(""),
            ]
            .iter()
            .any(|v| v.to_lowercase().contains(&q.to_lowercase()))
    }
}
pub fn load_settings(dir: &Path) -> Result<Settings> {
    let Some(raw) = optional(&dir.join("settings.json"))? else {
        return Ok(Settings {
            model: Model::TurboLite,
            ..Default::default()
        });
    };
    let mut settings: Settings = serde_json::from_slice(&raw)?;
    if !settings.muted_spellings.is_empty() {
        let plain = protect::secret(&settings.muted_spellings)
            .context("Cannot open private word preferences")?;
        settings.ignored = serde_json::from_str(&plain)?;
    }
    if !settings.clipboard {
        settings.paste_last = false;
    }
    settings.validate()?;
    Ok(settings)
}
pub fn save_settings(dir: &Path, s: &Settings) -> Result<()> {
    s.validate()?;
    ensure!(
        s.cloud_key.is_empty() || s.cloud_key.starts_with("dpapi:"),
        "Only encrypted keys can be stored"
    );
    ensure!(
        s.muted_spellings.is_empty() || s.muted_spellings.starts_with("dpapi:"),
        "Private word preferences require encryption"
    );
    atomic(&dir.join("settings.json"), &serde_json::to_vec_pretty(s)?)
}
pub fn mute_word(s: &mut Settings, word: &str) -> Result<()> {
    let lowercase = word.to_lowercase();
    if !s.ignored.contains(&lowercase) {
        s.ignored.push(lowercase);
    }
    s.muted_spellings = protect::store(&serde_json::to_string(&s.ignored)?)?;
    s.learned.retain(|w| !s.ignored.contains(&w.to_lowercase()));
    Ok(())
}
pub fn personal_spellings(s: &Settings, entries: &[Entry]) -> Vec<String> {
    let mut learned =
        talkty_core::vocabulary::learn(entries.iter().map(|e| e.spellings.as_slice()));
    learned.retain(|w| !s.ignored.contains(&w.to_lowercase()));
    learned
}
pub fn history(dir: &Path) -> Result<Vec<Entry>> {
    let Some(raw) = optional(&dir.join("history.dat"))? else {
        return Ok(Vec::new());
    };
    Ok(serde_json::from_slice(&protect::open(&raw)?)?)
}
/// An explicit, local console diagnostic. Imported names and arbitrary strings
/// never pass through, even for an older or malformed history file.
pub fn timing_report(entries: &[Entry]) -> Vec<serde_json::Value> {
    entries.iter().filter(|e|e.processing_ms.is_some()||e.timing.is_some()).take(20).map(|e|{
        let model=talkty_core::Model::ALL.iter().find(|m|m.info().name==e.source).copied();
        let at=chrono::DateTime::parse_from_rfc3339(&e.timestamp).ok().map(|t|t.to_rfc3339());
        serde_json::json!({"at":at,"model":model,"speechMs":(e.duration_seconds*1000.).round() as u64,
            "stopToTextMs":e.processing_ms,"timing":e.timing})
    }).collect()
}
/// Keep the newest 50 ordinary results plus anything explicitly pinned.
pub fn retain_recent(entries: &mut Vec<Entry>) {
    let mut ordinary = 0;
    entries.retain(|e| {
        if e.pinned {
            return true;
        }
        ordinary += 1;
        ordinary <= 50
    })
}
pub fn save_history(dir: &Path, entries: &[Entry]) -> Result<()> {
    atomic(
        &dir.join("history.dat"),
        &protect::seal(&serde_json::to_vec(entries)?)?,
    )
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Meta {
    pub language: String,
    pub prompt: bool,
    pub timestamp: String,
}
#[derive(Clone)]
pub struct Retry {
    pub label: String,
    pub location: Location,
}
#[derive(Clone)]
pub enum Location {
    Disk(PathBuf),
    Memory(Arc<[i16]>, Meta),
}
impl Retry {
    pub fn read(&self) -> Result<(Arc<[i16]>, Meta)> {
        match &self.location {
            Location::Memory(p, m) => Ok((p.clone(), m.clone())),
            Location::Disk(path) => {
                let bytes = fs::read(path)?;
                let (pcm, meta) = if path.extension().is_some_and(|x| x == "interrupted") {
                    salvage(&bytes)?
                } else {
                    unpack(&bytes)?
                };
                Ok((pcm.into(), meta))
            }
        }
    }
    pub fn retire(&self) -> Result<()> {
        if let Location::Disk(path) = &self.location {
            fs::remove_file(path)?
        }
        Ok(())
    }
}
pub fn retries(dir: &Path) -> Result<Vec<Retry>> {
    let folder = dir.join("retry");
    if !folder.exists() {
        return Ok(vec![]);
    }
    let mut items = Vec::new();
    for f in fs::read_dir(folder)? {
        let path = f?.path();
        if path.extension().is_some_and(|s| s == "take") {
            let label = path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            items.push(Retry {
                label,
                location: Location::Disk(path),
            })
        }
    }
    items.sort_by(|a, b| b.label.cmp(&a.label));
    Ok(items)
}
/// Only scan abandoned journals on startup, never while a writer is active.
/// A partial take is labelled as such and only available for manual review.
pub fn startup_retries(dir: &Path) -> Result<Vec<Retry>> {
    let mut list = retries(dir)?;
    let folder = dir.join("retry");
    if folder.exists() {
        for file in fs::read_dir(folder)? {
            let path = file?.path();
            if path.extension().is_some_and(|x| x == "interrupted") {
                let name = path.file_stem().unwrap_or_default().to_string_lossy();
                list.push(Retry {
                    label: format!(
                        "Interrupted · {}",
                        name.chars().take(19).collect::<String>()
                    ),
                    location: Location::Disk(path),
                });
            }
        }
    }
    Ok(list)
}
pub fn id() -> String {
    chrono::Local::now()
        .format("%Y-%m-%d %H.%M.%S%.6f")
        .to_string()
}
/// Work is fed by the coordinator in blocks while the microphone keeps running.
/// No partial file can be mistaken for a completed recording.
pub struct Journal {
    file: tempfile::NamedTempFile,
    path: PathBuf,
    label: String,
}
fn frame(file: &mut File, b: &[u8]) -> Result<()> {
    let data = protect::seal(b)?;
    file.write_all(&u32::try_from(data.len())?.to_le_bytes())?;
    file.write_all(&data)?;
    Ok(())
}
impl Journal {
    pub fn new(dir: &Path, meta: &Meta) -> Result<Self> {
        let folder = dir.join("retry");
        fs::create_dir_all(&folder)?;
        let label = id();
        let path = folder.join(format!("{label}.take"));
        let mut file = tempfile::Builder::new()
            .prefix(&format!("{label}-"))
            .suffix(".interrupted")
            .tempfile_in(folder)?;
        file.write_all(b"TLK3")?;
        frame(file.as_file_mut(), &serde_json::to_vec(meta)?)?;
        Ok(Self { file, path, label })
    }
    pub fn push(&mut self, pcm: &[i16]) -> Result<()> {
        if !pcm.is_empty() {
            frame(self.file.as_file_mut(), &audio::bytes(pcm))?
        }
        Ok(())
    }
    pub fn checkpoint(&self) -> Result<()> {
        self.file.as_file().sync_data()?;
        Ok(())
    }
    pub fn finish(mut self) -> Result<Retry> {
        self.file.write_all(&0u32.to_le_bytes())?;
        self.file.as_file().sync_all()?;
        self.file.persist_noclobber(&self.path)?;
        Ok(Retry {
            label: self.label,
            location: Location::Disk(self.path),
        })
    }
}
fn pop(data: &mut &[u8]) -> Result<Option<Vec<u8>>> {
    ensure!(data.len() >= 4, "Incomplete recording");
    let n = u32::from_le_bytes(data[..4].try_into()?) as usize;
    *data = &data[4..];
    if n == 0 {
        return Ok(None);
    }
    ensure!(n <= data.len(), "Missing recovery block");
    let (block, tail) = data.split_at(n);
    *data = tail;
    Ok(Some(protect::open(block)?))
}
fn unpack(data: &[u8]) -> Result<(Vec<i16>, Meta)> {
    let mut data = data
        .strip_prefix(b"TLK3")
        .context("Unexpected recovery format")?;
    let meta = serde_json::from_slice(&pop(&mut data)?.context("No recovery header")?)?;
    let mut samples = Vec::new();
    while let Some(block) = pop(&mut data)? {
        samples.extend(audio::pcm(&block)?)
    }
    ensure!(
        data.is_empty() && !samples.is_empty(),
        "Invalid recovery file"
    );
    Ok((samples, meta))
}
fn salvage(data: &[u8]) -> Result<(Vec<i16>, Meta)> {
    let mut data = data
        .strip_prefix(b"TLK3")
        .context("Unexpected recovery format")?;
    let meta = serde_json::from_slice(&pop(&mut data)?.context("No recovery header")?)?;
    let mut samples = Vec::new();
    // Ignore only a physically truncated tail. An intact block that fails
    // authentication is corruption and must never be treated as silence.
    while data.len() >= 4 {
        let len = u32::from_le_bytes(data[..4].try_into()?) as usize;
        if len == 0 || len > data.len() - 4 {
            break;
        }
        samples.extend(audio::pcm(&pop(&mut data)?.context("Missing block")?)?)
    }
    ensure!(
        !samples.is_empty(),
        "No complete audio blocks survived the interruption."
    );
    Ok((samples, meta))
}
fn legacy_audio(raw: &[u8], id: &str) -> Result<(Vec<i16>, Meta)> {
    let (h, floats) = if let Some(mut blob) = raw.strip_prefix(b"TLKR2") {
        let data = pop(&mut blob)?.context("No legacy header")?;
        let h: serde_json::Value = serde_json::from_slice(&data)?;
        let samples = protect::open(blob)?;
        ensure!(
            samples.len().is_multiple_of(4)
                && h["SampleCount"].as_u64() == Some((samples.len() / 4) as u64),
            "Incomplete recording"
        );
        let floats = samples
            .chunks_exact(4)
            .map(|s| f32::from_le_bytes(s.try_into().unwrap()))
            .collect::<Vec<_>>();
        (h, floats)
    } else {
        let mut h: serde_json::Value = serde_json::from_slice(&protect::open(raw)?)?;
        let floats = serde_json::from_value(h["Samples"].take())?;
        (h, floats)
    };
    ensure!(
        h["Id"]
            .as_str()
            .unwrap_or("")
            .replace('-', "")
            .eq_ignore_ascii_case(id)
            && !floats.is_empty(),
        "Recording identity mismatch"
    );
    let samples = floats
        .into_iter()
        .map(|x| (x * 32768.).round() as i16)
        .collect();
    Ok((
        samples,
        Meta {
            timestamp: h["Timestamp"].as_str().unwrap_or_default().into(),
            language: h["Language"].as_str().unwrap_or("auto").into(),
            prompt: h["PromptMode"].as_bool().unwrap_or(false),
        },
    ))
}
pub fn import_v1(
    from: &Path,
    to: &Path,
    existing: &Settings,
    mut entries: Vec<Entry>,
) -> Result<(Settings, Vec<Entry>, String)> {
    let v: serde_json::Value = serde_json::from_slice(&fs::read(from.join("settings.json"))?)?;
    let mut s = existing.clone();
    let mut note = String::new();
    if let Some(model) = v["modelProfile"].as_u64().and_then(Model::from_legacy) {
        s.select(model)
    } else {
        note.push_str("Old model unavailable. Select a model. ")
    }
    if let Some(key) = v["openRouterApiKeyEncrypted"]
        .as_str()
        .filter(|k| k.starts_with("dpapi:"))
    {
        s.cloud_key = key.into()
    }
    macro_rules! copy {($($field:ident:$key:literal),+)=>{$(if !v[$key].is_null(){s.$field=serde_json::from_value(v[$key].clone())?;})+}}
    copy!(paste:"autoPaste",clipboard:"copyToClipboard",restore:"restoreClipboardAfterPaste",near_cursor:"overlayNearTextCursor",duck:"duckVolumeWhileRecording",unload:"unloadModelWhenIdle",early:"transcribeDuringPauses",vocabulary:"useCustomVocabulary",prompt_model:"promptingModel",prompting:"promptingEnabled",models_dir:"modelsPath");
    if s.paste {
        s.clipboard = true
    }
    if let Some(level) = v["volumeDuckLevel"].as_f64() {
        s.volume = (level * 100.).clamp(0., 100.) as u8
    }
    s.backend = if v["useGpu"] == false {
        Backend::Cpu
    } else {
        Backend::Auto
    };
    let lang = if v["autoDetectLanguage"] == true {
        "auto"
    } else {
        v["language"].as_str().unwrap_or("en")
    };
    if s.model.supports(lang) {
        s.language = lang.into()
    }
    s.backup = v["cloudFallbackModel"]
        .as_u64()
        .and_then(Model::from_legacy)
        .filter(|m| m.cloud() && *m != s.model && m.supports(&s.language));
    if v["cloudFallbackModel"] == 15 {
        note.push_str("Retired Qwen backup disabled. ")
    }
    for (key, kind) in [
        ("customVocabulary", 0),
        ("textReplacements", 1),
        ("exactSpellingKeys", 2),
    ] {
        if !v[key].is_null() {
            match kind {
                0 => s.dictionary.terms = serde_json::from_value(v[key].clone())?,
                1 => s.dictionary.replace = serde_json::from_value(v[key].clone())?,
                _ => s.dictionary.exact = serde_json::from_value(v[key].clone())?,
            }
        }
    }
    s.planning = match v["promptPlanning"].as_u64() {
        Some(1) => talkty_core::Planning::Hints,
        Some(2) => talkty_core::Planning::Full,
        _ => talkty_core::Planning::Off,
    };
    s.fidelity = match v["promptFidelity"].as_u64() {
        Some(1) => Check::Record,
        Some(2) => Check::Review,
        _ => Check::Off,
    };
    s.onboarding = false;
    s.validate()?;
    if let Some(b) = optional(&from.join("history.json"))? {
        let old: Vec<Entry> = serde_json::from_slice(&b)?;
        for e in old {
            if !entries
                .iter()
                .any(|x| x.timestamp == e.timestamp && x.text == e.text)
            {
                entries.push(e)
            }
        }
    }
    let folder = from.join("Recovery");
    if folder.exists() {
        for item in fs::read_dir(folder)? {
            let path = item?.path();
            if path.extension().is_none_or(|x| x != "recording") {
                continue;
            }
            let id = path
                .file_stem()
                .and_then(|s| s.to_str())
                .context("Recording ID")?;
            if !id.chars().all(|c| c.is_ascii_hexdigit()) || id.len() != 32 {
                bail!("Invalid legacy recording ID")
            }
            let target = to.join("retry").join(format!("v1-{id}.take"));
            if target.exists() {
                continue;
            }
            if let Ok((pcm, meta)) = legacy_audio(&fs::read(&path)?, id) {
                let mut j = Journal::new(to, &meta)?;
                j.path = target;
                j.push(&pcm)?;
                j.finish()?;
            } else {
                note.push_str("One unreadable recording remains in v1. ")
            }
        }
    }
    save_history(to, &entries)?;
    save_settings(to, &s)?;
    Ok((s, entries, note))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupted_journal_requires_manual_recovery() {
        let t = tempfile::tempdir().unwrap();
        let mut j = Journal::new(t.path(), &Meta::default()).unwrap();
        j.push(&[1, 2, 3]).unwrap();
        j.checkpoint().unwrap();
        j.file.write_all(&[32, 0, 0, 0, 4]).unwrap();
        j.file.keep().unwrap();
        assert!(retries(t.path()).unwrap().is_empty());
        let r = startup_retries(t.path()).unwrap().pop().unwrap();
        assert!(r.label.starts_with("Interrupted"));
        assert_eq!(&*r.read().unwrap().0, &[1, 2, 3]);
    }
    #[test]
    fn chunks_survive_restart_and_detect_truncation() {
        let dir = tempfile::tempdir().unwrap();
        let mut j = Journal::new(
            dir.path(),
            &Meta {
                language: "hr".into(),
                ..Default::default()
            },
        )
        .unwrap();
        j.push(&[1, 2, -300]).unwrap();
        assert!(retries(dir.path()).unwrap().is_empty());
        j.push(&[4, 5]).unwrap();
        j.finish().unwrap();
        let r = retries(dir.path()).unwrap().pop().unwrap();
        let (p, m) = r.read().unwrap();
        assert_eq!(m.language, "hr");
        assert_eq!(&*p, &[1, 2, -300, 4, 5]);
        if let Location::Disk(p) = &r.location {
            let mut b = fs::read(p).unwrap();
            b.pop();
            assert!(unpack(&b).is_err())
        }
        r.retire().unwrap();
        assert!(retries(dir.path()).unwrap().is_empty())
    }
    #[test]
    fn independent_import() {
        let old = tempfile::tempdir().unwrap();
        let new = tempfile::tempdir().unwrap();
        let raw=br#"{"modelProfile":16,"language":"bs","cloudFallbackModel":15,"customVocabulary":[],"textReplacements":{},"autoPaste":true}"#;
        fs::write(old.path().join("settings.json"), raw).unwrap();
        fs::write(
            old.path().join("history.json"),
            br#"[{"text":"private example","timestamp":"today","originalRecognition":"source"}]"#,
        )
        .unwrap();
        let (s, _, note) = import_v1(old.path(), new.path(), &Settings::default(), vec![]).unwrap();
        assert!(note.contains("Qwen"));
        assert_eq!(s.model, Model::Mai);
        assert_eq!(s.language, "bs");
        assert!(s.dictionary.terms.is_empty());
        assert_eq!(history(new.path()).unwrap()[0].original(), "source");
        assert_eq!(fs::read(old.path().join("settings.json")).unwrap(), raw);
        assert!(
            !String::from_utf8_lossy(&fs::read(new.path().join("history.dat")).unwrap())
                .contains("private example")
        );
    }

    #[test]
    fn v1_encrypted_header_and_float_samples_roundtrip() {
        let id = "e7f6d12f69a7413289ae406aa60a8190";
        let mut b = b"TLKR2".to_vec();
        let header = serde_json::json!({"Id":id,"Timestamp":"2026-10-12","SampleCount":3,"PromptMode":true,"Language":"hr"});
        let h = protect::seal(&serde_json::to_vec(&header).unwrap()).unwrap();
        b.extend((h.len() as u32).to_le_bytes());
        b.extend(h);
        let samples = [-1.0_f32, 0.5, 32767. / 32768.];
        b.extend(
            protect::seal(
                &samples
                    .iter()
                    .flat_map(|x| x.to_le_bytes())
                    .collect::<Vec<_>>(),
            )
            .unwrap(),
        );
        let (raw, meta) = legacy_audio(&b, id).unwrap();
        assert_eq!(raw, [-32768, 16384, 32767]);
        assert_eq!(meta.language, "hr");
        assert!(meta.prompt);
        assert!(legacy_audio(&b, "wrong").is_err());
        b.pop();
        assert!(legacy_audio(&b, id).is_err());
    }
    #[test]
    fn unknown_settings_are_not_silently_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let s = Settings {
            cloud_key: "unsaved".into(),
            ..Default::default()
        };
        assert!(save_settings(dir.path(), &s).is_err());
        fs::write(dir.path().join("settings.json"), b"not valid").unwrap();
        assert!(load_settings(dir.path()).is_err());
    }
}

#[cfg(test)]
mod pin_tests {
    use super::*;
    #[test]
    fn encrypted_learning_and_forgetting_survive_restart() {
        let dir = tempfile::tempdir().unwrap();
        let data = vec![
            Entry {
                spellings: vec!["AcmeCloud".to_owned()],
                ..Default::default()
            };
            2
        ];
        save_history(dir.path(), &data).unwrap();
        let entries = history(dir.path()).unwrap();
        let mut s = Settings::default();
        assert_eq!(personal_spellings(&s, &entries), ["AcmeCloud"]);
        mute_word(&mut s, "AcmeCloud").unwrap();
        save_settings(dir.path(), &s).unwrap();
        let raw = std::fs::read_to_string(dir.path().join("settings.json")).unwrap();
        assert!(!raw.to_lowercase().contains("acmecloud"));
        let loaded = load_settings(dir.path()).unwrap();
        assert!(personal_spellings(&loaded, &entries).is_empty());
        assert_eq!(loaded.ignored, ["acmecloud"]);
        assert!(
            serde_json::from_str::<Entry>(r#"{"text":"An older transcript"}"#)
                .unwrap()
                .spellings
                .is_empty()
        );
    }
    #[test]
    fn archive_preserves_kept_entries() {
        let mut entries: Vec<_> = (0..60)
            .map(|id| Entry {
                id: id.to_string(),
                pinned: id == 58,
                ..Default::default()
            })
            .collect();
        retain_recent(&mut entries);
        assert_eq!(entries.len(), 51);
        assert_eq!(entries[50].id, "58");
        assert_eq!(entries[49].id, "49")
    }
    #[test]
    fn older_history_has_no_pin_or_fake_time() {
        let e: Entry = serde_json::from_str(r#"{"text":"Version one"}"#).unwrap();
        assert!(!e.pinned);
        assert_eq!(e.processing_ms, None);
        assert!(e.timing.is_none());
        assert!(timing_report(&[e]).is_empty());
    }
}

#[cfg(test)]
mod timing_tests {
    use super::*;
    #[test]
    fn timing_report_never_prints_untrusted_fields() {
        let mut e = Entry {
            timestamp: "sensitive".into(),
            source: "sensitive".into(),
            text: "sensitive".into(),
            note: "sensitive".into(),
            original_recognition: Some("sensitive".into()),
            spellings: vec!["sensitive".into()],
            processing_ms: Some(521),
            duration_seconds: 1.75,
            ..Default::default()
        };
        e.timing = Some(Timing {
            response_ms: Some(450),
            requests: 1,
            ..Default::default()
        });
        let rows = timing_report(&[e]);
        assert!(!serde_json::to_string(&rows).unwrap().contains("sensitive"));
        assert_eq!(rows[0]["stopToTextMs"], 521);
        assert_eq!(rows[0]["timing"]["responseMs"], 450);
        assert_eq!(rows[0]["speechMs"], 1750);
    }
}
