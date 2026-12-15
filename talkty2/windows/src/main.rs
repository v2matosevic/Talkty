#![windows_subsystem = "windows"]
mod app;
mod hud;
mod icons;
mod motion;
mod native;
mod paint;
mod review;
mod verify;
mod view;
fn main() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--speech-worker")
    {
        if talkty_engine::worker::serve().is_err() {
            std::process::exit(2)
        }
        return;
    }
    if let Err(e) = launch() {
        if std::env::args_os()
            .nth(1)
            .is_none_or(|a| a == "--show" || a == "--startup")
        {
            native::error(&format!("{e:#}"))
        }
        eprintln!("{e:#}");
        std::process::exit(1)
    }
}
fn launch() -> anyhow::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let mode = args.next();
    if mode.as_deref() == Some(std::ffi::OsStr::new("--timings")) {
        let rows = talkty::store::history(&talkty::store::root()?)?;
        for entry in talkty::store::timing_report(&rows) {
            println!("{entry}");
        }
        return Ok(());
    }
    if mode.as_deref() == Some(std::ffi::OsStr::new("--verify-access")) {
        return verify::access();
    }
    if mode.as_deref() == Some(std::ffi::OsStr::new("--verify-switch")) {
        return app::exercise_switch(args.map(std::path::PathBuf::from).collect());
    }
    if mode.as_deref() == Some(std::ffi::OsStr::new("--verify-flow")) {
        return app::exercise(args.map(std::path::PathBuf::from).collect());
    }
    if mode.as_deref().is_some_and(|s| s == "--verify-ui") {
        let folder = args
            .next()
            .ok_or_else(|| anyhow::anyhow!("Pass a render directory"))?;
        return verify::screens(std::path::Path::new(&folder));
    }
    let startup = mode.as_deref().is_some_and(|s| s == "--startup");
    let show = mode.as_deref().is_some_and(|s| s == "--show");
    anyhow::ensure!(startup || show || mode.is_none(), "Unsupported option");
    app::run(startup, show)
}
