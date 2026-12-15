//! Native offscreen harness with an isolated data directory and synthetic entries.
use crate::{
    native::{self, Edit},
    paint::*,
    view::*,
};
use anyhow::{Context, Result, ensure};
use talkty::{pipeline::Host, store::Entry};
use talkty_core::{Model, Settings};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub fn screens(folder: &std::path::Path) -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let hwnd = native::create(true)?.context("Render window unavailable")?;
    let pill = native::overlay_window(true)?;
    unsafe {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    std::fs::create_dir_all(folder)?;
    let host = Host::new(
        scratch.path().join("settings"),
        scratch.path().join("runtime"),
    );
    let mut view = View::new(
        host,
        Settings {
            model: Model::TurboLite,
            shortcut: "Alt+Q".into(),
            duck: true,
            ..Default::default()
        },
        vec![],
        vec![],
    );
    view.cuda = true;
    let dpi = native::dpi(hwnd);
    view.page = Page::Models(false);
    view.runtime = "Set up".into();
    view.motion.reduced = true;
    view.motion.to(view.tab());
    let mut setup = Canvas::new(W, H, dpi)?;
    view.render(&mut setup);
    ensure!(
        view.hit((460, 231)) == Some(Act::Download(Some(Model::TurboLite))),
        "Missing first model download"
    );
    setup.png(&folder.join("first-run.png"))?;
    view.installed = vec![Model::TurboLite, Model::Turbo, Model::Large];
    for (name, page) in [
        ("empty", Page::Home),
        ("home", Page::Home),
        ("models", Page::Models(false)),
        ("cloud", Page::Models(true)),
        ("book-empty", Page::Lexicon(Book::Hints)),
        ("book", Page::Lexicon(Book::Hints)),
        ("rules", Page::Lexicon(Book::Rules)),
        ("learned", Page::Lexicon(Book::Learned)),
        ("words", Page::Words),
        ("settings", Page::Settings),
        ("audio", Page::Audio),
        ("account", Page::Cloud),
        ("help", Page::Help),
        ("access", Page::Permissions),
        ("behavior", Page::Behavior),
        ("speed", Page::Speed),
        ("general", Page::General),
        ("delivery", Page::Destination),
        ("detail", Page::Detail(0)),
        ("spell", Page::Spell),
        ("retry", Page::Retry),
    ] {
        if name == "home" {
            view.history = [
                "Keep the phone number optional. Do not publish the website until Friday.",
                "Change the timeout from 15 seconds to 50 seconds.",
                "Use TypeScript and PostgreSQL.",
                "Test the mobile layout.",
                "Keep the staging site private.",
                "Reply to the design feedback.",
                "Enable dark mode in the editor.",
                "Check the profile page.",
            ]
            .iter()
            .map(|t| Entry {
                text: t.to_string(),
                timestamp: "2026-12-15T13:02:54+01:00".into(),
                source: "Turbo Q5".into(),
                ..Default::default()
            })
            .collect();
        }
        if name == "home" {
            view.history[0].pinned = true;
            for (i, e) in view.history.iter_mut().enumerate() {
                e.timestamp =
                    (chrono::Local::now() - chrono::Duration::minutes(i as i64 * 24)).to_rfc3339();
                e.processing_ms = Some(304 + 32 * i as u64);
            }
        }
        if name == "detail" {
            view.history[0].source = Model::Mai25.info().name.into();
            view.history[0].processing_ms = Some(496);
            view.history[0].timing = Some(talkty::store::Timing {
                response_ms: Some(461),
                requests: 1,
                ..Default::default()
            });
        }
        if name == "cloud" {
            view.s.select(Model::Mai);
            ensure!(
                view.needs_key() && view.runtime_badge() == ("Add key", AMBER),
                "Unconfigured cloud model looks ready"
            );
        }
        if name == "book-empty" {
            view.s.select(Model::Turbo);
        }
        if name == "book" {
            for word in ["Codex", "Hephaestus", "Talkty"] {
                view.s.dictionary.add_hint(word);
            }
        }
        if name == "learned" {
            for t in view.history.iter_mut().take(3) {
                t.spellings = vec!["AcmeCloud".to_owned(), "Šibenik".to_owned()];
            }
            view.s.learned =
                talkty_core::vocabulary::learn(view.history.iter().map(|e| e.spellings.as_slice()));
        }
        if page == Page::Permissions {
            native::storage_probe(scratch.path())?;
            view.access = [
                native::microphone_policy().into(),
                "Render test only".into(),
                "No clipboard write".into(),
                "Read and write OK".into(),
            ];
        }
        view.page = page;
        view.runtime = if view.s.model.cloud() {
            "Cloud"
        } else {
            "CUDA"
        }
        .into();
        view.motion.reduced = true;
        view.motion.to(view.tab());
        let edits = view
            .fields()
            .into_iter()
            .enumerate()
            .map(|(i, f)| Edit::create(hwnd, i, f))
            .collect::<Result<Vec<_>>>()?;
        if page == Page::Audio {
            ensure!(edits[0].text() == view.s.shortcut, "Missing shortcut text")
        }
        if page == Page::Cloud {
            ensure!(
                edits[1].text() == view.s.prompt_model,
                "Missing prompt model"
            )
        }
        let mut canvas = Canvas::new(W, H, dpi)?;
        view.render(&mut canvas);
        canvas.show(hwnd);
        native::dump(&canvas, &edits, &folder.join(format!("{name}.png")))?;
        if name == "home" {
            ensure!(
                view.hit((75, 163)) == Some(Act::Record),
                "Recording button hit area"
            );
            let mut scaled = Canvas::new(W, H, 144)?;
            view.render(&mut scaled);
            scaled.png(&folder.join("home-150.png"))?;
            view.scroll_history(1);
            view.render(&mut canvas);
            ensure!(
                view.hit((142, 256)) == Some(Act::Go(Page::Detail(1))),
                "Scrolled history row mismatch"
            );
            view.scroll_history(50);
            ensure!(view.offset == 1, "History overscrolled");
            view.scroll_history(-50);
            view.move_result(1);
            view.move_result(7);
            ensure!(
                view.offset == 1 && view.selected == Some(7),
                "Keyboard result not visible"
            );
            view.selected = None;
            view.offset = 0;
        }
        if name == "words" {
            ensure!(
                edits[0].text().contains("PostgreSQL"),
                "Vocabulary editor binding"
            );
            unsafe {
                SetWindowTextW(edits[0].h, talkty::desktop::wide("Šibenik").as_ptr());
            }
            ensure!(edits[0].text() == "Šibenik", "Unicode edit path");
        }
    }
    // No requests and no credential lookups in the render check.
    view.motion.reduced = false;
    view.s.cloud_key = "render-only".into();
    for (n, model, completed) in [
        ("connecting", Model::Mai25, None),
        ("connected", Model::Mai25, Some(133)),
        ("loading", Model::Turbo, None),
        ("warmed", Model::Turbo, Some(0)),
    ] {
        view.s.select(model);
        view.page = Page::Models(model.cloud());
        view.motion.reduced = true;
        view.motion.to(view.tab());
        view.motion.reduced = false;
        view.motion.phase = 0.25;
        view.loading = completed.is_none();
        view.ready_ms = completed;
        view.runtime = if model.cloud() {
            "Cloud".into()
        } else {
            "CUDA".into()
        };
        view.offset = 0;
        view.status.clear();
        let mut scene = Canvas::new(W, H, dpi)?;
        view.render(&mut scene);
        scene.png(&folder.join(format!("{n}.png")))?;
        if view.loading {
            ensure!(
                view.runtime_badge().0
                    == if model.cloud() {
                        "Connecting"
                    } else {
                        "Loading"
                    },
                "Premature ready badge"
            );
            let mut moved = Canvas::new(W, H, dpi)?;
            view.motion.phase += 0.4;
            view.render(&mut moved);
            ensure!(!scene.same_pixels(&moved), "Preparation indicator stuck");
            view.recording = true;
            view.active = true;
            view.seconds = 2;
            view.levels = [0.6; 32];
            view.render(&mut moved);
            moved.png(&folder.join(format!("{n}-recording.png")))?;
            view.recording = false;
            view.active = false;
        }
    }
    view.s.cloud_key.clear();
    view.ready_ms = None;
    let mut overlay = Canvas::new(PILL_W, PILL_H, dpi)?;
    view.recording = true;
    view.seconds = 23;
    for (i, p) in view.levels.iter_mut().enumerate() {
        *p = (i as f32 * 1.35).cos().powi(4) * 0.63 + 0.02
    }
    view.overlay(&mut overlay);
    overlay.png(&folder.join("overlay.png"))?;
    view.page = Page::Home;
    view.s.select(Model::Turbo);
    view.runtime = "CUDA".into();
    let edits = view
        .fields()
        .into_iter()
        .enumerate()
        .map(|(i, f)| Edit::create(hwnd, i, f))
        .collect::<Result<Vec<_>>>()?;
    view.motion.reduced = true;
    view.motion.to(0);
    view.motion.reduced = false;
    view.s.shortcut = "Alt+Q".into();
    let mut scene = Canvas::new(W, H, dpi)?;
    for i in 0..4 {
        view.motion.phase = i as f32 * 0.17;
        view.recording = i < 2;
        view.working = !view.recording;
        view.active = true;
        view.levels.rotate_left(4);
        view.status = if view.recording {
            "Recording"
        } else {
            "Transcribing…"
        }
        .into();
        view.overlay(&mut overlay);
        overlay.png(&folder.join(format!("overlay-{i}.png")))?;
        view.render(&mut scene);
        native::dump(&scene, &edits, &folder.join(format!("state-{i}.png")))?;
    }
    view.recording = true;
    view.working = false;
    for (name, level) in [("silent", 0.), ("quiet", 0.15), ("loud", 0.96)] {
        view.levels = [level; 32];
        view.overlay(&mut overlay);
        overlay.png(&folder.join(format!("overlay-{name}.png")))?;
    }
    let mut big = Canvas::new(PILL_W, PILL_H, 192)?;
    view.overlay(&mut big);
    big.png(&folder.join("overlay-200.png"))?;
    let count = native::verify_placement(hwnd, pill, &view)?;
    crate::hud::verify(hwnd)?;
    println!("Verified {count} display(s) without activating a target.");
    Ok(())
}

