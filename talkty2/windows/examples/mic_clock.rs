//! Timing only. Never accumulates, stores or sends samples.
use anyhow::{Result, ensure};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};
use talkty::capture::{Stream, microphones};
fn main() -> Result<()> {
    println!("active_inputs={}", microphones()?.len());
    ensure!(
        std::env::args().nth(1).as_deref() == Some("--measure"),
        "Use --measure to open the default microphone"
    );
    for _ in 0..5 {
        // Never start a diagnostic while the normal app is making a take.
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
        let clock = Instant::now();
        let stop = AtomicBool::new(false);
        let stream = Stream::start("")?;
        let opened = clock.elapsed();
        let mut first = None;
        let mut frames = 0;
        let gaps = stream.run(&stop, |pcm| {
            first.get_or_insert_with(|| clock.elapsed());
            frames += pcm.len();
            if frames >= 4000 {
                stop.store(true, Ordering::Release)
            }
            Ok(())
        })?;
        println!("open={opened:?} first={first:?} frames={frames} discontinuity={gaps}");
    }
    Ok(())
}
