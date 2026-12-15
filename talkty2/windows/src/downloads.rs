//! Downloads use fixed origins, a resumable partial file and pinned SHA-256.
//! Unpack only expected members and publish atomically from a sibling directory.
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use talkty_core::Model;
const CUDA: &str = "https://github.com/v2matosevic/Talkty/releases/download/cuda-pack-cu13/TalktyCudaPack-cu13-win-x64.zip";
const CUDA_HASH: &str = "76f705fed65d68c28ae299bad26e9bafb8e77361cbdb22dd4749ce0cc5723cec";
// Model repositories' LFS metadata and release asset digests, pinned 2026-12-15.
fn digest(model: Model) -> Result<&'static str> {
    use Model::*;
    Ok(match model {
        Base => "a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002",
        TurboLite => "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
        Turbo => "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
        Large => "64d182b440b98d5203c4f9bd541544d84c605196c4f7b845dfa11fb23594d1e2",
        MediumLite => "76733e26ad8fe1c7a5bf7531a9d41917b2adc0f20f2e4f5531688a8c6cd88eb0",
        Medium => "cc37e93478338ec7700281a7ac30a10128929eb8f427dda2e865faa8f6da4356",
        SmallLite => "bfdff4894dcb76bbf647d56263ea2a96645423f1669176f4844a1bf8e478ad30",
        Small => "c6138d6d58ecc8322097e0f987c32f1be8bb0a18532a3f88f734d1bbf9c41e5d",
        Tiny => "921e4cf8686fdd993dcd081a5da5b6c365bfde1162e72b08d75ac75289920b1f",
        Distil => "2883a11b90fb10ed592d826edeaee7d2929bf1ab985109fe9e1e7b4d2b69a298",
        Sense => "7d1efa2138a65b0b488df37f8b89e3d91a60676e416f515b952358d83dfd347e",
        _ => bail!("Cloud models run remotely"),
    })
}
fn verify(file: &Path, expected: &str) -> Result<()> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(file)?, &mut hash)?;
    ensure!(
        format!("{:x}", hash.finalize()) == expected,
        "Incomplete or changed download. Integrity check failed."
    );
    Ok(())
}
pub fn install(
    target: &Path,
    model: Option<Model>,
    cancel: &AtomicBool,
    progress: impl Fn(u64, u64),
) -> Result<()> {
    let parent = target.parent().context("No target directory")?;
    ensure!(!target.exists(), "Already installed");
    fs::create_dir_all(parent)?;
    let (url, expected) = match model {
        Some(m) => (m.download().context("No model download")?, digest(m)?),
        None => (CUDA.into(), CUDA_HASH),
    };
    let part = target.with_added_extension("partial");
    let offset = fs::metadata(&part).map_or(0, |m| m.len());
    let client = reqwest::blocking::Client::builder()
        .https_only(true)
        .user_agent("Talkty/2")
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(3600))
        .build()?;
    let mut request = client.get(&url);
    if offset > 0 {
        request = request.header("Range", format!("bytes={offset}-"))
    }
    let mut response = request.send()?;
    if response.status().as_u16() != 416 {
        response = response.error_for_status()?;
        let resume = response.status().as_u16() == 206;
        let mut n = if resume { offset } else { 0 };
        let total = response.content_length().unwrap_or_default() + n;
        let mut out = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(!resume)
            .append(resume)
            .open(&part)?;
        let mut buf = vec![0u8; 256 * 1024];
        let mut last = 0;
        loop {
            ensure!(
                !cancel.load(Ordering::Acquire),
                "Download paused. Select Download to resume."
            );
            let count = response.read(&mut buf)?;
            if count == 0 {
                break;
            }
            out.write_all(&buf[..count])?;
            n += count as u64;
            ensure!(n < 4_000_000_000, "Unexpected download size");
            if n - last > 2_000_000 {
                progress(n, total);
                last = n
            }
        }
        out.sync_all()?;
    }
    progress(0, 0);
    if let Err(e) = verify(&part, expected) {
        let quarantine = part.with_added_extension(uuid::Uuid::new_v4().to_string());
        fs::rename(&part, quarantine)?;
        return Err(e);
    }
    ensure!(!target.exists(), "The target appeared while downloading");
    match model {
        Some(Model::Sense) => {
            let tmp = tempfile::tempdir_in(parent)?;
            let mut archive = tar::Archive::new(bzip2::read::BzDecoder::new(File::open(&part)?));
            for e in archive.entries()? {
                let mut e = e?;
                if !e.header().entry_type().is_file() {
                    continue;
                }
                let path = e.path()?.to_path_buf();
                if let Some(name @ ("model.int8.onnx" | "model.onnx" | "tokens.txt")) =
                    path.file_name().and_then(|s| s.to_str())
                {
                    io::copy(&mut e, &mut File::create_new(tmp.path().join(name))?)?;
                }
            }
            ensure!(
                tmp.path().join("tokens.txt").exists()
                    && (tmp.path().join("model.int8.onnx").exists()
                        || tmp.path().join("model.onnx").exists()),
                "Incomplete SenseVoice archive"
            );
            fs::rename(tmp.path(), target)?;
        }
        Some(_) => {
            fs::rename(&part, target)?;
            return Ok(());
        }
        None => {
            let tmp = tempfile::tempdir_in(parent)?;
            let mut zip = zip::ZipArchive::new(File::open(&part)?)?;
            for name in [
                "cublas64_13.dll",
                "cublasLt64_13.dll",
                "cudart64_13.dll",
                "runtimes/cuda/win-x64/ggml-base-whisper.dll",
                "runtimes/cuda/win-x64/ggml-cpu-whisper.dll",
                "runtimes/cuda/win-x64/ggml-cuda-whisper.dll",
                "runtimes/cuda/win-x64/ggml-whisper.dll",
                "runtimes/cuda/win-x64/whisper.dll",
            ] {
                let output = tmp.path().join(name);
                fs::create_dir_all(output.parent().unwrap())?;
                let index = zip
                    .file_names()
                    .position(|f| f.replace('\\', "/") == name)
                    .context("CUDA runtime file missing")?;
                io::copy(&mut zip.by_index(index)?, &mut File::create_new(output)?)?;
            }
            fs::rename(tmp.path(), target)?;
        }
    }
    fs::remove_file(part)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manifest() {
        for &m in Model::ALL {
            assert_eq!(m.cloud(), digest(m).is_err());
            if let Ok(hash) = digest(m) {
                assert_eq!(hash.len(), 64);
                assert!(hash.chars().all(|c| c.is_ascii_hexdigit()))
            }
        }
    }
    #[test]
    fn reject_corrupt() {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(b"abc").unwrap();
        assert!(verify(f.path(), CUDA_HASH).is_err())
    }
}
