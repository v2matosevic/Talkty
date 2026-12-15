//! Exercise the real child process and the final text path without desktop effects.
use anyhow::{Context, Result, ensure};
use std::{path::PathBuf, sync::Arc, time::Instant};
use talkty::pipeline::{Host, Input, Job, Mode};
use talkty_core::{Backend, Model, Settings, audio};
fn main() -> Result<()> {
    let args = std::env::args().collect::<Vec<_>>();
    if args.get(1).is_some_and(|s| s == "--speech-worker") {
        return talkty_engine::worker::serve();
    }
    ensure!(
        args.len() == 6,
        "local <root> <model> <backend> <models-dir> <fixture.wav>"
    );
    let model = serde_json::from_value::<Model>(args[2].clone().into())?;
    let backend = serde_json::from_value::<Backend>(args[3].clone().into())?;
    ensure!(!model.cloud(), "Local models only");
    let scratch = tempfile::tempdir()?;
    let h = Host::new(scratch.path().into(), PathBuf::from(&args[1]));
    let s = Settings {
        model,
        backend,
        models_dir: args[4].clone(),
        language: "en".into(),
        paste: false,
        clipboard: true,
        ..Default::default()
    };
    let audio = audio::read_wave(&std::fs::read(&args[5])?)?;
    for i in 0..4 {
        let now = Instant::now();
        let first = std::cell::Cell::new(0);
        let out = h.run(
            Job {
                input: Input::Fixture(audio.clone()),
                control: Arc::default(),
                settings: s.clone(),
                mode: Mode::Dictation,
            },
            |p| {
                if let talkty::pipeline::Progress::FirstSegment(t) = p
                    && !t.is_empty()
                {
                    first.set(first.get() + 1)
                }
            },
        );
        let item = out.entry.context(out.message)?;
        if model != Model::Sense {
            ensure!(first.get() == 1, "Expected one manual clipboard segment");
        }
        println!(
            "run={i} ms={} text={}",
            now.elapsed().as_millis(),
            item.text
        );
    }
    Ok(())
}
