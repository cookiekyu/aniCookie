#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod account;
mod anilist;
mod app;
mod discord;
mod engine;
mod follow;
mod history;
mod library;
mod moving;
mod next;
mod nyaa;
mod palettes;
mod player;
mod profile;
mod screen;
mod settings;
mod skip;
mod storage;
mod stream;
mod taste;
mod theme;
mod titles;
mod update;
mod wanted;

use std::fs::File;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use eframe::egui;

const NAME: &str = "AniCookie";

/// Settings and download progress live here. `ANICOOKIE_DIR` overrides it.
fn data_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("ANICOOKIE_DIR") {
        return Ok(dir.into());
    }
    let folder = |name| {
        let dirs = directories::ProjectDirs::from("", "", name).context("No user folder found")?;
        Ok::<_, anyhow::Error>(dirs.data_local_dir().to_path_buf())
    };
    let dir = folder("anicookie")?;
    moving::take_over(&folder("nyaa-downloader")?, &dir)?;
    Ok(dir)
}

fn run() -> Result<()> {
    let dir = data_dir()?;
    std::fs::create_dir_all(&dir).with_context(|| format!("Could not create {}", dir.display()))?;

    // Two copies sharing one data folder would overwrite each other's progress.
    let lock = File::create(dir.join("lock"))?;
    if lock.try_lock().is_err() {
        bail!("{NAME} is already running.");
    }

    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(NAME)
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))?)
            .with_decorations(false) // src/app/window.rs takes its place
            .with_inner_size(settings::Settings::load(&dir.join("settings.json")).0.resolution.map(|n| n as f32))
            .with_min_inner_size(app::window::MIN_SIZE),
        ..Default::default()
    };
    options.wgpu_options.present_above_child_windows = true; // to draw on top of a video
    eframe::run_native(NAME, options, Box::new(move |cc| Ok(Box::new(app::App::new(&cc.egui_ctx, &dir)?))))
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    drop(lock);
    if let Some(program) = update::RESTART.get() {
        std::process::Command::new(program).spawn().context("The update is installed, but could not be started. Open the app again")?;
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e:#}");
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(NAME)
            .set_description(format!("{e:#}"))
            .show();
        std::process::exit(1);
    }
}