/// Manual diagnostic. Never records, changes settings, sends input or reads the clipboard.
pub fn access() -> Result<()> {
    use std::ptr::null_mut;
    use talkty::desktop::{self, wide};
    use windows_sys::Win32::{
        Foundation::ERROR_SUCCESS,
        System::{
            DataExchange::{CloseClipboard, OpenClipboard},
            Registry::*,
        },
        UI::Input::KeyboardAndMouse::UnregisterHotKey,
    };
    let hwnd = native::create(true)?.context("Window registration failed")?;
    let policy = native::microphone_policy();
    let inputs = talkty::capture::microphones()?.len();
    println!("Microphone: {policy}. {inputs} active input(s).");
    ensure!(
        inputs > 0 && policy != "Blocked in Windows",
        "Check microphone privacy settings"
    );
    desktop::register(hwnd as isize, 21, &Settings::default().shortcut)?;
    unsafe {
        ensure!(UnregisterHotKey(hwnd, 21) != 0, "Release shortcut");
        println!("Default recording shortcut registered and released.");
        ensure!(OpenClipboard(hwnd) != 0, "Clipboard busy");
        CloseClipboard();
        println!("Clipboard available.");
        let mut key = null_mut();
        let code = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            wide(r"Software\Microsoft\Windows\CurrentVersion\Run").as_ptr(),
            0,
            KEY_SET_VALUE | KEY_QUERY_VALUE,
            &mut key,
        );
        ensure!(
            code == ERROR_SUCCESS,
            "No access to current-user startup preferences"
        );
        RegCloseKey(key);
    }
    println!(
        "Per-user startup preferences accessible. Entry enabled: {}",
        native::login()
    );
    native::storage_probe(&talkty::store::root()?)?;
    println!("Encrypted app data round trip passed.");
    Ok(())
}
