//! Proper names and posters from anilist.co, remembered on disk so each show is asked for once.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::account::{Step, step};
use crate::titles::{Guess, normal, split_season};

const API: &str = "https://graphql.anilist.co";
const IMAGES: &str = "https://s4.anilist.co/";
/// AniList allows 30 requests a minute.
const MIN_GAP: Duration = Duration::from_millis(2100);
const GOOD_ENOUGH: f64 = 0.7;
/// New shows are sometimes added late, so look again after a while.
const RETRY_MISSING: u64 = 3 * 24 * 60 * 60;

/// Facts about a show that is still running change, so ask again after a while.
const STALE: u64 = 7 * 24 * 60 * 60;

pub(crate) const FIELDS: &str = "id idMal title{romaji english native} synonyms format status description(asHtml:false) episodes season \
    seasonYear averageScore genres popularity siteUrl bannerImage coverImage{large color} \
    nextAiringEpisode{episode airingAt}";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Show {
    pub id: i64,
    /// Its number on MyAnimeList: 0 if it has none, `None` for shows saved before this was kept.
    pub mal: Option<i64>,
    pub romaji: String,
    pub english: Option<String>,
    pub format: String,
    pub episodes: Option<u32>,
    pub year: Option<u32>,
    pub season: String,
    pub status: String,
    pub score: Option<u32>,
    pub genres: Vec<String>,
    pub description: String,
    pub page: String,
    pub poster: String,
    pub banner: String,
    /// The main colour of the cover, such as `#e4a15d`.
    pub color: String,
    /// The next episode, and when it airs in seconds since 1970. Not saved, because it is soon out of date.
    #[serde(skip)]
    pub next: Option<(u32, u64)>,
    /// Seconds since 1970; 0 for shows saved before these details were kept.
    updated: u64,
    /// Every name it goes by; only needed for matching.
    #[serde(skip)]
    names: Vec<String>,
    #[serde(skip)]
    popularity: u32,
}

impl Show {
    pub fn title(&self) -> &str {
        self.english.as_deref().unwrap_or(&self.romaji)
    }

    pub fn is_film(&self) -> bool {
        self.format == "MOVIE"
    }

    fn kind(&self) -> &str {
        match self.format.as_str() {
            "MOVIE" => "Film",
            "SPECIAL" => "Special",
            "TV_SHORT" => "TV short",
            "MUSIC" => "Music",
            f => f,
        }
    }

    /// For example `TV, 2023, 28 episodes`.
    pub fn facts(&self) -> String {
        let mut facts = vec![self.kind().to_owned()];
        facts.extend(self.year.map(|y| y.to_string()));
        facts.extend(self.episodes.filter(|e| *e > 1).map(|e| format!("{e} episodes")));
        facts.retain(|f| !f.is_empty());
        facts.join(", ")
    }

    /// Names and values for the show's page.
    pub fn details(&self) -> Vec<(&'static str, String)> {
        let year = self.year.map(|y| y.to_string()).unwrap_or_default();
        let season = match self.season.as_str() {
            "WINTER" => "Winter",
            "SPRING" => "Spring",
            "SUMMER" => "Summer",
            "FALL" => "Fall",
            _ => "",
        };
        let status = match self.status.as_str() {
            "FINISHED" => "Finished",
            "RELEASING" => "Airing",
            "NOT_YET_RELEASED" => "Not yet aired",
            "CANCELLED" => "Cancelled",
            "HIATUS" => "On hiatus",
            _ => "",
        };
        let mut all = vec![
            ("Format", self.kind().to_owned()),
            ("Episodes", self.episodes.filter(|e| *e > 1).map(|e| e.to_string()).unwrap_or_default()),
            ("Status", status.to_owned()),
            ("Season", format!("{season} {year}").trim().to_owned()),
            ("Average score", self.score.map(|s| format!("{s}%")).unwrap_or_default()),
            ("Genres", self.genres.join(", ")),
        ];
        all.retain(|(_, value)| !value.is_empty());
        all
    }

    fn is_outdated(&self) -> bool {
        self.updated == 0 || self.mal.is_none() || (self.status != "FINISHED" && now() > self.updated + STALE)
    }

