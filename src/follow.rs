//! Shows you follow, and which of the releases on Nyaa are new episodes of them.

use std::path::PathBuf;
use std::sync::LazyLock;

use anyhow::{Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::anilist::{Show, similarity};
use crate::nyaa::{Client, Release};
use crate::titles::{normal, parse, search_text, split_season};
use crate::wanted::Wanted;

/// Anime translated into English.
const CATEGORY: &str = "1_2";
const DAY: u64 = 24 * 60 * 60;
/// Older releases belong to an earlier part of the season, which can be numbered differently.
const RECENT: u64 = 45 * DAY;
const SAME_NAME: f64 = 0.8;
/// 0 is any.
pub const QUALITIES: [u32; 5] = [1080, 2160, 720, 480, 0];

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum State {
    #[default]
    New,
    /// Downloaded or streamed.
    Taken,
    Dismissed,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Found {
    pub episode: u32,
    pub release: Release,
    pub state: State,
    /// Downloads by itself, and is tried again until that works.
    pub auto: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Follow {
    pub show: Show,
    /// What release names call it; its names on AniList are tried too.
    pub name: String,
    /// `None` for any.
    pub season: Option<u32>,
    /// Empty for any.
    pub group: String,
    pub quality: u32,
    /// Otherwise you only get told.
    pub download: bool,
    /// Only releases from then on are new, in seconds since 1970.
    pub since: u64,
    /// The last episode that was out by then; `None` until Nyaa has answered.
    pub after: Option<u32>,
    /// The next episode and when it airs.
    pub next: Option<(u32, u64)>,
    pub found: Vec<Found>,
}

impl Follow {
    pub fn new(show: &Show, now: u64) -> Self {
        let season = [Some(&show.romaji), show.english.as_ref()].into_iter().flatten().find_map(|n| split_season(n).1);
        Self {
            name: search_text(&show.romaji),
            season,
            quality: QUALITIES[0],
            since: now,
            next: show.next,
            show: show.clone(),
            ..Default::default()
        }
    }

    /// What to search for, best first.
    pub fn names(&self) -> Vec<String> {
        let mut names = vec![self.name.trim().to_owned(), search_text(&self.show.romaji)];
        names.extend(self.show.english.as_deref().map(search_text));
        let mut seen = Vec::new();
        names.retain(|n| {
            let key = normal(n);
            let new = !key.is_empty() && !seen.contains(&key);
            seen.push(key);
            new
        });
        names
    }

    /// Asks Nyaa for every name, because groups differ in which one they use.
    pub fn search(&self, client: &Client) -> Result<Vec<Release>> {
        let mut all: Vec<Release> = Vec::new();
        for name in self.names() {
            for r in client.search(&name, CATEGORY, "0")? {
                if all.iter().all(|a| a.info_hash != r.info_hash) {
                    all.push(r);
                }
            }
        }
        Ok(all)
    }

    /// The episode, if the release holds just one of this show and season.
    pub fn episode(&self, r: &Release) -> Option<u32> {
        let episode = crate::wanted::single(&r.title)?;
        let names = self.names();
        let is_name = |title: &str| {
            let title = comparable(&split_season(title).0);
            names.iter().any(|n| similarity(&title, &comparable(n)) >= SAME_NAME)
        };
        let named = parse(&r.title).titles.iter().any(|t| is_name(t)) || in_brackets(&r.title).any(is_name);
        let wanted = Wanted { season: self.season, ..Default::default() };
        (named && wanted.fits(&r.title, &self.name)).then_some(episode)
    }

    fn fits(&self, r: &Release) -> bool {
        is_made_by(&r.title, &self.group, self.quality)
    }

    /// Releases of single episodes that fit your choices.
    fn episodes<'a>(&self, releases: &'a [Release]) -> Vec<(u32, &'a Release)> {
        let recent = releases.iter().filter(|r| r.time() + RECENT >= self.since && self.fits(r));
        let mut all: Vec<_> = recent.filter_map(|r| Some((self.episode(r)?, r))).collect();
        // Some groups count on from earlier seasons, which would list an episode twice.
        if let Some(count) = self.show.episodes.filter(|n| all.iter().any(|(e, _)| e <= n)) {
            all.retain(|(e, _)| *e <= count);
        }
        all
    }

    /// The highest episode that fits, and its newest release.
    pub fn latest<'a>(&self, releases: &'a [Release]) -> Option<(u32, &'a Release)> {
        self.episodes(releases).into_iter().max_by_key(|(e, r)| (*e, r.time()))
    }

    /// Who releases this show, the busiest first.
    pub fn groups(&self, releases: &[Release]) -> Vec<String> {
        let mut groups: Vec<(usize, String)> = Vec::new();
        for r in releases.iter().filter(|r| r.time() + RECENT >= self.since && self.episode(r).is_some()) {
            let name = group(&r.title);
            match groups.iter_mut().find(|(_, g)| normal(g) == normal(&name)) {
                Some((count, _)) => *count += 1,
                None if !name.is_empty() => groups.push((1, name)),
                None => {}
            }
        }
        groups.sort_by_key(|(count, _)| std::cmp::Reverse(*count));
        groups.into_iter().map(|(_, g)| g).collect()
    }

    /// Remembers what was already out, so only later episodes are new.
    pub fn start(&mut self, releases: &[Release]) {
        let known = self.episodes(releases).into_iter().filter(|(_, r)| r.time() < self.since);
        self.after = Some(known.map(|(e, _)| e).max().unwrap_or(0));
    }

    /// Adds new episodes to `found`, and returns them.
    fn update(&mut self, releases: &[Release]) -> Vec<Found> {
        if self.after.is_none() {
            self.start(releases);
        }
        let after = self.after.unwrap_or(0);
        let mut best: Vec<(u32, &Release)> = Vec::new();
        for (episode, r) in self.episodes(releases) {
            if episode <= after || r.time() < self.since || self.found.iter().any(|f| f.episode == episode) {
                continue;
            }
            match best.iter_mut().find(|(e, _)| *e == episode) {
                Some((_, old)) if rank(r) > rank(old) => *old = r,
                Some(_) => {}
                None => best.push((episode, r)),
            }
        }
        best.sort_by_key(|(e, _)| *e);
        let new: Vec<Found> = best
            .into_iter()
            .map(|(episode, r)| Found { episode, release: r.clone(), state: State::New, auto: self.download })
            .collect();
        self.found.extend(new.iter().cloned());
        new
    }

    /// Whether nothing more is to be expected.
    pub fn is_over(&self, now: u64) -> bool {
        let last = self.found.iter().map(|f| f.release.time()).max().unwrap_or(0).max(self.since);
        matches!(self.show.status.as_str(), "FINISHED" | "CANCELLED") && now > last + 30 * DAY
    }

    /// Episodes that wait for you.
    pub fn waiting(&self) -> impl Iterator<Item = &Found> {
        self.found.iter().filter(|f| f.state == State::New && !f.auto)
    }

    /// For example `SubsPlease, 1080p`.
    pub fn choices(&self) -> String {
        let group = if self.group.trim().is_empty() { "Any group" } else { self.group.trim() };
        format!("{group}, {}", quality_text(self.quality).to_lowercase())
    }
}

pub fn quality_text(quality: u32) -> String {
    if quality == 0 { "Any quality".into() } else { format!("{quality}p") }
}

/// Like `normal`, but `Paw & Palaces` is also `Paw and Palaces`.
fn comparable(name: &str) -> String {
    name.split_whitespace().filter(|w| !w.eq_ignore_ascii_case("and")).map(normal).collect()
}

/// Whether a release is of that group and quality; an empty group and 0 stand for any.
pub fn is_made_by(title: &str, by: &str, height: u32) -> bool {
    (by.trim().is_empty() || normal(&group(title)) == normal(by)) && (height == 0 || quality(title) == Some(height))
}

pub fn is_dub(title: &str) -> bool {
    static DUB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\benglish dub\b|\[dub\]").unwrap());
    DUB.is_match(title)
}

/// The best release has the highest.
pub fn rank(r: &Release) -> (bool, bool, bool, bool, u32) {
    (!is_dub(&r.title), !r.remake, quality(&r.title) == Some(1080), r.trusted, r.seeders)
}

/// What is between round brackets, such as other names of the show.
fn in_brackets(title: &str) -> impl Iterator<Item = &str> {
    static ROUND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(([^()]{4,})\)?").unwrap());
    ROUND.captures_iter(title).filter_map(|c| c.get(1)).flat_map(|m| m.as_str().split(", "))
}

/// Who made a release: `[Group] Show` or `Show.1080p.x264-Group`. Empty if it does not say.
pub fn group(title: &str) -> String {
    static FIRST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:\[([^\]]+)\]|【([^】]+)】)").unwrap());
    static CODEC: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(?:26[45]|hevc|avc|av1|xvid)-([^\s\[(]+)").unwrap());
    static LAST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\S-([A-Za-z]\w*)\s*(?:[\[(].*)?$").unwrap());
    let title = title.strip_suffix(".mkv").or(title.strip_suffix(".mp4")).unwrap_or(title);
    [&*FIRST, &*CODEC, &*LAST]
        .iter()
        .find_map(|r| r.captures(title)?.iter().skip(1).flatten().next())
        .map(|m| m.as_str().trim().to_owned())
        .unwrap_or_default()
}

/// The nearest usual height; some services use odd ones such as 1462p.
pub fn quality(title: &str) -> Option<u32> {
    static SIZE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(?:(\d{3,4})p|\d{3,4}x(\d{3,4}))\b").unwrap());
    let height = SIZE.captures(title).and_then(|c| c.get(1).or(c.get(2))?.as_str().parse::<u32>().ok());
    match height {
        Some(..600) => Some(480),
        Some(600..900) => Some(720),
        Some(900..1500) => Some(1080),
        Some(_) => Some(2160),
        None => title.to_lowercase().contains("4k").then_some(2160),
    }
}

/// All the shows you follow.
pub struct Follows {
    file: PathBuf,
    all: Vec<Follow>,
}

impl Follows {
    /// Also returns a message when an existing file could not be used.
    pub fn load(file: PathBuf) -> (Self, Option<String>) {
        let (all, problem) = match std::fs::read_to_string(&file) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(all) => (all, None),
                Err(e) => {
                    let _ = std::fs::rename(&file, file.with_extension("damaged.json"));
                    (Vec::new(), Some(format!("The list of shows you follow was damaged and has been reset: {e}")))
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vec::new(), None),
            Err(e) => (Vec::new(), Some(format!("Could not read the shows you follow: {e}"))),
        };
        (Self { file, all }, problem)
    }

    fn save(&self) -> Result<()> {
        let tmp = self.file.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(&self.all)?)
            .and_then(|()| std::fs::rename(&tmp, &self.file))
            .context("Could not save the shows you follow")
    }

    pub fn all(&self) -> &[Follow] {
        &self.all
    }

    pub fn get(&self, show: i64) -> Option<&Follow> {
        self.all.iter().find(|f| f.show.id == show)
    }

    /// Adds a show, or replaces how it is followed.
    pub fn set(&mut self, follow: Follow) -> Result<()> {
        match self.all.iter_mut().find(|f| f.show.id == follow.show.id) {
            Some(old) => *old = follow,
            None => self.all.push(follow),
        }
        self.save()
    }

    pub fn remove(&mut self, show: i64) -> Result<()> {
        self.all.retain(|f| f.show.id != show);
        self.save()
    }

    /// Brings the facts from AniList up to date.
    pub fn refresh(&mut self, shows: Vec<Show>) -> Result<()> {
        for show in shows {
            if let Some(f) = self.all.iter_mut().find(|f| f.show.id == show.id) {
                (f.next, f.show) = (show.next, show);
            }
        }
        self.save()
    }

    /// Takes in what Nyaa has for a show, and returns the new episodes.
    pub fn update(&mut self, show: i64, releases: &[Release]) -> Result<Vec<Found>> {
        let Some(f) = self.all.iter_mut().find(|f| f.show.id == show) else { return Ok(Vec::new()) };
        let new = f.update(releases);
        self.save()?;
        Ok(new)
    }

    /// Call when a torrent was added, wherever you did that.
    pub fn mark(&mut self, info_hash: &str, state: State) -> Result<()> {
        let mut changed = false;
        for f in self.all.iter_mut().flat_map(|f| &mut f.found) {
            if f.release.info_hash == info_hash && f.state == State::New {
                (f.state, changed) = (state, true);
            }
        }
        if changed { self.save() } else { Ok(()) }
    }

    /// Episodes that still have to be downloaded.
    pub fn pending(&self) -> Vec<Release> {
        let found = self.all.iter().flat_map(|f| &f.found);
        found.filter(|f| f.auto && f.state == State::New).map(|f| f.release.clone()).collect()
    }

    pub fn waiting(&self) -> usize {
        self.all.iter().map(|f| f.waiting().count()).sum()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const NOW: u64 = 1_767_225_600; // 2026-01-01 00:00

    pub(crate) fn release(title: &str, date: &str) -> Release {
        Release { title: title.into(), date: date.into(), info_hash: format!("{title}{date}"), seeders: 5, ..Default::default() }
    }

    fn frieren() -> Follow {
        let mut show = Show::default();
        (show.id, show.episodes) = (1, Some(10));
        show.romaji = "Sousou no Frieren 2nd Season".into();
        show.english = Some("Frieren: Beyond Journey’s End Season 2".into());
        Follow::new(&show, NOW)
    }

    #[test]
    fn reads_group_and_quality() {
        for (name, who, height) in [
            ("[SubsPlease] Xing Men - 02 (480p) [E4DA69C8].mkv", "SubsPlease", Some(480)),
            ("Star Gate S01E02 1462p CR WEB-DL AAC2.0 H.264-VARYG (Xing Men, Multi-Subs)", "VARYG", Some(1080)),
            ("Rayearth (2026) S01E10 MULTi 1080p CR WEB-DL AAC2.0 x264-Tsundere-Raws.mkv", "Tsundere-Raws", Some(1080)),
            ("[Shridhuu][4K] Perfect World - EP288 V2", "Shridhuu", Some(2160)),
            ("[shincaps] Show - 05 (AT-X 1440x1080 MPEG2 AAC).ts", "shincaps", Some(1080)),
            ("Some Show - 05", "", None),
        ] {
            assert_eq!((group(name).as_str(), quality(name)), (who, height), "{name}");
        }
    }

    #[test]
    fn knows_the_show_and_season() {
        let f = frieren();
        assert_eq!((f.name.as_str(), f.season), ("Sousou no Frieren", Some(2)));
        for (name, episode) in [
            ("[SubsPlease] Sousou no Frieren S2 - 03 (1080p) [ABCD].mkv", Some(3)),
            ("[Erai-raws] Sousou no Frieren 2nd Season - 04v2 [1080p CR][MultiSub]", Some(4)),
            ("Frieren Beyond Journeys End S02E05 The Mage 1080p WEB-DL H.264-VARYG (Sousou no Frieren, Multi-Subs)", Some(5)),
            ("Mage of the End S02E05 1080p H.264-VARYG (Sousou no Frieren 2nd Season, Multi-Subs)", Some(5)),
            ("[A] Other Name - S02E06 [1080p] | Sousou no Frieren", Some(6)),
            ("[SubsPlease] Sousou no Frieren - 03 (1080p).mkv", None),
            ("[SubsPlease] Sousou no Frieren S2 (01-10) (1080p) [Batch]", None),
            ("[Ironclad] Sousou no Frieren - S02 [BD.1080p.AV1]", None),
            ("[X] Sousou no Frieren no Mahou Specials S2 - 03 (1080p)", None),
        ] {
            assert_eq!(f.episode(&release(name, "")), episode, "{name}");
        }
        let mut show = Show::default();
        (show.romaji, show.english) = ("Zi Jin: Yu Miao Fang".into(), Some("Paw & Palaces".into()));
        assert_eq!(Follow::new(&show, NOW).episode(&release("[SubsPlease] Paw and Palaces - 16 (1080p) [D393FC9F].mkv", "")), Some(16));
        // A name of your own reaches releases that shorten it.
        let mut show = Show::default();
        show.romaji = "Majutsu wo Kiwamete Tabi ni Deta Tensei Elf".into();
        let mut f = Follow::new(&show, NOW);
        let short = release("[SubsPlease] Tensei Elf - 01 (1080p) [BF2E2F27].mkv", "");
        assert_eq!(f.episode(&short), None);
        f.name = "Tensei Elf".into();
        assert_eq!(f.episode(&short), Some(1));
    }

    #[test]
    fn only_later_episodes_are_new() {
        let name = |who: &str, e: u32, q: &str| format!("[{who}] Sousou no Frieren S2 - {e:02} ({q}).mkv");
        let mut all = vec![
            release(&name("A", 1, "1080p"), "2025-12-20 10:00"),
            release(&name("A", 2, "1080p"), "2025-12-27 10:00"),
            release(&name("B", 3, "1080p"), "2025-12-31 10:00"),
        ];
        let mut f = Follow { group: "a".into(), ..frieren() };
        assert_eq!(f.latest(&all).unwrap().0, 2);
        assert_eq!(f.groups(&all), ["A", "B"]);
        assert!(f.update(&all).is_empty());
        assert_eq!(f.after, Some(2));

        all.push(release(&name("A", 1, "1080p"), "2026-01-02 10:00")); // an old one again
        all.push(release(&name("A", 3, "720p"), "2026-01-03 10:00"));
        all.push(release(&name("B", 4, "1080p"), "2026-01-03 10:00"));
        assert!(f.update(&all).is_empty(), "the wrong quality or group");
        // The fourth can come before the third, and one that counts on from season 1 is left out.
        all.push(release(&name("A", 4, "1080p"), "2026-01-09 10:00"));
        all.push(release(&name("A", 32, "1080p"), "2026-01-09 10:00"));
        assert_eq!(f.update(&all).iter().map(|n| n.episode).collect::<Vec<_>>(), [4]);
        all.push(release(&name("A", 3, "1080p"), "2026-01-10 10:00"));
        all.push(release(&name("A", 4, "1080p"), "2026-01-10 10:00"));
        assert_eq!(f.update(&all).iter().map(|n| n.episode).collect::<Vec<_>>(), [3]);
        assert!(f.update(&all).is_empty(), "each one once");
    }

    #[test]
    fn a_second_part_may_count_on() {
        // The first part had episodes 1 to 12, long ago.
        let mut f = frieren();
        f.show.episodes = Some(12);
        let all = [
            release("[A] Sousou no Frieren S2 - 12 (1080p)", "2025-09-01 10:00"),
            release("[A] Sousou no Frieren S2 - 13 (1080p)", "2026-01-03 10:00"),
        ];
        assert_eq!(f.update(&all).iter().map(|n| n.episode).collect::<Vec<_>>(), [13]);
    }

    #[test]
    fn picks_the_best_of_several() {
        let mut f = Follow { quality: 0, ..frieren() };
        let at = "2026-01-03 10:00";
        let mut all = vec![
            release("[Yameii] Sousou no Frieren - S02E01 [English Dub] [1080p]", at),
            release("[A] Sousou no Frieren S2 - 01 (720p)", at),
            release("[B] Sousou no Frieren S2 - 01 (1080p)", at),
            release("[C] Sousou no Frieren S2 - 01 (1080p)", at),
        ];
        all[0].seeders = 900;
        all[1].seeders = 800;
        all[3].seeders = 50;
        assert!(f.update(&all)[0].release.title.starts_with("[C]"));
    }

    #[test]
    fn is_kept_on_disk_until_dealt_with() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("follows.json");
        let (mut follows, _) = Follows::load(file.clone());
        follows.set(Follow { download: true, after: Some(0), ..frieren() }).unwrap();
        let r = release("[A] Sousou no Frieren S2 - 01 (1080p)", "2026-01-03 10:00");
        assert_eq!(follows.update(1, std::slice::from_ref(&r)).unwrap().len(), 1);

        let (mut follows, problem) = Follows::load(file.clone());
        assert!(problem.is_none());
        assert_eq!((follows.pending(), follows.waiting()), (vec![r.clone()], 0), "tried again next time");
        follows.mark(&r.info_hash, State::Taken).unwrap();
        assert!(Follows::load(file.clone()).0.pending().is_empty());
        assert!(follows.update(1, &[r]).unwrap().is_empty());
        follows.remove(1).unwrap();
        assert!(Follows::load(file.clone()).0.all().is_empty());

        std::fs::write(&file, "nonsense").unwrap();
        assert!(Follows::load(file.clone()).1.is_some());
        assert!(file.with_extension("damaged.json").exists());
    }

    #[test]
    fn stops_a_month_after_the_end() {
        let mut f = frieren();
        assert!(!f.is_over(NOW + 90 * DAY));
        f.show.status = "FINISHED".into();
        assert!(!f.is_over(NOW + 20 * DAY) && f.is_over(NOW + 31 * DAY));
    }
}
