//! Picks the release of the next episode to stream without asking, or none if in doubt.

use anyhow::Result;

use crate::anilist::Show;
use crate::follow::{Follow, group, is_dub, quality, rank};
use crate::library::Video;
use crate::nyaa::{Client, Release};
use crate::titles::{guess, normal, search_text};
use crate::wanted::Wanted;

const ANIME: &str = "1_0";
const ENGLISH: &str = "Anime - English-translated";
/// With fewer, a stream would likely stall.
const MIN_SEEDERS: u32 = 5;

/// An episode, and what the one before it was like.
pub struct Wish {
    /// Knows the names and the season.
    follow: Follow,
    episode: u32,
    /// Empty if unknown.
    group: String,
    quality: Option<u32>,
    dub: bool,
    /// Only this group will do, because others may number the seasons differently.
    only_group: bool,
}

impl Wish {
    /// `seen` is a video of the same show.
    pub fn new(show: &Show, episode: u32, seen: &Video) -> Self {
        let read = guess(seen);
        let mut follow = Follow::new(show, 0);
        // How its releases are named counts; one without a season is of the first.
        let season = read.season.unwrap_or(1);
        let only_group = follow.season.unwrap_or(1) != season;
        follow.season = Some(season);
        if let Some(title) = read.titles.first() {
            follow.name = search_text(title);
        }
        let names = [seen.group.clone(), seen.name()];
        Self {
            follow,
            episode,
            group: names.iter().map(|n| group(n)).find(|g| !g.is_empty()).unwrap_or_default(),
            quality: names.iter().find_map(|n| quality(n)),
            dub: names.iter().any(|n| is_dub(n)),
            only_group,
        }
    }

    fn same_group(&self, r: &Release) -> bool {
        !self.group.is_empty() && normal(&group(&r.title)) == normal(&self.group)
    }

    fn fits(&self, r: &Release) -> bool {
        self.follow.episode(r) == Some(self.episode)
            && r.seeders >= MIN_SEEDERS
            && is_dub(&r.title) == self.dub
            && self.quality.is_none_or(|q| quality(&r.title) == Some(q))
            && (self.same_group(r) || !self.only_group && r.category == ENGLISH)
    }

    /// The same group goes before any other.
    fn best<'a>(&self, releases: &'a [Release]) -> Option<&'a Release> {
        releases.iter().filter(|r| self.fits(r)).max_by_key(|r| (self.same_group(r), rank(r)))
    }

    /// Asks Nyaa under each name of the show, until the same group turns up.
    pub fn search(&self, client: &Client) -> Result<Option<Release>> {
        let wanted = Wanted {
            season: self.follow.season,
            episode: Some(self.episode),
            quality: self.quality.unwrap_or(0),
            ..Default::default()
        };
        let mut all = Vec::new();
        for name in self.follow.names() {
            for query in wanted.queries(&name) {
                all.extend(client.search(&query, ANIME, "0")?);
                if let Some(r) = self.best(&all).filter(|r| self.same_group(r)) {
                    return Ok(Some(r.clone()));
                }
            }
        }
        Ok(self.best(&all).cloned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wish(romaji: &str, episode: u32, seen: &str) -> Wish {
        let mut show = Show::default();
        (show.id, show.romaji) = (1, romaji.into());
        Wish::new(&show, episode, &Video { path: seen.into(), group: seen.into(), ..Default::default() })
    }

    fn release(title: &str, seeders: u32) -> Release {
        Release { title: title.into(), info_hash: title.into(), category: ENGLISH.into(), seeders, ..Default::default() }
    }

    fn best(w: &Wish, all: &[Release]) -> Option<String> {
        w.best(all).map(|r| r.title.clone())
    }

    #[test]
    fn stays_with_the_group_and_quality() {
        let w = wish("Moonlit Road", 3, "[B] Moonlit Road - 02 [1080p].mkv");
        let mut all = vec![
            release("[A] Moonlit Road - 03 [1080p].mkv", 900),
            release("[B] Moonlit Road - 03 [720p].mkv", 800),
            release("[B] Moonlit Road - 02 [1080p].mkv", 800),
            release("[B] Moonlit Road - 03 [1080p].mkv", 20),
        ];
        assert_eq!(best(&w, &all).unwrap(), "[B] Moonlit Road - 03 [1080p].mkv");
        all[3].seeders = 1;
        assert_eq!(best(&w, &all).unwrap(), "[A] Moonlit Road - 03 [1080p].mkv", "the other would stall");
        all[0].category = "Anime - Non-English-translated".into();
        assert_eq!(best(&w, &all), None);
    }

    #[test]
    fn picks_nothing_in_doubt() {
        let w = wish("Moonlit Road", 3, "[B] Moonlit Road - 02 [1080p].mkv");
        for title in [
            "[A] Moonlit Road S2 - 03 [1080p].mkv",
            "[A] Moonlit Road 2nd Season - 03 [1080p].mkv",
            "[A] Moonlit Road (01-03) [1080p]",
            "[A] Sunlit Hills - 03 [1080p].mkv",
            "[A] Moonlit Road - S01E03 [English Dub] [1080p].mkv",
            "[A] Moonlit Road - 03.mkv",
        ] {
            assert_eq!(best(&w, &[release(title, 900)]), None, "{title}");
        }
        assert!(best(&w, &[release("Moonlit.Road.S01E03.1080p.WEB-DL.H.264-VARYG", 900)]).is_some());
    }

    #[test]
    fn keeps_to_the_season() {
        let w = wish("Moonlit Road 2nd Season", 3, "[B] Moonlit Road S2 - 02 [1080p].mkv");
        let all = [release("[A] Moonlit Road - 03 [1080p].mkv", 900), release("[A] Moonlit Road S02E03 [1080p].mkv", 9)];
        assert_eq!(best(&w, &all).unwrap(), all[1].title);
        // This group leaves out the season, so the same name from others may be the first one.
        let w = wish("Moonlit Road 2nd Season", 3, "[B] Moonlit Road - 02 [1080p].mkv");
        let all = [release("[A] Moonlit Road - 03 [1080p].mkv", 900), release("[B] Moonlit Road - 03 [1080p].mkv", 9)];
        assert_eq!(best(&w, &all).unwrap(), all[1].title);
        assert_eq!(best(&w, &all[..1]), None);
    }

    #[test]
    #[ignore = "needs the network"]
    fn live_finds_the_next_episode() {
        let w = wish("Sousou no Frieren 2nd Season", 7, "[SubsPlease] Sousou no Frieren S2 - 06 (1080p) [ABCD1234].mkv");
        let found = w.search(&Client::new()).unwrap().expect("a release");
        println!("{} with {} seeders", found.title, found.seeders);
        assert_eq!((w.follow.episode(&found), quality(&found.title)), (Some(7), Some(1080)));
    }
}
