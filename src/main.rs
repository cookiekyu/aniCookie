#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod account;
mod anilist;
mod app;
mod engine;
mod history;
mod library;
mod nyaa;
mod player;
mod settings;
mod stream;
mod theme;
mod titles;
mod wanted;

use std::fs::File;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use eframe::egui;

const NAME: &str = "Nyaa Downloader";

/// Settings and download progress live here. `NYAA_DOWNLOADER_DIR` overrides it.
fn data_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("NYAA_DOWNLOADER_DIR") {
        return Ok(dir.into());
    }
    let dirs = directories::ProjectDirs::from("", "", "nyaa-downloader").context("No user folder found")?;
    Ok(dirs.data_local_dir().to_path_buf())
}

fn run() -> Result<()> {
    let dir = data_dir()?;
    std::fs::create_dir_all(&dir).with_context(|| format!("Could not create {}", dir.display()))?;

    // Two copies sharing one data folder would overwrite each other's progress.
    let lock = File::create(dir.join("lock"))?;
    if lock.try_lock().is_err() {
        bail!("{NAME} is already running.");
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(NAME)
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([900.0, 520.0]),
        ..Default::default()
    };
    eframe::run_native(NAME, options, Box::new(move |cc| Ok(Box::new(app::App::new(&cc.egui_ctx, &dir)?))))
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    drop(lock);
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