    pub(crate) fn from_json(v: &Value) -> Option<Self> {
        let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        let number = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
        let title = &v["title"];
        let mut names: Vec<String> =
            ["romaji", "english", "native"].iter().filter_map(|k| text(&title[*k])).collect();
        names.extend(v["synonyms"].as_array().into_iter().flatten().filter_map(text));
        Some(Self {
            id: v["id"].as_i64()?,
            mal: Some(v["idMal"].as_i64().unwrap_or(0)),
            romaji: text(&title["romaji"]).or_else(|| names.first().cloned())?,
            english: text(&title["english"]),
            format: text(&v["format"]).unwrap_or_default(),
            episodes: number(&v["episodes"]),
            year: number(&v["seasonYear"]),
            page: text(&v["siteUrl"]).filter(|u| u.starts_with("https://anilist.co/")).unwrap_or_default(),
            season: text(&v["season"]).unwrap_or_default(),
            status: text(&v["status"]).unwrap_or_default(),
            score: number(&v["averageScore"]),
            genres: v["genres"].as_array().into_iter().flatten().filter_map(text).collect(),
            description: text(&v["description"]).map(|d| plain(&d)).unwrap_or_default(),
            poster: text(&v["coverImage"]["large"]).unwrap_or_default(),
            banner: text(&v["bannerImage"]).unwrap_or_default(),
            color: text(&v["coverImage"]["color"]).unwrap_or_default(),
            next: number(&v["nextAiringEpisode"]["episode"]).zip(v["nextAiringEpisode"]["airingAt"].as_u64()),
            updated: now(),
            names,
            popularity: number(&v["popularity"]).unwrap_or(0),
        })
    }
}

/// Descriptions contain a little HTML.
fn plain(html: &str) -> String {
    static BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*<br\s*/?>\s*").unwrap());
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"</?[A-Za-z][^>]*>").unwrap());
    static GAP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").unwrap());
    let text = BREAK.replace_all(html, "\n");
    let mut text = TAG.replace_all(&text, "").into_owned();
    for (code, sign) in [("&quot;", "\""), ("&#039;", "'"), ("&lt;", "<"), ("&gt;", ">"), ("&nbsp;", " "), ("&amp;", "&")] {
        text = text.replace(code, sign);
    }
    GAP.replace_all(text.trim(), "\n\n").into_owned()
}

/// `names` are the show's names and those of its other seasons, without season numbers.
fn score(show: &Show, names: &[String], guess: &Guess) -> f64 {
    let season = show.names.iter().find_map(|n| split_season(n).1).unwrap_or(1);
    let mut best: f64 = 0.0;
    for title in &guess.titles {
        let title = normal(title);
        for name in names {
            best = best.max(similarity(&title, name));
        }
    }
    if season != guess.season.unwrap_or(1) {
        best -= 0.15;
    }
    if let (Some(a), Some(b)) = (guess.year, show.year) {
        best += if a == b { 0.05 } else { -0.1 };
    }
    if let Some(episode) = guess.episode {
        if show.is_film() || matches!(show.format.as_str(), "MUSIC" | "SPECIAL") {
            best -= 0.05;
        }
        if show.episodes.is_some_and(|n| episode > n) {
            best -= 0.03;
        }
    }
    best
}

/// Share of letter pairs two names have in common, from 0 to 1.
pub fn similarity(a: &str, b: &str) -> f64 {
    if a == b {
        return if a.is_empty() { 0.0 } else { 1.0 };
    }
    let pairs = |s: &str| s.chars().zip(s.chars().skip(1)).collect::<Vec<_>>();
    let (x, mut y) = (pairs(a), pairs(b));
    let total = x.len() + y.len();
    if total == 0 {
        return 0.0;
    }
    let mut shared = 0;
    for p in x {
        if let Some(i) = y.iter().position(|q| *q == p) {
            y.swap_remove(i);
            shared += 1;
        }
    }
    2.0 * f64::from(shared) / total as f64
}

fn best_match(shows: Vec<Show>, guess: &Guess) -> Option<(f64, Show)> {
    let mut best: Option<(f64, Show)> = None;
    // New seasons often lack an English name at first, so seasons share theirs.
    let base = |name: &str| normal(&split_season(name).0);
    let mut names: HashMap<String, Vec<String>> = HashMap::new();
    for show in &shows {
        names.entry(base(&show.romaji)).or_default().extend(show.names.iter().map(|n| base(n)));
    }
    for show in shows {
        let s = score(&show, &names[&base(&show.romaji)], guess);
        // Commercials and crossovers list the original's name as an alias, so popularity decides.
        let better = |(b, old): &(f64, Show)| s > b + 0.001 || (s > b - 0.001 && show.popularity > old.popularity);
        if s >= GOOD_ENOUGH && best.as_ref().is_none_or(better) {
            best = Some((s, show));
        }
    }
    best
}

