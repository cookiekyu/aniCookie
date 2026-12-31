//! Remembers downloaded videos: where they are, how far you got and which are watched.
//! Entries outlive the torrent, so a video stays listed after its download is removed.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::history::now;

/// Only these are ever opened, so a program hidden in a torrent cannot be started from here.
const VIDEO: &[&str] =
    &["mkv", "mp4", "avi", "webm", "m4v", "mov", "ts", "m2ts", "mpg", "mpeg", "wmv", "flv", "ogm", "ogv"];

pub fn is_video(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| VIDEO.contains(&e.to_ascii_lowercase().as_str()))
}

/// A video whose every piece has arrived and been checked.
#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
    pub path: PathBuf,
    pub group: String,
    pub size: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Video {
    pub path: PathBuf,
    /// Name of the torrent it came from.
    pub group: String,
    pub size: u64,
    /// Seconds.
    pub position: f64,
    pub duration: f64,
    pub watched: bool,
    /// Set for videos that are streamed: the file is temporary, and deleted once watched.
    pub stream: Option<StreamSource>,
    /// When a stream was last played, in seconds since 1970.
    pub used: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StreamSource {
    pub torrent: String,
    pub index: i32,
}

impl Video {
    pub fn name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    /// Where to continue, if it was stopped part-way.
    pub fn resume_at(&self) -> Option<f64> {
        (!self.watched && self.position >= 5.0).then_some(self.position)
    }
}

pub struct Library {
    file: PathBuf,
    /// Oldest first.
    videos: Vec<Video>,
}

impl Library {
    /// Also returns a message when an existing file could not be used.
    pub fn load(file: PathBuf) -> (Self, Option<String>) {
        let (videos, problem) = match std::fs::read_to_string(&file) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(v) => (v, None),
                Err(e) => {
                    // Keep the damaged file: the next save would overwrite it.
                    let _ = std::fs::rename(&file, file.with_extension("damaged.json"));
                    (Vec::new(), Some(format!("The watch list was damaged and has been reset: {e}")))
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vec::new(), None),
            Err(e) => (Vec::new(), Some(format!("Could not read the watch list: {e}"))),
        };
        (Self { file, videos }, problem)
    }

    pub fn save(&self) -> Result<()> {
        let tmp = self.file.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(&self.videos)?)
            .and_then(|()| std::fs::rename(&tmp, &self.file))
            .context("Could not save the watch list")
    }

    /// Returns whether anything was new.
    pub fn add(&mut self, found: Vec<Finished>) -> bool {
        let before = self.videos.len();
        for f in found {
            if self.get(&f.path).is_none() {
                self.videos.push(Video { path: f.path, group: f.group, size: f.size, ..Default::default() });
            }
        }
        self.videos.len() != before
    }

    pub fn add_stream(&mut self, video: Finished, source: StreamSource) {
        self.remove(&video.path);
        self.videos.push(Video {
            path: video.path,
            group: video.group,
            size: video.size,
            stream: Some(source),
            used: now(),
            ..Default::default()
        });
    }

    /// Makes it the newest.
    pub fn touch(&mut self, path: &Path) {
        if let Some(i) = self.videos.iter().position(|v| v.path == path) {
            let mut video = self.videos.remove(i);
            video.used = now();
            self.videos.push(video);
        }
    }

    pub fn remove(&mut self, path: &Path) {
        self.videos.retain(|v| v.path != path);
    }

    /// Starts counting from now for streams from before this was kept track of. Returns whether there were any.
    pub fn date_streams(&mut self) -> bool {
        let mut any = false;
        for v in self.videos.iter_mut().filter(|v| v.stream.is_some() && v.used == 0) {
            (v.used, any) = (now(), true);
        }
        any
    }

    /// Oldest first, also those that are no longer there.
    pub fn downloads(&self) -> impl Iterator<Item = &Video> {
        self.videos.iter().filter(|v| v.stream.is_none())
    }

    /// Newest first.
    pub fn streams(&self) -> impl Iterator<Item = &Video> {
        self.videos.iter().rev().filter(|v| v.stream.is_some())
    }

    /// Oldest first.
    pub fn watched(&self) -> impl Iterator<Item = &Video> {
        self.videos.iter().filter(|v| v.watched)
    }

    pub fn get(&self, path: &Path) -> Option<&Video> {
        self.videos.iter().find(|v| v.path == path)
    }

    #[cfg(test)]
    pub fn set_used(&mut self, path: &Path, at: u64) {
        self.videos.iter_mut().filter(|v| v.path == path).for_each(|v| v.used = at);
    }

    pub fn set_watched(&mut self, path: &Path, watched: bool) {
        if let Some(v) = self.videos.iter_mut().find(|v| v.path == path) {
            v.watched = watched;
            v.position = 0.0;
        }
    }

    pub fn set_progress(&mut self, path: &Path, position: f64, duration: f64, ended: bool) {
        let Some(v) = self.videos.iter_mut().find(|v| v.path == path) else { return };
        v.duration = duration;
        v.used = now();
        // The last tenth is usually credits. The player also reports an end when a stream breaks
        // off, so that alone only counts for a file of unknown length.
        let complete = if duration > 0.0 { position >= duration * 0.9 } else { ended && v.stream.is_none() };
        if complete {
            v.watched = true;
            v.position = 0.0;
        } else if !v.watched || position >= 5.0 {
            // Rewatching counts as unwatched again, but not just opening it for a moment.
            v.watched = false;
            v.position = position;
        }
    }

    /// Videos that are on disk right now, newest group first, episodes in order.
    pub fn groups(&self) -> Vec<(String, Vec<Video>)> {
        let mut groups: Vec<(String, Vec<Video>)> = Vec::new();
        let mut index = HashMap::new();
        for v in self.videos.iter().rev().filter(|v| v.stream.is_none() && v.path.is_file()) {
            let at = *index.entry(&v.group).or_insert_with(|| {
                groups.push((v.group.clone(), Vec::new()));
                groups.len() - 1
            });
            groups[at].1.push(v.clone());
        }
        for (_, videos) in &mut groups {
            videos.sort_by(|a, b| natural(&a.path.to_string_lossy(), &b.path.to_string_lossy()));
        }
        groups
    }
}

