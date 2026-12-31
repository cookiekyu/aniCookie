//! Works out the show, season and episode from release names such as
//! `[Group] Show 2nd Season - 05 [1080p].mkv` or `Show.S02E05.1080p.WEB-DL.mkv`.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use crate::library::{Video, is_video};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Guess {
    /// Possible names without season, best first.
    pub titles: Vec<String>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub year: Option<u32>,
}

macro_rules! regex {
    ($name:ident, $pattern:literal) => {
        pub(crate) static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).unwrap());
    };
}
regex!(LEADING_TAGS, r"^(?:\s*(?:\[[^\]]*\]|【[^】]*】)[\s-]*)+");
regex!(SEASON_EPISODE, r"(?i)\bS(\d{1,2})[ .]?E(\d{1,4})(?:v\d)?");
regex!(DASH_EPISODE, r"\s-\s*(\d{1,4})(?:v\d)?(?:[\s\[(~-]|$)");
regex!(BRACKET_EPISODE, r"\[(\d{1,3})(?:v\d)?\]");
regex!(WORD_EPISODE, r"(?i)\b(?:episode|ep|e)[ .]?(\d{1,4})(?:v\d)?\b");
regex!(PLAIN_EPISODE, r"\s(0\d{1,2})(?:v\d)?\s*(?:[\[(]|$)");
regex!(
    NOISE,
    r"(?i)[\[(]|\b(?:\d{3,4}p|4k|blu-?ray|bd|bd-?rip|web|web-?dl|web-?rip|dvd|dvd-?rip|x26[45]|hevc|multi|remux|remastered|uncensored)\b"
);
regex!(YEAR, r"\(((?:19|20)\d\d)\)");
regex!(BARE_YEAR, r"\s((?:19|20)\d\d)$");
regex!(
    SEASON,
    r"(?i)\bseason\s*(\d{1,2})\b|\b(\d{1,2})(?:st|nd|rd|th)\s+season\b|\bs(\d{1,2})\b|第\s*(\d{1,2})\s*期"
);
// A plain number at the end, as in `Show 2`, but not `Show Part 2`.
regex!(NUMBERED, r"(?i)^(.*?)(\S+)\s([2-9])$");
regex!(ROMAN, r"\s(II|III|IV)$");
regex!(PART, r"(?i)\s(?:part|cour)\s*\d{1,2}$");

/// What to type into Nyaa's search to find a show: release names mark seasons in many ways,
/// and punctuation such as `-` and `"` has a meaning there.
pub fn search_text(title: &str) -> String {
    let title = YEAR.replace_all(title, " ");
    // What follows the season is usually the name of that season.
    let end = SEASON.find(&title).map(|m| m.start()).filter(|at| *at > 0).unwrap_or(title.len());
    let title = PART.replace(title[..end].trim(), "");
    // AniList writes ’ where releases have ', and Nyaa does not treat them as the same.
    let title = split_season(&title).0.replace('’', "'");
    let words: String = title.chars().map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' }).collect();
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Takes a season marker out of a title.
pub fn split_season(title: &str) -> (String, Option<u32>) {
    let mut season = None;
    let mut base = SEASON
        .replace_all(title.trim(), |c: &regex::Captures| {
            season = season.or_else(|| c.iter().skip(1).flatten().next()?.as_str().parse().ok());
            " "
        })
        .into_owned();
    if season.is_none()
        && let Some(c) = ROMAN.captures(&base)
    {
        season = Some(match &c[1] {
            "II" => 2,
            "III" => 3,
            _ => 4,
        });
        base = ROMAN.replace(&base, "").into_owned();
    }
    if season.is_none()
        && let Some(c) = NUMBERED.captures(&base)
        && !["part", "cour", "vol", "vol."].contains(&c[2].to_lowercase().as_str())
    {
        season = c[3].parse().ok();
        base = format!("{}{}", &c[1], &c[2]);
    }
    (tidy(&base), season)
}

fn tidy(text: &str) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    words.trim_matches(|c: char| c.is_whitespace() || "-–|/:,_".contains(c)).to_owned()
}

