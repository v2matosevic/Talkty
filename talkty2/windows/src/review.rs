//! Bound optional paid fidelity checks across restarts without blocking paste.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{path::Path, sync::Mutex};
use talkty::{
    protect,
    store::{self, Entry},
};
use talkty_core::Settings;
#[derive(Serialize, Deserialize, Default)]
struct Ledger {
    date: String,
    used: u64,
    records: Vec<Record>,
}
#[derive(Serialize, Deserialize)]
struct Record {
    at: i64,
    hash: String,
    entry: String,
    concerns: Vec<String>,
    cost: Option<f64>,
}
static OWNER: Mutex<()> = Mutex::new(());
pub fn check(dir: &Path, s: &Settings, e: &Entry) -> Result<Vec<String>> {
    let _owner = OWNER.lock().unwrap();
    let path = dir.join("reviews.dat");
    let mut book = if path.exists() {
        serde_json::from_slice::<Ledger>(&protect::open(&std::fs::read(&path)?)?)?
    } else {
        Ledger::default()
    };
    let now = chrono::Utc::now();
    let day = now.format("%Y-%m-%d").to_string();
    let at = now.timestamp();
    if book.date != day {
        book.date = day;
        book.used = 0
    }
    let original = e
        .raw_transcription
        .as_deref()
        .unwrap_or_else(|| e.original());
    let hash = format!("{:x}", Sha256::digest(format!("{original}\0{}", e.text)));
    let recent: Vec<_> = book.records.iter().filter(|x| at - x.at < 60).collect();
    ensure!(
        book.used + 2000 <= 250000 && recent.len() < 20 && !recent.iter().any(|r| r.hash == hash),
        "Fidelity check deferred"
    );
    book.used += 2000;
    book.records.insert(
        0,
        Record {
            at,
            hash,
            entry: e.id.clone(),
            concerns: vec![],
            cost: None,
        },
    );
    book.records.truncate(200);
    let persist = |b: &Ledger| store::atomic(&path, &protect::seal(&serde_json::to_vec(b)?)?);
    persist(&book)?;
    let (messages, cost) =
        talkty_engine::prompt::review(&protect::secret(&s.cloud_key)?, original, &e.text)?;
    if let Some(value) = cost {
        book.used = book
            .used
            .saturating_sub(2000)
            .saturating_add((value * 1000000.).ceil() as u64)
    }
    book.records[0].concerns = messages.clone();
    book.records[0].cost = cost;
    persist(&book)?;
    Ok(messages)
}
