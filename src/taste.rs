//! What you chose in the player, kept for the next video: volume, audio and subtitles.

use std::cmp::Reverse;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::player::{Kind, Track, language};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Taste {
    /// In percent. `None` leaves it to mpv, like the others, until you change it.
    pub volume: Option<f64>,
    audio: Option<Choice>,
    subtitles: Option<Choice>,
    subtitles_off: bool,
}

/// The track you chose, to find the one like it in another video.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Choice {
    /// The language as the file has it, such as `jpn`.
    code: Option<String>,
    name: String,
}

/// Whether a track is not the ordinary one of its language.
fn special(name: &str) -> bool {
    let name = name.to_lowercase();
    ["sign", "song", "forced", "commentary"].iter().any(|w| name.contains(w))
}

/// Without the region: releases differ in whether they have one.
fn plain(language: &str) -> &str {
    language.split(" (").next().unwrap_or(language)
}

impl Choice {
    fn find<'a>(&self, tracks: &'a [Track], kind: Kind) -> Option<&'a Track> {
        let wanted = self.code.as_deref().map(language);
        let wanted = wanted.as_deref();
        let fits = |t: &&Track| {
            let same = match (wanted, t.language.as_deref()) {
                (Some(a), Some(b)) => plain(a) == plain(b),
                (None, None) => self.name == t.name,
                _ => false,
            };
            t.kind == kind && same
        };
        tracks.iter().filter(fits).max_by_key(|t| {
            let ordinary = special(&t.name) == special(&self.name);
            (t.name == self.name, ordinary, t.language.as_deref() == wanted, t.selected, Reverse(t.id))
        })
    }
}

impl Taste {
    /// Nothing is lost that matters if the file is missing or damaged.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        std::fs::write(path, serde_json::to_string_pretty(self)?).context("Could not save the choices of the player")
    }

    /// Remembers a track, or `None` for no subtitles.
    pub fn choose(&mut self, kind: Kind, track: Option<&Track>) {
        let choice = track.map(|t| Choice { code: t.code.clone(), name: t.name.clone() });
        match kind {
            Kind::Audio => self.audio = choice,
            Kind::Subtitles => {
                self.subtitles_off = choice.is_none();
                self.subtitles = choice;
            }
        }
    }

    /// The track to change to in a video that has just started, where 0 is none. `None` if it is fine as it is.
    pub fn pick(&self, tracks: &[Track], kind: Kind) -> Option<i64> {
        let now = tracks.iter().find(|t| t.kind == kind && t.selected).map_or(0, |t| t.id);
        let to = match kind {
            Kind::Subtitles if self.subtitles_off => 0,
            Kind::Subtitles => self.subtitles.as_ref()?.find(tracks, kind)?.id,
            Kind::Audio => self.audio.as_ref()?.find(tracks, kind)?.id,
        };
        (to != now).then_some(to)
    }

    /// For mpv to start with, so that you do not hear the wrong sound first.
    pub fn options(&self) -> Vec<String> {
        let volume = self.volume.map(|v| format!("--volume={v}"));
        volume.into_iter().chain(self.audio_code().map(|c| format!("--alang={c}"))).collect()
    }

    pub fn audio_code(&self) -> Option<&str> {
        self.audio.as_ref()?.code.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(kind: Kind, id: i64, code: &str, name: &str, selected: bool) -> Track {
        let code = Some(code.to_owned()).filter(|c| !c.is_empty());
        Track { kind, id, language: code.as_deref().map(language), code, name: name.into(), selected }
    }

    #[test]
    fn finds_the_track_like_the_chosen_one() {
        use Kind::*;
        let mut taste = Taste::default();
        let next = [
            track(Audio, 1, "ja-JP", "Japanese (JP)", true),
            track(Audio, 2, "en", "English: Commentary", false),
            track(Audio, 3, "en-US", "English (US): Stereo", false),
            track(Subtitles, 1, "eng", "English: Signs & Songs", true),
            track(Subtitles, 2, "eng", "English: Dialogue", false),
            track(Subtitles, 3, "", "Track 3", false),
        ];
        assert_eq!((taste.pick(&next, Audio), taste.pick(&next, Subtitles)), (None, None), "nothing chosen yet");

        taste.choose(Audio, Some(&track(Audio, 2, "eng", "English Dub", false)));
        assert_eq!(taste.pick(&next, Audio), Some(3));
        taste.choose(Audio, Some(&track(Audio, 9, "jpn", "Japanese", false)));
        assert_eq!(taste.pick(&next, Audio), None, "it plays already");
        taste.choose(Audio, Some(&track(Audio, 9, "ger", "German", false)));
        assert_eq!(taste.pick(&next, Audio), None, "the video does not have it");

        let mut subtitles = |code, name| {
            taste.choose(Subtitles, Some(&track(Subtitles, 9, code, name, false)));
            taste.pick(&next, Subtitles)
        };
        assert_eq!(subtitles("eng", "English: Full"), Some(2));
        assert_eq!(subtitles("eng", "English: Songs/Signs"), None);
        assert_eq!(subtitles("", "Track 3"), Some(3));
        assert_eq!(subtitles("", "Track 4"), None);
        taste.choose(Subtitles, None);
        assert_eq!(taste.pick(&next, Subtitles), Some(0));
    }

    #[test]
    fn is_kept_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("player.json");
        assert_eq!(Taste::load(&path), Taste::default());
        assert!(Taste::default().options().is_empty(), "mpv's own settings count until you choose");
        let mut taste = Taste { volume: Some(40.0), ..Default::default() };
        taste.choose(Kind::Audio, Some(&track(Kind::Audio, 2, "eng", "English Dub", true)));
        taste.choose(Kind::Subtitles, None);
        taste.save(&path).unwrap();
        assert_eq!(Taste::load(&path), taste);
        assert_eq!(taste.options(), ["--volume=40", "--alang=eng"]);
        std::fs::write(&path, "{oops").unwrap();
        assert_eq!(Taste::load(&path), Taste::default());
    }
}