/// Letters and digits only, for comparing.
pub fn normal(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .map(|c| match c {
            'ō' | 'ô' => 'o',
            'ū' | 'û' => 'u',
            'ā' | 'â' => 'a',
            'ē' => 'e',
            'ī' => 'i',
            c => c,
        })
        .collect()
}

pub fn parse(name: &str) -> Guess {
    // Torrent names can contain slashes, so this must not treat them as folders.
    let stem = name.rsplit_once('.').filter(|_| is_video(Path::new(name))).map_or(name, |(stem, _)| stem);
    let mut text = stem.replace('_', " ");
    if !text.trim().contains(' ') {
        text = text.replace('.', " ");
    }
    let mut parts = text.split(" | ");
    let main = LEADING_TAGS.replace(parts.next().unwrap_or(""), "").into_owned();

    let mut guess = Guess::default();
    let mut end = main.len();
    let number = |c: &regex::Captures, i: usize| c.get(i).and_then(|m| m.as_str().parse().ok());
    if let Some(c) = SEASON_EPISODE.captures(&main) {
        (guess.season, guess.episode) = (number(&c, 1), number(&c, 2));
        end = c.get(0).unwrap().start();
    } else {
        for pattern in [&DASH_EPISODE, &BRACKET_EPISODE, &WORD_EPISODE, &PLAIN_EPISODE] {
            if let Some(c) = pattern.captures(&main) {
                guess.episode = number(&c, 1);
                end = c.get(0).unwrap().start();
                break;
            }
        }
    }

    let names = std::iter::once(&main[..end]).flat_map(|m| m.split(" / ")).chain(parts);
    for name in names {
        let name = LEADING_TAGS.replace(name, "");
        guess.year = guess.year.or_else(|| YEAR.captures(&name).and_then(|c| number(&c, 1)));
        let name = YEAR.replace_all(&name, " ");
        let cut = NOISE.find_iter(&name).map(|m| m.start()).find(|at| *at > 0).unwrap_or(name.len());
        let mut name = tidy(&name[..cut]);
        if let Some(c) = BARE_YEAR.captures(&name) {
            guess.year = guess.year.or(number(&c, 1));
            name = BARE_YEAR.replace(&name, "").into_owned();
        }
        let (base, season) = split_season(&name);
        guess.season = guess.season.or(season);
        // Something like "01" or "Vol" alone says nothing about the show.
        if normal(&base).chars().filter(|c| c.is_alphabetic()).count() >= 2 && !guess.titles.contains(&base) {
            guess.titles.push(base);
        }
    }
    guess
}

/// Uses the torrent's name where the file's own name says too little, as with `01.mkv`.
pub fn guess(video: &Video) -> Guess {
    let mut file = parse(&video.name());
    let torrent = parse(&video.group);
    if file.titles.is_empty() {
        file.titles = torrent.titles;
        file.season = file.season.or(torrent.season);
        if file.episode.is_none() {
            file.episode = video.path.file_stem().and_then(|s| s.to_str()).and_then(|s| s.trim().parse().ok());
        }
    } else if file.titles.first().map(|t| normal(t)) == torrent.titles.first().map(|t| normal(t)) {
        file.season = file.season.or(torrent.season);
    }
    file.year = file.year.or(torrent.year);
    file
}