/// AniList did not accept the sign-in code.
#[derive(Debug)]
pub struct SignedOut;

impl std::fmt::Display for SignedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("AniList needs you to sign in again")
    }
}

impl std::error::Error for SignedOut {}

/// What finishing an episode did to your list.
#[derive(Debug, PartialEq)]
pub enum Update {
    Unchanged,
    NoSuchEpisode,
    Progress { episode: u32, of: Option<u32> },
    Completed,
}

pub struct Client {
    api: String,
    agent: ureq::Agent,
    last: Mutex<Option<Instant>>,
}

impl Client {
    pub fn new() -> Self {
        Self::at(API)
    }

    /// Tests use a stand-in for AniList.
    pub(crate) fn at(api: &str) -> Self {
        let config = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).build();
        Self { api: api.into(), agent: config.into(), last: Mutex::new(None) }
    }

    /// Whose code this is.
    pub fn account_name(&self, token: &str) -> Result<String> {
        let answer = self.send_as(Some(token), "{Viewer{name}}", json!({}))?;
        let answer: Value = serde_json::from_str(&answer).context("AniList sent an unreadable answer")?;
        Ok(answer["data"]["Viewer"]["name"].as_str().context("AniList sent an unexpected answer")?.to_owned())
    }

    /// Brings your list up to date after you finished an episode of a show.
    pub fn watched(&self, token: &str, show: i64, episode: Option<u32>) -> Result<Update> {
        let query = "query($id:Int){Media(id:$id){episodes format nextAiringEpisode{episode} \
            mediaListEntry{status progress repeat startedAt{year} completedAt{year}}}}";
        let answer: Value = serde_json::from_str(&self.send_as(Some(token), query, json!({ "id": show }))?)?;
        let media = answer["data"]["Media"].as_object().map(|_| &answer["data"]["Media"]);
        let media = media.context("AniList sent an unexpected answer")?;
        let (arguments, progress, completed) = match step(media, episode) {
            Step::Nothing => return Ok(Update::Unchanged),
            Step::NoSuchEpisode => return Ok(Update::NoSuchEpisode),
            Step::Change { arguments, progress, completed } => (arguments, progress, completed),
        };
        let change = format!("mutation($id:Int){{SaveMediaListEntry(mediaId:$id,{arguments}){{progress}}}}");
        let answer: Value = serde_json::from_str(&self.send_as(Some(token), &change, json!({ "id": show }))?)?;
        if answer["data"]["SaveMediaListEntry"]["progress"].as_u64() != Some(progress.into()) {
            bail!("AniList did not save the change");
        }
        if completed {
            return Ok(Update::Completed);
        }
        Ok(Update::Progress { episode: progress, of: media["episodes"].as_u64().and_then(|n| n.try_into().ok()) })
    }

    pub fn search(&self, text: &str) -> Result<Vec<Show>> {
        let query = format!("query($s:String){{Page(perPage:12){{media(search:$s,type:ANIME,isAdult:false){{{FIELDS}}}}}}}");
        self.ask(&query, json!({ "s": text }))
    }

    /// Fresh facts about shows found earlier, 50 at most.
    pub fn by_id(&self, ids: &[i64]) -> Result<Vec<Show>> {
        let query = format!("query($ids:[Int]){{Page(perPage:50){{media(id_in:$ids,type:ANIME){{{FIELDS}}}}}}}");
        self.ask(&query, json!({ "ids": ids }))
    }

    /// Shows that match `search`, or those that are on now if it is empty: 50 at a time from page 1, and whether there are more.
    pub fn list(&self, search: &str, page: u32) -> Result<(Vec<Show>, bool)> {
        let (variable, which) = if search.is_empty() {
            // Without the formats it would list commercials and music videos too.
            ("", "status:RELEASING,format_in:[TV,TV_SHORT,ONA],sort:POPULARITY_DESC")
        } else {
            (",$s:String", "search:$s,sort:[SEARCH_MATCH,POPULARITY_DESC]")
        };
        let query = format!(
            "query($page:Int{variable}){{Page(page:$page,perPage:50){{pageInfo{{hasNextPage}} \
             media({which},type:ANIME,isAdult:false){{{FIELDS}}}}}}}"
        );
        let mut variables = json!({ "page": page });
        if !search.is_empty() {
            variables["s"] = search.into();
        }
        let text = self.send(&query, variables)?;
        let answer: Value = serde_json::from_str(&text).context("AniList sent an unreadable answer")?;
        let more = answer["data"]["Page"]["pageInfo"]["hasNextPage"].as_bool().unwrap_or(false);
        Ok((parse_answer(&text)?, more))
    }

    fn ask(&self, query: &str, variables: Value) -> Result<Vec<Show>> {
        parse_answer(&self.send(query, variables)?)
    }

    fn send(&self, query: &str, variables: Value) -> Result<String> {
        self.send_as(None, query, variables)
    }

    pub(crate) fn send_as(&self, token: Option<&str>, query: &str, variables: Value) -> Result<String> {
        {
            let mut last = self.last.lock().unwrap();
            if let Some(wait) = last.and_then(|t| MIN_GAP.checked_sub(t.elapsed())) {
                std::thread::sleep(wait);
            }
            *last = Some(Instant::now());
        }
        let body = json!({ "query": query, "variables": variables }).to_string();
        let mut request = self.agent.post(&self.api).header("Content-Type", "application/json").header("Accept", "application/json");
        if let Some(token) = token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        // The text of an error tells a bad sign-in from other mistakes.
        let request = request.config().http_status_as_error(false).build();
        let mut response = request.send(body).context("Could not reach AniList")?;
        match response.status().as_u16() {
            200..=299 => {}
            429 => bail!("AniList is limiting requests"),
            401 if token.is_some() => return Err(SignedOut.into()),
            code => {
                let text = response.body_mut().read_to_string().unwrap_or_default();
                if code == 400 && token.is_some() && text.contains("Invalid token") {
                    return Err(SignedOut.into());
                }
                bail!("AniList answered with error {code}");
            }
        }
        Ok(response.body_mut().read_to_string()?)
    }

    pub fn find(&self, guess: &Guess) -> Result<Option<Show>> {
        let mut best: Option<(f64, Show)> = None;
        for title in guess.titles.iter().take(3) {
            if let Some(found) = best_match(self.search(title)?, guess)
                && best.as_ref().is_none_or(|(b, _)| found.0 > *b)
            {
                best = Some(found);
            }
            if best.as_ref().is_some_and(|(s, _)| *s >= 0.9) {
                break;
            }
        }
        Ok(best.map(|(_, show)| show))
    }

    /// Reads a picture from `file`, downloading it the first time.
    pub fn picture(&self, url: &str, file: &Path) -> Result<eframe::egui::ColorImage> {
        if let Ok(image) = std::fs::read(file).map_err(Into::into).and_then(|data| decode(&data)) {
            return Ok(image);
        }
        if !url.starts_with(IMAGES) {
            bail!("Unexpected picture address");
        }
        let mut data = Vec::new();
        let mut response = self.agent.get(url).call().context("Could not get the picture")?;
        response.body_mut().as_reader().take(8 * 1024 * 1024).read_to_end(&mut data)?;
        let image = decode(&data)?;
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(file, &data)?;
        Ok(image)
    }
}

