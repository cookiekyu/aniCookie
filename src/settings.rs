use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::engine::ffi::EngineConfig;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub download_dir: PathBuf,
    /// KiB/s; 0 means no limit.
    pub download_limit: u32,
    pub upload_limit: u32,
    pub active_downloads: u32,
    /// Stop seeding once uploaded / downloaded reaches `stop_ratio`.
    pub stop_seeding: bool,
    pub stop_ratio: f32,
    pub port: u16,
    pub port_forwarding: bool,
    /// Look only for English-translated releases when a show is opened on Nyaa.
    pub english_subs: bool,
    /// Use the Windows default player even when mpv is installed.
    pub default_player: bool,
    /// Play in a window of mpv's own instead of inside the app.
    pub own_window: bool,
    /// Delete streams that were not played for `expire_days`.
    pub expire_streams: bool,
    pub expire_days: u32,
    /// Get proper names and posters from AniList.
    pub anilist: bool,
    /// Ask AniSkip where the songs are in videos whose chapters do not tell.
    pub aniskip: bool,
    /// Show what you are watching on your Discord profile.
    pub discord: bool,
    /// Look for new versions without being asked.
    pub updates: bool,
    /// The `id` of one of the palettes.
    pub theme: String,
    /// The size of the window when the app opens, in pixels.
    pub resolution: [u32; 2],
}

impl Default for Settings {
    fn default() -> Self {
        let download_dir = directories::UserDirs::new()
            .map(|d| d.download_dir().map_or_else(|| d.home_dir().join("Downloads"), Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            download_dir,
            download_limit: 0,
            upload_limit: 0,
            active_downloads: 5,
            stop_seeding: true,
            stop_ratio: 1.0,
            port: 6881,
            port_forwarding: true,
            english_subs: true,
            default_player: false,
            own_window: false,
            expire_streams: false,
            expire_days: 14,
            anilist: true,
            aniskip: true,
            discord: false,
            updates: true,
            theme: "auto".into(),
            resolution: [1280, 720],
        }
    }
}

impl Settings {
    /// Also returns a message when an existing file could not be used.
    pub fn load(path: &Path) -> (Self, Option<String>) {
        match std::fs::read_to_string(path) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(s) => (s, None),
                Err(e) => (Self::default(), Some(format!("Settings file is damaged, using defaults: {e}"))),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Self::default(), None),
            Err(e) => (Self::default(), Some(format!("Could not read settings, using defaults: {e}"))),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        std::fs::write(path, serde_json::to_string_pretty(self)?).context("Could not save settings")
    }

    pub fn engine_config(&self) -> EngineConfig {
        let rate = |kib: u32| i32::try_from(u64::from(kib) * 1024).unwrap_or(i32::MAX);
        EngineConfig {
            // Tests stay on this PC, so Windows Firewall does not ask about every new test build.
            listen: if cfg!(test) {
                format!("127.0.0.1:{}", self.port)
            } else {
                format!("0.0.0.0:{0},[::]:{0}", self.port)
            },
            download_limit: rate(self.download_limit),
            upload_limit: rate(self.upload_limit),
            active_downloads: self.active_downloads.max(1) as i32,
            stop_ratio: if self.stop_seeding { self.stop_ratio } else { -1.0 },
            discovery: !cfg!(test),
            port_forwarding: self.port_forwarding,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_damaged_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        assert_eq!(Settings::load(&path), (Settings::default(), None));

        let changed = Settings { download_limit: 500, stop_seeding: false, ..Default::default() };
        changed.save(&path).unwrap();
        assert_eq!(Settings::load(&path), (changed.clone(), None));
        assert_eq!(changed.engine_config().download_limit, 512_000);
        assert_eq!(changed.engine_config().stop_ratio, -1.0);

        std::fs::write(&path, "{oops").unwrap();
        assert!(Settings::load(&path).1.is_some());
    }
}
