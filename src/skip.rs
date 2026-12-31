//! Where the opening and ending songs are: from the video's chapters, or else from aniskip.com.

use std::io::Read;
use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use regex::Regex;
use serde_json::Value;

const API: &str = "https://api.aniskip.com/v2/skip-times";
/// How long a song can be, in seconds. A chapter outside this is something else.
const LENGTH: std::ops::RangeInclusive<f64> = 20.0..=240.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Song {
    Opening,
    Ending,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub song: Song,
    pub start: f64,
    pub end: f64,
}

impl Part {
    fn new(song: Song, start: f64, end: f64) -> Option<Self> {
        (start >= 0.0 && LENGTH.contains(&(end - start))).then_some(Self { song, start, end })
    }
}

/// Reads mpv's list of chapters.
pub fn from_chapters(list: &Value, duration: f64) -> Vec<Part> {
    static OPENING: LazyLock<Regex> = LazyLock::new(|| name(r"nc\s?op|op|opening|オープニング"));
    static ENDING: LazyLock<Regex> = LazyLock::new(|| name(r"nc\s?ed|ed|ending|end\scredits|credits|outro|エンディング"));
    static INTRO: LazyLock<Regex> = LazyLock::new(|| name("intro"));
    let chapters: Vec<(&str, f64)> =
        list.as_array().into_iter().flatten().filter_map(|c| Some((c["title"].as_str()?.trim(), c["time"].as_f64()?))).collect();
    let find = |song, names: &Regex| -> Vec<Part> {
        let end = |i: usize| chapters.get(i + 1).map_or(duration, |c| c.1);
        chapters.iter().enumerate().filter(|(_, c)| names.is_match(c.0)).filter_map(|(i, c)| Part::new(song, c.1, end(i))).collect()
    };
    let mut parts = find(Song::Opening, &OPENING);
    if !chapters.iter().any(|c| OPENING.is_match(c.0)) {
        // Next to an opening, this is the scene before it.
        parts = find(Song::Opening, &INTRO);
    }
    parts.extend(find(Song::Ending, &ENDING));
    parts
}

/// One of `names`, perhaps with a number and the name of the song.
fn name(names: &str) -> Regex {
    Regex::new(&format!(r"(?i)^(?:{names})\s?\d*(?:\s(?:song|theme|credits))?(?:\s*[-–:(\[「“\x22].*)?$")).unwrap()
}

/// Asks AniSkip about an episode, by the show's number on MyAnimeList.
/// The length finds the times for the same cut of the episode.
pub fn look_up(show: i64, episode: u32, duration: f64) -> Result<Vec<Part>> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).build().into();
    let mut answer = match agent.get(format!("{API}/{show}/{episode}?types[]=op&types[]=ed&episodeLength={duration:.3}")).call() {
        Ok(answer) => answer,
        Err(ureq::Error::StatusCode(404)) => return Ok(Vec::new()), // nobody added it yet
        Err(ureq::Error::StatusCode(code)) => bail!("AniSkip answered with error {code}"),
        Err(e) => return Err(e).context("Could not reach AniSkip"),
    };
    let mut text = Vec::new();
    answer.body_mut().as_reader().take(1 << 20).read_to_end(&mut text)?;
    Ok(read(&serde_json::from_slice(&text).context("AniSkip sent an unreadable answer")?, duration))
}

fn read(answer: &Value, duration: f64) -> Vec<Part> {
    let parts = answer["results"].as_array().into_iter().flatten().filter_map(|r| {
        // `mixed-op` and `mixed-ed` have the story going on under the song, so they are left out.
        let song = match r["skipType"].as_str()? {
            "op" => Song::Opening,
            "ed" => Song::Ending,
            _ => return None,
        };
        let time = &r["interval"];
        Part::new(song, time["startTime"].as_f64()?, time["endTime"].as_f64()?.min(duration))
    });
    parts.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use Song::*;

    fn chapters(list: &[(&str, f64)]) -> Vec<(Song, f64, f64)> {
        let list: Vec<_> = list.iter().map(|(title, time)| json!({ "title": title, "time": time })).collect();
        from_chapters(&list.into(), 1420.0).into_iter().map(|p| (p.song, p.start, p.end)).collect()
    }

    #[test]
    fn finds_songs_in_chapters() {
        let songs = [(Opening, 60.0, 150.0), (Ending, 1300.0, 1390.0)];
        for (op, ed) in [("OP", "ED"), ("Opening", "Ending"), ("NCOP1", "NCED 2"), ("Opening Theme", "End Credits"), ("OP: \"Song\"", "Ending - Song"), ("opening song", "Credits")] {
            assert_eq!(chapters(&[("Intro", 0.0), (op, 60.0), ("Part A", 150.0), (ed, 1300.0), ("Preview", 1390.0)]), songs, "{op}, {ed}");
        }
        // Without an opening, the intro is one.
        assert_eq!(chapters(&[("Intro", 0.0), ("Episode", 90.0), ("Credits", 1330.0)]), [(Opening, 0.0, 90.0), (Ending, 1330.0, 1420.0)]);
        // The opening is too long to be one, and the intro does not take its place.
        assert_eq!(chapters(&[("Intro", 0.0), ("Opening", 60.0), ("Ending", 1410.0)]), []);
        assert_eq!(chapters(&[("Chapter 1", 0.0), ("Opening Ceremony", 60.0), ("The End", 150.0), ("Operation", 250.0), ("Edward", 350.0)]), []);
        assert!(from_chapters(&Value::Null, 1420.0).is_empty());
    }

    #[test]
    fn reads_the_answer() {
        let part = |kind: &str, start: f64, end: f64| json!({ "interval": { "startTime": start, "endTime": end }, "skipType": kind });
        let answer = json!({ "found": true, "results": [part("op", 43.87, 133.87), part("mixed-op", 5.0, 95.0), part("ed", 1330.5, 1421.2), part("ed", 9.0, 5.0)] });
        let found = [Part { song: Opening, start: 43.87, end: 133.87 }, Part { song: Ending, start: 1330.5, end: 1420.0 }];
        assert_eq!(read(&answer, 1420.0), found);
        assert!(read(&json!({}), 1420.0).is_empty());
    }

    #[test]
    #[ignore = "uses aniskip.com"]
    fn asks_the_real_aniskip() {
        let found = look_up(52991, 1, 1470.0).unwrap();
        assert!(found.iter().any(|p| p.song == Opening) && found.iter().any(|p| p.song == Ending), "{found:?}");
        assert!(look_up(52991, 9999, 1470.0).unwrap().is_empty());
    }
}
