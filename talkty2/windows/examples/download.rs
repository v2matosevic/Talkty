use anyhow::{Result, ensure};
use talkty_core::Model;
fn main() -> Result<()> {
    let args = std::env::args().collect::<Vec<_>>();
    ensure!(args.len() == 3, "download <model> <destination directory>");
    let m: Model = serde_json::from_value(args[1].clone().into())?;
    ensure!(!m.cloud(), "Local models only");
    let dir = std::path::Path::new(&args[2]);
    talkty::downloads::install(
        &dir.join(m.info().id),
        Some(m),
        &Default::default(),
        |_, _| {},
    )
}
