//! Latch: build, test, and run webhooks on your own computer.

#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod app;
mod assistant;
mod assistant_tools;
mod check;
mod header;
mod home;
mod log_view;
mod routes_view;
mod ship_view;

use std::path::PathBuf;

use app::LatchApp;
use latch_core::settings::{Paths, Settings};

const HELP: &str = "Latch — build, test, and run webhooks on your own computer

Usage: latch [FILE.toml]

  --self-check [FILE]   verify config, signatures, transforms, live relay, and codegen
  --help                show this help
  --version             show the version

Environment:
  LATCH_PROFILE_DIR     keep settings and event logs in this folder";

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();

    let mut initial_file: Option<PathBuf> = None;
    for (i, a) in args.iter().enumerate() {
        match a.as_str() {
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(());
            }
            "--version" | "-V" => {
                println!("Latch {}", latch_core::VERSION);
                return Ok(());
            }
            "--self-check" => {
                let report = args
                    .get(i + 1)
                    .filter(|f| !f.starts_with("--"))
                    .map(PathBuf::from);
                std::process::exit(check::run(report));
            }
            s if s.starts_with('-') => {}
            s => {
                if initial_file.is_none() {
                    initial_file = Some(PathBuf::from(s));
                }
            }
        }
    }

    let paths = Paths::get();
    let crash_log = paths.config.with_file_name("last-crash.log");
    std::panic::set_hook(Box::new(move |info| {
        let msg = format!("{info}\n");
        eprintln!("latch panic: {msg}");
        if let Some(parent) = crash_log.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&crash_log, msg);
    }));

    let settings = Settings::load(&paths.config);

    #[allow(unused_mut)]
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Latch")
        .with_app_id(app::APP_ID)
        .with_inner_size([settings.width.max(920.0), settings.height.max(620.0)])
        .with_min_inner_size([840.0, 560.0])
        .with_drag_and_drop(true);

    #[cfg(not(target_os = "linux"))]
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/latch-256.png")) {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    eframe::run_native(
        "Latch",
        options,
        Box::new(move |cc| Ok(Box::new(LatchApp::new(cc, initial_file)))),
    )
}
