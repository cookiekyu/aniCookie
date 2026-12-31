//! Finds releases of one season, one episode or a whole season, going by how they are named.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::follow::{is_made_by, quality_text};
use crate::titles::{BRACKET_EPISODE, DASH_EPISODE, PLAIN_EPISODE, SEASON, SEASON_EPISODE, WORD_EPISODE, parse};

macro_rules! regex {
    ($name:ident, $pattern:literal) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).unwrap());
    };
}
// `01-12`, `E01-E12` and `01 ~ 12`, but `8 - 12` is episode 12 of a show whose name ends in 8.
regex!(
    RANGE,
    r"(?i)(?:^|[\s\[(])(?:(?:S\d{1,2})?EP?)?(?:(\d{1,4})-|(\d{1,4})\s?[~～]\s?|(0\d{1,3})\s-\s)(?:EP?)?(\d{1,4})(?:\D|$)"
);
regex!(OF, r"(?i)[\[(\s](\d{1,4})\s(?:of|из)\s(\d{1,4})[\])\s]");
// `S01-S03`, `S01-03` and `Seasons 1-3`.
regex!(SEASONS, r"(?i)\b(?:S(\d{1,2})\s?[-~]\s?S(\d{1,2})|S0?(1)-(0[2-9])|seasons\s(\d{1,2})\s?[-~&+]\s?(\d{1,2}))\b");
regex!(LOOSE_SEASON, r"(?i)\bS(\d{1,2})v\d\b");
regex!(CHINESE_SEASON, r"第([一二三四五六七八九])[季期]");
regex!(WHOLE, r"(?i)\bbatch\b|\bcomplete\b|全集|合集");
regex!(DISC, r"(?i)\b(?:bd|bd-?rip|bdmv|blu-?ray|bd-?remux)\b");
regex!(VOLUME, r"(?i)\b(?:vol(?:ume)?|box)[ .]*\d");
regex!(EXTRA, r"(?i)\s-\s(?:ova|oad|ona|movie|specials?|ncop|nced|ost)\b");

/// What a release holds, as far as its name tells.
#[derive(Debug, Default, PartialEq)]
struct Contents {
    seasons: BTreeSet<u32>,
    /// A number at the end of the name, which is a season or part of the name.
    maybe: Option<u32>,
    /// First and last.
    episodes: Option<(u32, u32)>,
    complete: bool,
}

fn contents(name: &str) -> Contents {
    let mut text = name.replace('_', " ");
    if !text.trim().contains(' ') {
        text = text.replace('.', " ");
    }
    let number = |c: &regex::Captures, i: usize| c.get(i).and_then(|m| m.as_str().parse::<u32>().ok());
    let first = |c: &regex::Captures| (1..c.len()).find_map(|i| number(c, i));

    let mut seasons: BTreeSet<u32> = [&SEASON, &SEASON_EPISODE, &LOOSE_SEASON]
        .iter()
        .flat_map(|r| r.captures_iter(&text).filter_map(|c| first(&c)).collect::<Vec<_>>())
        .collect();
    for c in SEASONS.captures_iter(&text) {
        let ends: Vec<u32> = (1..c.len()).filter_map(|i| number(&c, i)).collect();
        seasons.extend(ends[0]..=ends[1]);
    }
    seasons.extend(CHINESE_SEASON.captures_iter(&text).filter_map(|c| {
        "一二三四五六七八九".chars().position(|n| c[1].starts_with(n)).map(|i| i as u32 + 1)
    }));

    let unseasoned = SEASONS.replace_all(&text, " ");
    let year = |n: u32| (1900..2100).contains(&n);
    let range = RANGE.captures_iter(&unseasoned).find_map(|c| {
        let (a, b) = (first(&c)?, number(&c, 4)?);
        (a < b && !year(b)).then_some((a, b))
    });
    let part = OF.captures(&text).and_then(|c| Some((number(&c, 1)?, number(&c, 2)?))).filter(|(a, b)| a <= b);
    let single = || {
        if let Some(c) = SEASON_EPISODE.captures(&text) {
            return number(&c, 2);
        }
        let text = SEASON.replace_all(&unseasoned, " ");
        [&DASH_EPISODE, &BRACKET_EPISODE, &WORD_EPISODE, &PLAIN_EPISODE]
            .iter()
            .find_map(|r| r.captures(&text).and_then(|c| number(&c, 1)).filter(|n| !year(*n)))
    };
    let disc = DISC.is_match(&text);
    let episodes = range.or(part.map(|(a, _)| (1, a))).or_else(|| single().map(|n| (n, n)));
    let complete = WHOLE.is_match(&text)
        || !VOLUME.is_match(&text) && match (part, episodes) {
            (Some((a, b)), _) => a == b,
            // A few episodes in one torrent are not a season yet.
            (_, Some((a, b))) => a < b && (a <= 1 && b >= 6 || disc && b - a >= 9),
            (_, None) => (disc || !seasons.is_empty()) && !EXTRA.is_match(&text),
        };
    let maybe = if seasons.is_empty() { parse(name).season } else { None };
    Contents { seasons, maybe, episodes, complete }
}

