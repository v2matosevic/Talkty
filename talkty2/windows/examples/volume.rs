//! Explicit, short level-only check, no audio source or mic.
use anyhow::{Result, ensure};
use std::time::Duration;
use talkty::capture::{output_level, playback::Playback};
fn main() -> Result<()> {
    ensure!(
        std::env::args().nth(1).as_deref() == Some("--check-30"),
        "Pass --check-30 for a brief volume dip."
    );
    let player = Playback::start()?;
    player.when_idle()?;
    let count = if std::env::args().nth(2).as_deref() == Some("--series") {
        5
    } else {
        1
    };
    for _ in 0..count {
        use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, IsWindowVisible};
        unsafe {
            let hud = FindWindowW(
                windows_sys::w!("Version2.Talkty.Desktop.2"),
                windows_sys::w!("Talkty overlay"),
            );
            ensure!(
                hud.is_null() || IsWindowVisible(hud) == 0,
                "Talkty is active"
            );
        }
        let mut guard = player.lower(30)?;
        let report = guard
            .receipt()
            .unwrap()
            .recv_timeout(Duration::from_secs(3))??;
        let start = report.original;
        let applied = output_level()?;
        drop(guard);
        player.when_idle()?;
        println!(
            "target reached {:.3} ms",
            report.elapsed.as_secs_f64() * 1000.
        );
        let restored = output_level()?;
        println!("original {start:.3}, reduced {applied:.3}, restored {restored:.3}");
        ensure!((restored - start).abs() < 0.003, "Endpoint volume changed");
        ensure!(
            start > 0.01 && (applied - start * 0.3).abs() < 0.01,
            "No measurable attenuation"
        );
    }
    Ok(())
}