/// Compares runs of digits as numbers, so episode 2 comes before episode 10.
pub fn natural(a: &str, b: &str) -> Ordering {
    fn next(s: &str) -> Option<(&str, &str)> {
        let digit = s.chars().next()?.is_ascii_digit();
        let end = s.find(|c: char| c.is_ascii_digit() != digit).unwrap_or(s.len());
        Some(s.split_at(end))
    }
    let (mut x, mut y) = (a, b);
    loop {
        match (next(x), next(y)) {
            (Some((p, rest_x)), Some((q, rest_y))) => {
                let order = match (p.parse::<u64>(), q.parse::<u64>()) {
                    (Ok(m), Ok(n)) => m.cmp(&n),
                    _ => p.to_lowercase().cmp(&q.to_lowercase()),
                };
                if order.is_ne() {
                    return order;
                }
                (x, y) = (rest_x, rest_y);
            }
            (None, None) => return a.cmp(b),
            (m, _) => return if m.is_none() { Ordering::Less } else { Ordering::Greater },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_videos_count() {
        assert!(is_video(Path::new("a/Show 01.MKV")));
        for bad in ["a.mkv.exe", "a.exe", "a.srt", "mkv", "a.lnk"] {
            assert!(!is_video(Path::new(bad)), "{bad}");
        }
    }

    #[test]
    fn remembers_progress_order_and_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("library.json");
        let video = |name: &str| Finished { path: dir.path().join(name), group: "Show".into(), size: 1 };
        for n in ["Show 10.mkv", "Show 2.mkv"] {
            std::fs::write(dir.path().join(n), "x").unwrap();
        }
        let (mut lib, problem) = Library::load(file.clone());
        assert!(problem.is_none());
        assert!(lib.add(vec![video("Show 10.mkv"), video("Show 2.mkv"), video("gone.mkv")]));
        assert!(!lib.add(vec![video("Show 2.mkv")]));

        let two = dir.path().join("Show 2.mkv");
        lib.set_progress(&two, 60.0, 1000.0, false);
        assert_eq!(lib.get(&two).unwrap().resume_at(), Some(60.0));
        lib.save().unwrap();

        let (mut lib, _) = Library::load(file.clone());
        let groups = lib.groups();
        let names: Vec<String> = groups[0].1.iter().map(Video::name).collect();
        assert_eq!(names, ["Show 2.mkv", "Show 10.mkv"]);
        assert_eq!(groups[0].1[0].position, 60.0);

        lib.set_progress(&two, 950.0, 1000.0, false);
        assert!(lib.get(&two).unwrap().watched);
        lib.set_progress(&two, 1.0, 1000.0, false);
        assert!(lib.get(&two).unwrap().watched, "a brief look keeps it watched");

        let show = video("temporary.mkv");
        lib.add_stream(show.clone(), StreamSource { torrent: "x".into(), index: 0 });
        lib.set_progress(&show.path, 300.0, 1000.0, true);
        assert!(!lib.get(&show.path).unwrap().watched, "a stream that broke off is not finished");
        lib.set_progress(&show.path, 0.0, 0.0, true);
        assert!(!lib.get(&show.path).unwrap().watched);
        lib.set_progress(&show.path, 910.0, 1000.0, false);
        assert!(lib.get(&show.path).unwrap().watched);
        assert_eq!((lib.streams().count(), lib.groups()[0].1.len()), (1, 2));

        std::fs::write(&file, "{oops").unwrap();
        assert!(Library::load(file).1.is_some());
        assert!(dir.path().join("library.damaged.json").exists());
    }
}