fn parse_answer(text: &str) -> Result<Vec<Show>> {
    let answer: Value = serde_json::from_str(text).context("AniList sent an unreadable answer")?;
    let list = answer["data"]["Page"]["media"].as_array().context("AniList sent an unexpected answer")?;
    Ok(list.iter().filter_map(Show::from_json).collect())
}

fn decode(data: &[u8]) -> Result<eframe::egui::ColorImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4000);
    limits.max_image_height = Some(4000);
    reader.limits(limits);
    let image = reader.decode()?.to_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Ok(eframe::egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()))
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Answer {
    /// `None`: AniList does not have it, or you chose to see file names.
    show: Option<i64>,
    /// Picked by hand, so never looked up again.
    chosen: bool,
    /// Seconds since 1970.
    asked: u64,
}

/// What each name in the library turned out to be.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Shows {
    answers: HashMap<String, Answer>,
    shows: HashMap<i64, Show>,
    #[serde(skip)]
    file: PathBuf,
}

impl Shows {
    /// A missing or damaged file only means asking AniList again.
    pub fn load(file: PathBuf) -> Self {
        let saved = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok());
        Self { file, ..saved.unwrap_or_default() }
    }

    fn save(&self) -> Result<()> {
        let tmp = self.file.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)
            .and_then(|()| std::fs::rename(&tmp, &self.file))
            .context("Could not save the show names")
    }

    pub fn get(&self, key: &str) -> Option<&Show> {
        self.shows.get(&self.answers.get(key)?.show?)
    }

    /// Like `get`, but only if you chose the show or its season fits. A season AniList does not
    /// list leads to the first one, which is fine for a poster but not for changing your list.
    pub fn get_sure(&self, key: &str) -> Option<&Show> {
        let show = self.get(key)?;
        let season = key.split('|').nth(1)?.parse().ok();
        let names = std::iter::once(show.romaji.as_str()).chain(show.english.as_deref());
        let listed = names.filter_map(|n| split_season(n).1).next().or(Some(1));
        (self.answers[key].chosen || season == listed).then_some(show)
    }

    /// Shows whose facts are missing or old.
    pub fn outdated(&self) -> Vec<i64> {
        let mut ids: Vec<i64> = self.shows.values().filter(|s| s.is_outdated()).map(|s| s.id).collect();
        ids.sort_unstable();
        ids.truncate(50);
        ids
    }

    pub fn refresh(&mut self, asked: &[i64], fresh: Vec<Show>) -> Result<()> {
        // Those AniList left out keep their old facts, without being asked for again right away.
        for show in asked.iter().filter_map(|id| self.shows.get(id).cloned()).collect::<Vec<_>>() {
            self.shows.insert(show.id, Show { updated: now(), mal: show.mal.or(Some(0)), ..show });
        }
        self.shows.extend(fresh.into_iter().filter(|s| asked.contains(&s.id)).map(|s| (s.id, s)));
        self.save()
    }

    pub fn needs_lookup(&self, key: &str) -> bool {
        self.answers.get(key).is_none_or(|a| {
            !a.chosen && a.show.is_none_or(|id| !self.shows.contains_key(&id)) && now() > a.asked + RETRY_MISSING
        })
    }

    pub fn set(&mut self, keys: &[String], show: Option<Show>, chosen: bool) -> Result<()> {
        for key in keys {
            if !chosen && self.answers.get(key).is_some_and(|a| a.chosen) {
                continue; // picked by hand while the lookup was running
            }
            let answer = Answer { show: show.as_ref().map(|s| s.id), chosen, asked: now() };
            self.answers.insert(key.clone(), answer);
        }
        if let Some(show) = show {
            self.shows.insert(show.id, show);
        }
        self.save()
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::titles::parse;

    const ANSWER: &str = r#"{"data":{"Page":{"media":[
        {"id":1,"title":{"romaji":"Sousou no Frieren","english":"Frieren: Beyond Journey’s End","native":"葬送のフリーレン"},"synonyms":[],"format":"TV","episodes":28,"seasonYear":2023,"siteUrl":"https://anilist.co/anime/1","coverImage":{"large":"https://s4.anilist.co/a.jpg"},"nextAiringEpisode":{"episode":5,"airingAt":1800000000}},
        {"id":2,"title":{"romaji":"Sousou no Frieren 2nd Season","english":null,"native":null},"synonyms":[],"format":"TV","episodes":10,"seasonYear":2026,"siteUrl":"javascript:x","coverImage":{"large":null}}]}}}"#;

    #[test]
    fn picks_the_right_season_or_nothing() {
        let id = |name: &str| best_match(parse_answer(ANSWER).unwrap(), &parse(name)).map(|(_, s)| s.id);
        assert_eq!(id("[A] Sousou no Frieren - 05 [1080p].mkv"), Some(1));
        assert_eq!(id("Frieren.Beyond.Journeys.End.S02E03.1080p.mkv"), Some(2));
        assert_eq!(id("[A] Sousou no Frieren S9 - 05.mkv"), Some(1), "an unknown season still finds the show");
        assert_eq!(id("[A] Something Else Entirely - 05.mkv"), None);
        let shows = parse_answer(ANSWER).unwrap();
        assert_eq!(shows[0].title(), "Frieren: Beyond Journey’s End");
        assert_eq!(shows[0].facts(), "TV, 2023, 28 episodes");
        assert_eq!((shows[0].next, shows[1].next), (Some((5, 1_800_000_000)), None));
        assert!(shows[1].page.is_empty(), "only links to AniList are kept");
        assert!(parse_answer(r#"{"errors":[]}"#).is_err());
    }

    #[test]
    fn remembers_answers_and_choices() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("shows.json");
        let show = parse_answer(ANSWER).unwrap().remove(0);
        let (a, b) = (vec!["a".to_owned()], vec!["b".to_owned()]);
        let mut shows = Shows::load(file.clone());
        assert!(shows.needs_lookup("a"));
        shows.set(&a, Some(show.clone()), false).unwrap();
        shows.set(&b, None, true).unwrap();
        shows.set(&b, Some(show), false).unwrap();
        let shows = Shows::load(file);
        assert_eq!(shows.get("a").unwrap().id, 1);
        assert!(!shows.needs_lookup("a") && !shows.needs_lookup("b") && shows.get("b").is_none());
    }

    #[test]
    fn old_answers_get_the_new_facts() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("shows.json");
        std::fs::write(&file, r#"{"answers":{"a":{"show":1,"chosen":true,"asked":5}},"shows":{"1":{"id":1,"romaji":"Old"},"7":{"id":7,"romaji":"Gone"}}}"#).unwrap();
        let mut shows = Shows::load(file);
        assert_eq!(shows.outdated(), [1, 7]);
        shows.refresh(&[1, 7], parse_answer(ANSWER).unwrap()).unwrap();
        assert_eq!(shows.get("a").unwrap().episodes, Some(28));
        assert_eq!(shows.shows[&7].romaji, "Gone");
        assert!(shows.outdated().is_empty());
        assert_eq!(plain("One &amp; <i>two</i>.<br><br>\n<br>\nThree"), "One & two.\n\nThree");
    }

    /// Uses the real site, with a code it cannot know.
    #[test]
    #[ignore = "needs the network"]
    fn live_refuses_a_made_up_code() {
        let client = Client::new();
        assert!(client.account_name("made-up-code-for-a-test").unwrap_err().is::<SignedOut>());
        assert!(client.watched("made-up-code-for-a-test", 154587, Some(1)).unwrap_err().is::<SignedOut>());
    }

    /// Uses the real site.
    #[test]
    #[ignore = "needs the network"]
    fn live_matches_and_poster() {
        let client = Client::new();
        for (name, romaji) in [
            ("[A] Sousou no Frieren - 05 [1080p].mkv", "Sousou no Frieren"),
            ("[Anime Time] Reincarnated As A Sword - S02E011 [1080p].mkv", "Tensei Shitara Ken deshita 2nd Season"),
            ("[DKB] Tantei wa Mou, Shindeiru. - S01E03 [1080p].mkv", "Tantei wa Mou, Shindeiru."),
            ("Mob.Psycho.100.S02E05.1080p.BluRay.mkv", "Mob Psycho 100 II"),
            ("Kimi no Na wa. (2016) [BD 1080p].mkv", "Kimi no Na wa."),
            ("[绿茶字幕组] 青之箱 / Ao no Hako [09][WebRip][1080p].mp4", "Ao no Hako"),
        ] {
            let found = client.find(&parse(name)).unwrap();
            assert_eq!(found.map(|s| s.romaji.to_lowercase()), Some(romaji.to_lowercase()), "{name}");
        }
        let nothing = client.find(&parse("My Holiday Video In Norway 2019.mp4")).unwrap();
        assert!(nothing.is_none(), "{nothing:?}");
        let dir = tempfile::tempdir().unwrap();
        let show = client.search("Sousou no Frieren").unwrap().remove(0);
        let file = dir.path().join("posters").join("1");
        assert!(client.picture(&show.poster, &file).unwrap().resolution()[0] > 100);
        assert!(file.exists());
        assert!(client.picture(&show.banner, &dir.path().join("2")).unwrap().resolution()[0] > 1000);
        let again = client.by_id(&[show.id]).unwrap().remove(0);
        assert_eq!(again.romaji, show.romaji);
        assert!(!again.description.is_empty() && !again.genres.is_empty() && again.score.is_some());
    }
}
