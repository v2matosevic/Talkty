//! Explicit paid comparison. Only two short fixture files, no retries or real dictation.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{io::Write, path::Path, sync::atomic::AtomicBool, time::Instant};
use talkty_core::{Model, Settings, audio};
use talkty_engine::{cloud, opus};
#[derive(Deserialize)]
struct Legacy {
    #[serde(rename = "openRouterApiKeyEncrypted")]
    key: String,
}
fn main() -> Result<()> {
    let root = std::env::args_os()
        .nth(1)
        .context("Supply the runtime directory")?;
    let dir = Path::new("evidence");
    let clips =
        ["voice0.wav", "voice1.wav"].map(|file| audio::read_wave(&std::fs::read(dir.join(file))?));
    let [a, b] = clips;
    let clips = [a?, b?];
    let cancel = AtomicBool::new(false);
    for (i, p) in clips.iter().enumerate() {
        ensure!(
            (16000..=16000 * 12).contains(&p.len()),
            "Unexpected fixture duration"
        );
        let data = opus::encode(Path::new(&root), p, &cancel)?;
        std::fs::write(dir.join(format!("voice{i}.opus")), data)?;
    }
    if std::env::args().nth(2).as_deref() != Some("--paid-synthetic") {
        println!("Opus only. No cloud requests.");
        return Ok(());
    }
    let file = std::path::PathBuf::from(std::env::var_os("APPDATA").context("Missing app data")?)
        .join("Talkty/settings.json");
    let key =
        talkty::protect::secret(&serde_json::from_slice::<Legacy>(&std::fs::read(file)?)?.key)?;
    let mut log = std::fs::File::create_new(dir.join("comparison.jsonl"))?;
    let mut total = 0.;
    let mut failed = Vec::new();
    cloud::prepare();
    let mut models = [Model::Mai, Model::Mai25, Model::CloudTurbo, Model::Scribe];
    for round in 0..3 {
        for (i, p) in clips.iter().enumerate() {
            for &model in &models {
                if failed.contains(&model) {
                    continue;
                }
                ensure!(total < 0.06, "Reached conservative spend threshold");
                let settings = Settings {
                    model,
                    language: "en".into(),
                    ..Default::default()
                };
                let req = cloud::Request {
                    root: Path::new(&root),
                    key: &key,
                    settings: &settings,
                    pcm: p,
                    cancel: &cancel,
                };
                let start = Instant::now();
                let mut row = serde_json::json!({"model":model,"round":round,"clip":i});
                match req.once(model, false) {
                    Ok(t) => {
                        total += t.cost.unwrap_or(0.002);
                        row["text"] = t.text.into();
                        row["cost"] = t.cost.into();
                        row["format"] = t.format.into();
                        row["network_ms"] = (t.network_ms as u64).into();
                    }
                    Err(e) => {
                        failed.push(model);
                        total += 0.002;
                        row["error"] = e.to_string().into()
                    }
                }
                row["ms"] = (start.elapsed().as_millis() as u64).into();
                writeln!(log, "{row}")?;
                log.flush()?;
                println!("{row}");
            }
            models.rotate_left(1);
        }
    }
    Ok(())
}
