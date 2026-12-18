//! XX Player: local TUI audio player (Ratatui + Crossterm, Symphonia, CPAL).

mod app;
mod audio;
mod catalog;
mod config;
mod cover;
mod file_io;
mod i18n;
mod library;
mod net;
mod search;
mod session;
mod testgen;
mod ui;
mod visual;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};

fn cli_help() -> String {
    let lang = config::Paths::resolve()
        .ok()
        .and_then(|p| std::fs::read_to_string(p.settings_file()).ok())
        .map(|text| config::Settings::parse_salvage(&text).0.language)
        .unwrap_or_default();
    let t = |key| i18n::tr(lang, key);
    format!(
        "XX Player — {}

{}
  xx-player [--mini] [--demo]
  xx-player --gen-test-media <dir>      {}
  xx-player --check-playback <file>...  {}
  xx-player --list-devices              {}
  xx-player --licenses

XX_PLAYER_HOME {}",
        t("cli_about"),
        t("cli_usage"),
        t("cli_media"),
        t("cli_check"),
        t("cli_devices"),
        t("cli_home")
    )
}

fn main() {
    if let Err(e) = real_main() {
        eprintln!("xx-player: {e:#}");
        std::process::exit(1);
    }
}

fn real_main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut mini = false;
    let mut demo = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!("{}", cli_help());
                return Ok(());
            }
            "-V" | "--version" => {
                println!("xx-player {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--licenses" => {
                print!("AutoEQ profiles\n\n{}", include_str!("../profiles/autoeq/LICENSE"));
                return Ok(());
            }
            "--mini" => mini = true,
            "--demo" => demo = true,
            "--gen-test-media" => {
                let dir = args
                    .get(i + 1)
                    .map(PathBuf::from)
                    .ok_or_else(|| anyhow::anyhow!("specify a folder"))?;
                let made = testgen::generate_demo_library(&dir)?;
                for p in made {
                    println!("{}", p.display());
                }
                return Ok(());
            }
            "--list-devices" => {
                for d in audio::output::list_devices() {
                    println!("{}\t{}", d.name, d.id);
                }
                return Ok(());
            }
            "--check-playback" => {
                let files: Vec<PathBuf> = args[i + 1..].iter().map(PathBuf::from).collect();
                return check_playback(&files);
            }
            other => bail!("unknown argument: {other}\n\n{}", cli_help()),
        }
        i += 1;
    }
    let paths = config::Paths::resolve()?;
    let mut app = app::App::new(paths, mini, demo)?;
    ui::run(&mut app)
}

/// Test the engine on a real device without the TUI.
fn check_playback(files: &[PathBuf]) -> Result<()> {
    use audio::{Command, EngineEvent, EngineHandle, PlayState};
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    if files.is_empty() {
        bail!("specify at least one file");
    }
    let shared = Arc::new(audio::dsp::Shared::default());
    shared.volume.store(0.3);
    let eng = EngineHandle::spawn(shared.clone(), None);
    let wait_started = |eng: &EngineHandle| -> Result<()> {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_secs(5) {
            match eng.events.recv_timeout(Duration::from_millis(100)) {
                Ok(EngineEvent::Started(p)) => {
                    println!("  start: {}", p.display());
                    return Ok(());
                }
                Ok(EngineEvent::Error { message, .. }) => bail!("error: {message}"),
                #[cfg(windows)]
                Ok(EngineEvent::Notice(m)) => println!("  note: {m}"),
                _ => {}
            }
        }
        bail!("playback did not start within 5 seconds")
    };
    let mut ok = true;
    let mut check = |name: &str, cond: bool, detail: String| {
        println!("[{}] {name}: {detail}", if cond { "OK" } else { "FAIL" });
        ok &= cond;
    };

    eng.send(Command::Load {
        path: files[0].clone(),
        start_secs: 0.0,
        paused: false,
    });
    wait_started(&eng)?;
    let st = eng.status();
    if let (Some(src), Some(out)) = (&st.source, &st.output) {
        println!(
            "  source: {} {:?} bit, {} Hz, {} ch",
            src.codec, src.bits_per_sample, src.sample_rate, src.channels
        );
        println!(
            "  output: {} Hz, {}, {} ch, {}{}",
            out.sample_rate,
            out.sample_format,
            out.channels,
            out.device_name,
            out.resampled_from
                .map(|r| format!(", resampled from {r}"))
                .unwrap_or_default()
        );
    }
    std::thread::sleep(Duration::from_millis(1500));
    let p1 = eng.position();
    check(
        "play",
        p1 > 1.0 && eng.status().state == PlayState::Playing,
        format!("pos {p1:.2}s"),
    );
    check(
        "callbacks",
        shared.callbacks.load(Ordering::Relaxed) > 0,
        format!(
            "{} callbacks, underruns {}",
            shared.callbacks.load(Ordering::Relaxed),
            shared.underruns.load(Ordering::Relaxed)
        ),
    );

    eng.send(Command::Pause);
    std::thread::sleep(Duration::from_millis(300));
    let a = eng.position();
    std::thread::sleep(Duration::from_millis(700));
    let b = eng.position();
    check(
        "pause",
        (b - a).abs() < 0.02 && eng.status().state == PlayState::Paused,
        format!("{a:.3} → {b:.3}"),
    );

    eng.send(Command::Seek(3.0));
    eng.send(Command::Resume);
    std::thread::sleep(Duration::from_millis(500));
    let s = eng.position();
    check(
        "seek",
        (3.2..4.0).contains(&s),
        format!("pos {s:.2}s (target 3.0 + ~0.5)"),
    );

    if let Some(second) = files.get(1) {
        eng.send(Command::Load {
            path: second.clone(),
            start_secs: 0.0,
            paused: false,
        });
        wait_started(&eng)?;
        std::thread::sleep(Duration::from_millis(800));
        let p = eng.position();
        let st = eng.status();
        check(
            "track change",
            st.path.as_ref() == Some(second) && p > 0.4 && p < 1.5,
            format!("pos {p:.2}s, out {} Hz", st.output.map(|o| o.sample_rate).unwrap_or(0)),
        );
    }
    eng.send(Command::Stop);
    drop(eng);
    if ok {
        Ok(())
    } else {
        bail!("some playback checks failed")
    }
}
