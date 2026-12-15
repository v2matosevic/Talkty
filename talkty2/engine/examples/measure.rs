//! Opt-in local measurement. Prints the transcripts of explicitly supplied test files only.
use anyhow::{Result, ensure};
use std::{path::Path, sync::atomic::AtomicBool, time::Instant};
use talkty_core::{Backend, audio};
use talkty_engine::whisper::Whisper;
fn main() -> Result<()> {
    let args = std::env::args().collect::<Vec<_>>();
    ensure!(
        args.len() >= 5,
        "measure <runtime-root> <Cuda|Vulkan|Cpu> <model.bin> <test.wav>..."
    );
    let backend = serde_json::from_value::<Backend>(args[2].clone().into())?;
    let start = Instant::now();
    let mut w = Whisper::open(Path::new(&args[1]), Path::new(&args[3]), backend)?;
    let cancel = AtomicBool::new(false);
    println!("load_ms={}", start.elapsed().as_millis());
    for path in &args[4..] {
        let pcm = audio::read_wave(&std::fs::read(path)?)?;
        for i in 0..4 {
            let start = Instant::now();
            let text = w.decode(&pcm, "en", "", false, &cancel)?;
            println!(
                "{}",
                serde_json::json!({"iteration":i,"duration_ms":pcm.len()/16,"decode_ms":start.elapsed().as_millis(),"text":text})
            );
        }
    }
    Ok(())
}
