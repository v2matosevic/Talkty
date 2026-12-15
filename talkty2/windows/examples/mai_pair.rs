//! Paid, explicitly opted-in, one-shot synthetic comparison. No profile
//! vocabulary, no retries, no alternate clips, no transcript or key in the log.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{io::Write, path::PathBuf, sync::atomic::AtomicBool, time::Instant};
use talkty_core::{Model, Settings, audio};
use talkty_engine::cloud;

#[derive(Deserialize)]
struct KeyOnly {
    cloud_key: String,
}
fn normalized(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}
fn main() -> Result<()> {
    ensure!(
        std::env::args().nth(1).as_deref() == Some("--paid-mai-pair"),
        "Needs explicit approval for up to $0.02 in synthetic MAI calls"
    );
    let file = std::fs::read("evidence/voice0.wav")?;
    ensure!(
        format!("{:X}", Sha256::digest(&file))
            == "4228B26A8A2A1C2BA1ABC2ED1963E2FDA90D179E5C6D8B4B62AD31D3DFB174DD",
        "Unexpected synthetic clip"
    );
    let pcm = audio::read_wave(&file)?;
    ensure!(
        (7 * 16000..=10 * 16000).contains(&pcm.len()),
        "Unexpected duration"
    );
    let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("Missing runtime")?)
        .join("Programs/Talkty2-CUDA");
    let cancel = AtomicBool::new(false);
    talkty_engine::opus::encode(&root, &pcm, &cancel)?;
    let start = Instant::now();
    cloud::preconnect()?;
    println!(
        "anonymous connection {} ms · {} frames",
        start.elapsed().as_millis(),
        pcm.len()
    );
    let path = PathBuf::from(std::env::var_os("APPDATA").context("Missing profile")?)
        .join("Talkty2/settings.json");
    let saved: KeyOnly = serde_json::from_slice(&std::fs::read(path)?)?;
    let key = talkty::protect::secret(&saved.cloud_key)?;
    let mut log = std::fs::File::create_new("evidence/mai-pair-alpha4.jsonl")?;
    let mut total: f64 = 0.;
    let reference = normalized(
        "Keep the phone number optional. Do not publish the website until Friday. Check the mobile layout one more time.",
    );
    // Both models listed at $0.10/hour. Reserve over a full minute per
    // request, including the first one. Unknown usage or any error stops here.
    let mut pair = [Model::Mai, Model::Mai25];
    for round in 1..=5 {
        for model in pair {
            ensure!(total + 0.002 <= 0.02, "Spend ceiling");
            let settings = Settings {
                model,
                language: "auto".into(),
                ..Default::default()
            };
            let req = cloud::Request {
                root: &root,
                key: &key,
                settings: &settings,
                pcm: &pcm,
                cancel: &cancel,
            };
            let now = Instant::now();
            let t = req.once(model, false)?;
            let ms = now.elapsed().as_millis() as u64;
            let cost = t.cost.context("No price returned")?;
            ensure!((0.0..=0.002).contains(&cost), "Unexpected charge");
            total += cost;
            let row = serde_json::json!({"model":model,"round":round,"ms":ms,"request_ms":t.network_ms as u64,"cost":cost,"sum":total,"format":t.format,"words_match":normalized(&t.text)==reference});
            writeln!(log, "{row}")?;
            log.sync_data()?;
            println!("{row}");
        }
        pair.reverse();
    }
    Ok(())
}