/// The episode, if a release holds exactly one.
pub fn single(name: &str) -> Option<u32> {
    let c = contents(name);
    c.episodes.filter(|(a, b)| a == b && !c.complete).map(|(a, _)| a)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wanted {
    pub season: Option<u32>,
    pub episode: Option<u32>,
    /// Only torrents with a whole season; `episode` then does not count.
    pub complete: bool,
    /// Empty for any.
    pub group: String,
    /// 0 for any.
    pub quality: u32,
}

impl Wanted {
    pub fn is_any(&self) -> bool {
        *self == Self::default()
    }

    /// For example `season 2, episode 5`.
    pub fn text(&self) -> String {
        let mut parts = Vec::new();
        parts.extend(self.season.map(|s| format!("season {s}")));
        if self.complete {
            parts.push("complete".into());
        } else {
            parts.extend(self.episode.map(|e| format!("episode {e}")));
        }
        if !self.group.is_empty() {
            parts.push(self.group.clone());
        }
        if self.quality != 0 {
            parts.push(quality_text(self.quality));
        }
        parts.join(", ")
    }

    /// Searches that together find what is wanted. Each one gets only the newest 75 matches,
    /// so they have to name it; `fits` then removes what does not belong.
    /// Quotes are no use here: Nyaa then demands that phrase, even as one of several choices.
    pub fn queries(&self, title: &str) -> Vec<String> {
        let mut all = self.episode_queries(title);
        if !self.group.is_empty() {
            all.iter_mut().for_each(|q| *q = format!("{q} {}", self.group).trim().to_owned());
        }
        // Some names give the size as 1920x1080, so also search without it.
        let height = match self.quality {
            0 => return all,
            2160 => "(2160p|4K)".into(),
            q => format!("{q}p"),
        };
        all.into_iter().flat_map(|q| [format!("{q} {height}").trim().to_owned(), q]).collect()
    }

    fn episode_queries(&self, title: &str) -> Vec<String> {
        if self.season.is_none() && self.episode.is_none() && !self.complete {
            return vec![title.to_owned()];
        }
        let title = if title.contains('|') { format!("({title})") } else { title.to_owned() };
        let with = |any_of: Vec<String>| format!("{title} ({})", any_of.join("|")).trim().to_owned();
        let season = self.season.map(|s| {
            let nth = match s {
                1 => "1st".into(),
                2 => "2nd".into(),
                3 => "3rd".into(),
                s => format!("{s}th"),
            };
            with(vec![format!("S{s:02}"), format!("S{s}"), format!("(Season {s})"), format!("(Season {s:02})"), format!("({nth} Season)")])
        });
        if self.complete {
            let mut whole: Vec<String> = ["batch", "complete", "全集", "合集"].map(String::from).into();
            whole.extend((10..=13).chain(22..=28).map(|last| format!("01-{last}")));
            let discs = ["BD", "BDRip", "BluRay"].map(String::from).into();
            // Without single episodes, so that they do not use up the 75.
            let singles: String = self.season.map_or(1..=6, |s| s..=s).map(|s| format!(" -S{s:02}E")).collect();
            return vec![with(whole), with(discs), season.unwrap_or(title) + &singles];
        }
        if let Some(e) = self.episode {
            let seasons = self.season.map_or(1..=6, |s| s..=s);
            let mut names = vec![format!("{e:02}"), format!("{e:02}v2"), format!("E{e:02}"), format!("EP{e:02}")];
            names.extend(seasons.map(|s| format!("S{s:02}E{e:02}")));
            return vec![with(names)];
        }
        // First seasons are often not marked, so the plain name is needed too.
        season.into_iter().chain([title]).collect()
    }

    /// Whether a release is what is wanted. `title` is what was searched for.
    pub fn fits(&self, name: &str, title: &str) -> bool {
        let c = contents(name);
        let in_title = |n: u32| title.split_whitespace().any(|w| w.parse() == Ok(n));
        let season = self.season.is_none_or(|s| match c.maybe.filter(|n| !in_title(*n)) {
            _ if !c.seasons.is_empty() => c.seasons.contains(&s),
            Some(n) => n == s,
            // Later seasons sometimes just count on, for example from 29.
            None => s == 1 && !(self.complete && c.episodes.is_some_and(|(a, _)| a > 1)),
        });
        let what = if self.complete {
            c.complete
        } else {
            self.episode.is_none_or(|e| match c.episodes {
                Some(found) => found == (e, e),
                // For example `One Piece 969 (720p)`.
                None => !c.complete && e >= 10 && !in_title(e) && name.split_whitespace().any(|w| w.parse() == Ok(e)),
            })
        };
        season && what && is_made_by(name, &self.group, self.quality)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_and_quality() {
        let w = Wanted { group: "erai raws".into(), quality: 1080, ..Default::default() };
        assert_eq!(w.queries("Show"), ["Show erai raws 1080p", "Show erai raws"]);
        assert_eq!(w.text(), "erai raws, 1080p");
        assert!(w.fits("[Erai-raws] Show - 05 [1080p CR WEBRip]", "Show"));
        assert!(!w.fits("[Erai-raws] Show - 05 [720p CR WEBRip]", "Show"));
        assert!(!w.fits("[SubsPlease] Show - 05 (1080p)", "Show"));
        let w = Wanted { quality: 1080, ..Default::default() };
        assert!(w.fits("[shincaps] Show - 05 (AT-X 1440x1080 MPEG2 AAC).ts", "Show"));
        assert_eq!(Wanted::default().queries("a|b"), ["a|b"]);
    }

    #[test]
    fn reads_real_names() {
        // Seasons, first and last episode, complete.
        type Case = (&'static str, &'static [u32], Option<(u32, u32)>, bool);
        let cases: &[Case] = &[
            ("[Greek-Nakama] Sousou no Frieren S2 - 07 [1080p][053C4F2B].mkv", &[2], Some((7, 7)), false),
            ("Sousou.No.Frieren.S02E05.MULTi.1080p.WEBRiP.x265-KAF", &[2], Some((5, 5)), false),
            ("[shincaps] Sousou no Frieren 2nd Season - 05 (AT-X 1440x1080 MPEG2 AAC).ts", &[2], Some((5, 5)), false),
            ("【TSDM字幕组】[学生会也有洞！][05][MKV][WEB-DL][HEVC 10bit 1080p AAC]", &[], Some((5, 5)), false),
            ("[ToonsHub] One Piece EP1166 1080p CR WEB-DL DUAL AAC2.0 H.264", &[], Some((1166, 1166)), false),
            ("[SubsPlease] One Piece - 1136 (480p) [6A600A49].mkv", &[], Some((1136, 1136)), false),
            ("[A] Kaiju No. 8 - 12 [1080p].mkv", &[], Some((12, 12)), false),
            ("[SubsPlease] Sousou no Frieren S2 (01-10) (1080p) [Batch]", &[2], Some((1, 10)), true),
            ("[Erai-raws] Sousou no Frieren - 01 ~ 28 [1080p][HEVC][BATCH]", &[], Some((1, 28)), true),
            ("[Bird] Gensou Suikoden (1080p) 01 - 12 [Batch]", &[], Some((1, 12)), true),
            ("[Lilith-Raws] 葬送的芙莉蓮 / Sousou no Frieren [01-28][Baha][WebDL 1080p AVC AAC][CHT]", &[], Some((1, 28)), true),
            ("【喵萌奶茶屋】★01月新番★[葬送的芙莉莲 / Sousou no Frieren][29-38][BDRip][1080p]", &[], Some((29, 38)), true),
            ("[-KS-] One Piece - Season 10 Voyage 2 (588-600) [1080p] [CC] [FUNimation]", &[10], Some((588, 600)), false),
            ("[Judas] Sousou no Frieren (Season 01) [BD 1080p][HEVC x265 10bit] (Batch)", &[1], None, true),
            ("[Ironclad] Sousou no Frieren - S02 [WEB.1080p.AV1] | Frieren", &[2], None, true),
            ("[AUTISM] Sousou no Frieren - S01v2 (BD Remux 1080p AVC FLAC)", &[1], None, true),
            ("[H-Enc] 葬送的芙莉莲 第二季 (BDRip 1080p HEVC FLAC)", &[2], None, true),
            ("Sousou no Frieren S01-02 [Vostfr][CR WEB-Rip][1080p AV1 10-bit]", &[1, 2], None, true),
            ("[Ryuuga] - Mob Psycho 100 S01-S03+OVA - [1080p-AAC LC-x264]", &[1, 2, 3], None, true),
            ("[Judas] Mob Psycho 100 (Seasons 1-2 + OVA + Specials) [BD 1080p] (Batch)", &[1, 2], None, true),
            ("[Lilith-Raws] Mob Psycho 100 S02 - OVA [Baha][WEB-DL][1080p]", &[2], None, false),
            ("[ReinForce] Sousou no Frieren Vol 6 (BDRip 1920x1080 x264 FLAC)", &[], None, false),
            ("[DBD-Raws][Sousou no Frieren][25-28TV][BOX7][1080P][BDRip]", &[], Some((25, 28)), false),
            ("[ReinForce] Sousou no Frieren (BDRip 1920x1080 x264 FLAC)", &[], None, true),
            ("Sousou no Frieren TV-2 | Frieren 2 [2026] [05 of 10] [WEB]", &[], Some((1, 5)), false),
            ("Sousou no Frieren TV-2 | Frieren 2 [2026] [10 of 10] [WEB]", &[], Some((1, 10)), true),
        ];
        for (name, seasons, episodes, complete) in cases {
            let c = contents(name);
            assert_eq!((c.seasons.into_iter().collect::<Vec<_>>(), c.episodes, c.complete), (seasons.to_vec(), *episodes, *complete), "{name}");
        }
    }

    #[test]
    fn keeps_only_what_is_wanted() {
        let want = |season, episode, complete| Wanted { season, episode, complete, ..Default::default() };
        let fits = |w: Wanted, name: &str| w.fits(name, "Kaiju No 8");
        assert!(fits(want(Some(1), Some(5), false), "[A] Kaiju No. 8 - 05 [1080p].mkv"), "unmarked is the first season");
        assert!(!fits(want(Some(2), Some(5), false), "[A] Kaiju No. 8 - 05 [1080p].mkv"));
        assert!(fits(want(None, Some(5), false), "Kaiju No. 8 S02E05 1080p"));
        assert!(!fits(want(None, Some(5), false), "Kaiju No. 8 S02 (01-11) [Batch]"));
        assert!(fits(want(Some(2), None, true), "Kaiju No. 8 S02 (01-11) [Batch]"));
        assert!(!fits(want(Some(1), None, true), "Kaiju No. 8 S02 (01-11) [Batch]"));
        assert!(!fits(want(Some(1), None, true), "[A] Kaiju No. 8 [29-38][BDRip]"));
        assert!(!want(Some(1), None, false).fits("[A] Oshi no Ko 2 - 05 [1080p].mkv", "Oshi no Ko"));
        assert!(want(Some(2), None, false).fits("[A] Oshi no Ko 2 - 05 [1080p].mkv", "Oshi no Ko"));
        assert!(want(None, Some(969), false).fits("[Anime Land] One Piece 969 (WEBRip 720p) RAW [F1E60072].mp4", "One Piece"));
    }

    #[test]
    fn asks_nyaa_for_it() {
        assert_eq!(Wanted::default().queries("a|b"), ["a|b"]);
        let one = Wanted { season: Some(2), episode: Some(5), complete: false, ..Default::default() };
        assert_eq!(one.queries("Frieren"), ["Frieren (05|05v2|E05|EP05|S02E05)"]);
        assert_eq!(one.queries("a|b"), ["(a|b) (05|05v2|E05|EP05|S02E05)"]);
        assert_eq!(Wanted { complete: true, ..one }.queries("Frieren")[2], "Frieren (S02|S2|(Season 2)|(Season 02)|(2nd Season)) -S02E");
    }
}