impl Guess {
    /// The same for every episode of a season. `None` if no name was found.
    pub fn key(&self) -> Option<String> {
        let title = normal(self.titles.first()?);
        Some(format!("{title}|{}|{}", self.season.unwrap_or(1), self.year.unwrap_or(0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_text_suits_nyaa() {
        for (title, text) in [
            ("Kyouran Reijou Nia Liston", "Kyouran Reijou Nia Liston"),
            ("Disney Twisted-Wonderland: THE ANIMATION - Season 2: EPISODE of SAVANACLAW", "Disney Twisted Wonderland THE ANIMATION"),
            ("Re:ZERO -Starting Life in Another World- Season 4", "Re ZERO Starting Life in Another World"),
            ("Tensei Shitara Ken deshita 2nd Season Part 2", "Tensei Shitara Ken deshita"),
            ("Magic Knight Rayearth (2026)", "Magic Knight Rayearth"),
            ("Spy x Family Part 2", "Spy x Family"),
            ("Demons' Crest", "Demons' Crest"),
            ("Frieren: Beyond Journey’s End", "Frieren Beyond Journey's End"),
            ("Mob Psycho 100 II", "Mob Psycho 100"),
        ] {
            assert_eq!(search_text(title), text);
        }
    }

    #[test]
    fn real_release_names() {
        for (name, title, season, episode) in [
            ("[Erai-raws] Yozakura-san Chi no Daisakusen 2nd Season Part 2 - 12 [1080p DSNP WEBRip HEVC AAC][MultiSub][16BE6DA6].mkv", "Yozakura-san Chi no Daisakusen Part 2", Some(2), Some(12)),
            ("[Spartanoah] The Detective is Already Dead - S02E13 [1080p CR WEB-DL AVC DDP2.0].mkv", "The Detective is Already Dead", Some(2), Some(13)),
            ("[Anime Time] Reincarnated As A Sword - S02E011 [1080p][HEVC 10bit x265][AAC][Dual-Audio] [ENG Sub] [Weekly].mkv", "Reincarnated As A Sword", Some(2), Some(11)),
            ("[Chihiro] Slime Taoshite 300-nen Shiranai Uchi ni Level Max ni Nattemashita Season 2 - 10 [1080p HEVC AAC][F442FC61].mkv", "Slime Taoshite 300-nen Shiranai Uchi ni Level Max ni Nattemashita", Some(2), Some(10)),
            ("Trigun.Stampede.S02E03.MULTi.1080p.BluRay.x265-KAF.mkv", "Trigun Stampede", Some(2), Some(3)),
            ("Trigun.Stampede.S02.MULTi.1080p.BluRay.x265-KAF", "Trigun Stampede", Some(2), None),
            ("[绿茶字幕组] 青之箱 第二季 / Ao no Hako S2 [09][WebRip][1080p][简繁日内封].mp4", "青之箱 第二季", Some(2), Some(9)),
            ("[Shridhuu][1080p] Perfect World - EP288 V2.mkv", "Perfect World", None, Some(288)),
            ("[Kozame] Odekake Kozame (Little Shark's Outings) - 98 [1080p] [CD4C2206].mkv", "Odekake Kozame", None, Some(98)),
            ("[Cryooon] Witch Hat Atelier Season 1 (S01) (BD Remux 1080p AVC FLAC) [Dual Audio] | Tongari Boushi no Atelier", "Witch Hat Atelier", Some(1), None),
            ("Magic Knight Rayearth (2026) S01E10 MULTi AD 1080p CR WEB-DL AAC2.0 x264-Tsundere-Raws.mkv", "Magic Knight Rayearth", Some(1), Some(10)),
            ("[WZF]Aa!_Megami-sama!_-_Ep_22[HI10p][X264-AC3].mkv", "Aa! Megami-sama!", None, Some(22)),
            ("[GSH] Vampire Wars (1990) (WEB 1080p AVC DDP) [RoSub].mkv", "Vampire Wars", None, None),
            ("Mob Psycho 100 II - 05v2 [720p].mkv", "Mob Psycho 100", Some(2), Some(5)),
        ] {
            let g = parse(name);
            assert_eq!((g.titles.first().map(String::as_str), g.season, g.episode), (Some(title), season, episode), "{name}");
        }
        assert_eq!(parse("[GSH] Vampire Wars (1990) [RoSub].mkv").year, Some(1990));
        assert_eq!(parse("[A] One (WEB) | Two").titles, ["One", "Two"]);
    }

    #[test]
    fn bare_file_names_use_the_torrent() {
        let video = |path: &str, group: &str| Video { path: path.into(), group: group.into(), ..Default::default() };
        let group = "[Sub] Some Show S2 (BD 1080p)";
        let a = guess(&video("x/03.mkv", group));
        assert_eq!((a.titles[0].as_str(), a.season, a.episode), ("Some Show", Some(2), Some(3)));
        let b = guess(&video("x/Some Show - 04.mkv", group));
        assert_eq!((b.season, b.episode), (Some(2), Some(4)));
        assert_eq!(a.key(), b.key());
    }
}
