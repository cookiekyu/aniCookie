//! What you finished watching, and when. Kept after a video is deleted, as streams always are.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

use crate::library::Video;
use crate::titles::{self, Guess};

/// Finishing a video again this soon, for example by skipping back, is the same viewing.
const SAME: u64 = 6 * 60 * 60;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub path: PathBuf,
    group: String,
    /// Seconds since 1970; 0 if it was watched before the history was kept.
    pub at: u64,
    /// Read from the names once, because they are needed for every frame.
    #[serde(skip)]
    pub guess: Guess,
}

impl Entry {
    fn new(video: &Video, at: u64) -> Self {
        Self { path: video.path.clone(), group: video.group.clone(), at, guess: titles::guess(video) }
    }

    pub fn file(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    /// Streaming it again uses another folder, so that does not count.
    fn is_same(&self, video: &Video) -> bool {
        self.path.file_name() == video.path.file_name() && self.group == video.group
    }
}

pub struct History {
    file: PathBuf,
    /// Oldest first.
    entries: Vec<Entry>,
}

impl History {
    /// Starts with what is `watched` already if there is no history yet.
    /// Also returns a message when an existing file could not be used.
    pub fn load<'a>(file: PathBuf, watched: impl Iterator<Item = &'a Video>) -> (Self, Option<String>) {
        let (mut entries, problem) = match std::fs::read_to_string(&file) {
            Ok(text) => match serde_json::from_str::<Vec<Entry>>(&text) {
                Ok(entries) => (entries, None),
                Err(e) => {
                    let _ = std::fs::rename(&file, file.with_extension("damaged.json"));
                    (Vec::new(), Some(format!("The watch history was damaged and has been reset: {e}")))
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (watched.map(|v| Entry::new(v, 0)).collect(), None),
            Err(e) => (Vec::new(), Some(format!("Could not read the watch history: {e}"))),
        };
        for e in &mut entries {
            e.guess = titles::guess(&Video { path: e.path.clone(), group: e.group.clone(), ..Default::default() });
        }
        (Self { file, entries }, problem)
    }

    fn save(&self) -> Result<()> {
        let tmp = self.file.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(&self.entries)?)
            .and_then(|()| std::fs::rename(&tmp, &self.file))
            .context("Could not save the watch history")
    }

    /// Newest first.
    pub fn entries(&self) -> impl ExactSizeIterator<Item = &Entry> {
        self.entries.iter().rev()
    }

    pub fn add(&mut self, video: &Video, at: u64) -> Result<()> {
        self.entries.retain(|e| !(e.is_same(video) && at.saturating_sub(e.at) < SAME));
        self.entries.push(Entry::new(video, at));
        self.save()
    }

    /// You said it is not watched after all. Earlier viewings stay.
    pub fn undo(&mut self, video: &Video, now: u64) -> Result<()> {
        self.entries.retain(|e| !(e.is_same(video) && (e.at == 0 || now.saturating_sub(e.at) < SAME)));
        self.save()
    }

    /// `index` counts from the newest.
    pub fn remove(&mut self, index: usize) -> Result<()> {
        if let Some(i) = self.entries.len().checked_sub(index + 1) {
            self.entries.remove(i);
        }
        self.save()
    }

    pub fn clear(&mut self) -> Result<()> {
        self.entries.clear();
        self.save()
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// The date and time where you are.
fn local(at: u64) -> SYSTEMTIME {
    // Windows counts in tenths of a microsecond since 1601.
    let ticks = (at + 11_644_473_600) * 10_000_000;
    let time = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: both only read their input and fill in the output; no time zone means the current one.
    unsafe {
        FileTimeToSystemTime(&time, &mut utc);
        SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local);
    }
    local
}

const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
];

/// For example `March 2021`.
pub fn month(at: u64) -> String {
    let date = local(at);
    let name = MONTHS.get(usize::from(date.wMonth.saturating_sub(1))).copied().unwrap_or_default();
    format!("{name} {}", date.wYear)
}

/// For example `21:05`.
pub fn time(at: u64) -> String {
    let t = local(at);
    format!("{:02}:{:02}", t.wHour, t.wMinute)
}

/// For example `Yesterday` or `Monday 28 December 2026`.
pub fn day(at: u64, now: u64) -> String {
    const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    if at == 0 {
        return "Earlier".into();
    }
    let date = |at| {
        let t = local(at);
        (t.wYear, t.wMonth, t.wDay)
    };
    let (year, month, number) = date(at);
    if date(at) == date(now) {
        "Today".into()
    } else if date(at) == date(now.saturating_sub(24 * 60 * 60)) {
        "Yesterday".into()
    } else {
        let name = |names: &[&'static str], i: u16| names.get(usize::from(i)).copied().unwrap_or_default();
        format!("{} {number} {} {year}", name(&DAYS, local(at).wDayOfWeek), name(&MONTHS, month.saturating_sub(1)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(path: &str) -> Video {
        Video { path: path.into(), group: "Show".into(), ..Default::default() }
    }

    #[test]
    fn keeps_each_viewing_once() {
        const DAY: u64 = 24 * 60 * 60;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("history.json");
        let list = |h: &History| h.entries().map(|e| (e.file(), e.at)).collect::<Vec<_>>();
        let of = |name: &str, at| (name.to_owned(), at);
        let (one, two) = (video("a/Show - 01.mkv"), video("a/Show - 02.mkv"));

        // What was watched before is there without a date.
        let (mut h, problem) = History::load(file.clone(), [&one].into_iter());
        assert!(problem.is_none());
        assert_eq!(list(&h), [of("Show - 01.mkv", 0)]);
        h.add(&two, 10 * DAY).unwrap();
        // Skipping back, also when it was streamed again into another folder.
        h.add(&video("b/Show - 02.mkv"), 10 * DAY + 600).unwrap();
        h.add(&one, 12 * DAY).unwrap();
        let all = [of("Show - 01.mkv", 12 * DAY), of("Show - 02.mkv", 10 * DAY + 600), of("Show - 01.mkv", 0)];
        assert_eq!(list(&h), all);

        let (mut h, _) = History::load(file.clone(), [&two].into_iter());
        assert_eq!(list(&h), all, "a history that exists is not filled in again");
        assert_eq!(h.entries().next().unwrap().guess.episode, Some(1));
        h.undo(&two, 12 * DAY).unwrap();
        assert_eq!(list(&h).len(), 3, "a viewing from days ago stays");
        h.undo(&one, 12 * DAY + 60).unwrap();
        assert_eq!(list(&h), [of("Show - 02.mkv", 10 * DAY + 600)]);
        h.add(&one, 13 * DAY).unwrap();
        h.remove(1).unwrap();
        assert_eq!(list(&h), [of("Show - 01.mkv", 13 * DAY)]);
        h.clear().unwrap();
        assert_eq!(History::load(file.clone(), [&one].into_iter()).0.entries().len(), 0, "stays empty");

        std::fs::write(&file, "{oops").unwrap();
        assert!(History::load(file, [].into_iter()).1.is_some());
        assert!(dir.path().join("history.damaged.json").exists());
    }

    #[test]
    fn names_days() {
        const DAY: u64 = 24 * 60 * 60;
        let now = now();
        assert_eq!((day(now, now), day(now - DAY, now), day(0, now)), ("Today".into(), "Yesterday".into(), "Earlier".into()));
        assert_eq!(month(1_655_294_400), "June 2022");
        // Noon in Greenwich on 15 June 2022; the day can differ far east of it.
        let old = day(1_655_294_400, now);
        assert!(["Wednesday 15 June 2022", "Thursday 16 June 2022"].contains(&old.as_str()), "{old}");
        assert_eq!(time(now).len(), 5);
    }
}
