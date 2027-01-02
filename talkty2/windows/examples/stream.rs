//! Replay only synthetic test WAVs through the resident worker, at mic speed.
use anyhow::{Context, Result, ensure};
use talkty::pipeline::{Host, Input, Job, Mode};
use talkty_core::{Backend, Model, Settings, audio};
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).is_some_and(|s| s == "--speech-worker") {
        return talkty_engine::worker::serve();
    }
    ensure!(
        args.len() >= 4,
        "stream <cuda-root> <models-dir> <fixture.wav>..."
    );
    let scratch = tempfile::tempdir()?;
    let host = Host::new(scratch.path().into(), args[1].clone().into());
    let settings = Settings {
        model: Model::TurboLite,
        backend: Backend::Cuda,
        language: "auto".into(),
        models_dir: args[2].clone(),
        early: true,
        paste: true,
        ..Default::default()
    };
    let (tx, rx) = std::sync::mpsc::channel();
    host.warm(&settings, move |r| {
        let _ = tx.send(r);
    });
    println!("{}", rx.recv()??);
    for f in &args[3..] {
        let samples = audio::read_wave(&std::fs::read(f)?)?;
        // The second row decodes the same audio in one pass, for comparison.
        for (kind, input) in [
            ("stream", Input::PacedFixture(samples.clone())),
            ("whole", Input::Fixture(samples)),
        ] {
            let out = host.run(
                Job {
                    input,
                    control: Default::default(),
                    settings: settings.clone(),
                    mode: Mode::Dictation,
                },
                |_| {},
            );
            let item = out.entry.context(out.message)?;
            let time = item.timing.context("missing timing")?;
            println!(
                "{f} {kind} wait={} reused={} {}",
                time.recognition_wait_ms, time.reused_pause, item.text
            );
        }
    }
    host.shutdown()
}
