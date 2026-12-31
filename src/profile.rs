//! Your AniList profile: what you watched, what you are watching and your favourites.

use std::collections::HashMap;

use anyhow::{Context, Result};
use serde_json::{Value, json};

use crate::anilist::{Client, FIELDS, Show};

pub const DAY: u64 = 24 * 60 * 60;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    pub id: i64,
    pub name: String,
    pub page: String,
    pub avatar: String,
    pub banner: String,
    /// In seconds since 1970; `None` for very old accounts.
    pub since: Option<u64>,
    pub shows: u64,
    pub episodes: u64,
    pub minutes: u64,
    /// Out of 100; 0 if you rated nothing.
    pub mean: f64,
    /// How many shows have each status, such as `CURRENT`.
    pub statuses: HashMap<String, u64>,
    pub genres: Vec<(String, u64)>,
    /// How much you did on each day, counted from 1970. Days without anything are left out.
    pub activity: HashMap<u64, u64>,
    pub watching: Vec<Watching>,
    /// With your score out of 10, if you gave one.
    pub favourites: Vec<(Show, Option<f64>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Watching {
    pub show: Show,
    pub progress: u32,
}

impl Watching {
    /// The episode to watch now, if there is one and it is out.
    pub fn next(&self, now: u64) -> Option<u32> {
        let next = self.progress + 1;
        let over = self.show.episodes.is_some_and(|all| next > all) || self.show.status == "NOT_YET_RELEASED";
        let early = self.show.next.is_some_and(|(airs, at)| next > airs || (next == airs && at > now));
        (!over && !early).then_some(next)
    }

    /// From 0 to 1; 0 if nobody knows how many episodes there will be.
    pub fn fraction(&self) -> f32 {
        self.show.episodes.map_or(0.0, |all| self.progress as f32 / all.max(1) as f32)
    }
}

impl Profile {
    /// `viewer` and `lists` are what the two questions in `Client::profile` return.
    fn read(viewer: &Value, lists: &Value) -> Option<Self> {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        let each = |v: &Value| v.as_array().cloned().unwrap_or_default();
        let stats = &viewer["statistics"]["anime"];
        let mut watching: Vec<Watching> = Vec::new();
        for entry in each(lists).iter().flat_map(|list| each(&list["entries"])) {
            let Some(show) = Show::from_json(&entry["media"]) else { continue };
            // Your own lists on AniList can hold the same show again.
            if watching.iter().all(|w| w.show.id != show.id) {
                let progress = entry["progress"].as_u64().and_then(|n| n.try_into().ok()).unwrap_or(0);
                watching.push(Watching { show, progress });
            }
        }
        Some(Self {
            id: viewer["id"].as_i64()?,
            name: viewer["name"].as_str()?.to_owned(),
            page: Some(text(&viewer["siteUrl"])).filter(|u| u.starts_with("https://anilist.co/")).unwrap_or_default(),
            avatar: text(&viewer["avatar"]["large"]),
            banner: text(&viewer["bannerImage"]),
            since: viewer["createdAt"].as_u64().filter(|at| *at > 0),
            shows: stats["count"].as_u64()?,
            episodes: stats["episodesWatched"].as_u64()?,
            minutes: stats["minutesWatched"].as_u64()?,
            mean: stats["meanScore"].as_f64().unwrap_or(0.0),
            statuses: each(&stats["statuses"]).iter().filter_map(|s| Some((s["status"].as_str()?.to_owned(), s["count"].as_u64()?))).collect(),
            genres: each(&stats["genres"]).iter().filter_map(|g| Some((g["genre"].as_str()?.to_owned(), g["count"].as_u64()?))).collect(),
            // A day starts at midnight in London, so in summer an hour before it does in UTC.
            activity: each(&viewer["stats"]["activityHistory"])
                .iter()
                .filter_map(|d| Some(((d["date"].as_u64()? + DAY / 2) / DAY, d["amount"].as_u64()?)))
                .collect(),
            watching,
            favourites: each(&viewer["favourites"]["anime"]["nodes"])
                .iter()
                .filter_map(|v| Some((Show::from_json(v)?, v["mediaListEntry"]["score"].as_f64().filter(|s| *s > 0.0))))
                .collect(),
        })
    }
}

impl Client {
    /// The profile of whoever the code belongs to.
    pub fn profile(&self, token: &str) -> Result<Profile> {
        let ask = |query: &str, variables: Value| -> Result<Value> {
            serde_json::from_str(&self.send_as(Some(token), query, variables)?).context("AniList sent an unreadable answer")
        };
        let query = format!(
            "{{Viewer{{id name siteUrl createdAt bannerImage avatar{{large}} \
             statistics{{anime{{count episodesWatched minutesWatched meanScore statuses{{status count}} \
             genres(limit:5,sort:COUNT_DESC){{genre count}}}}}} stats{{activityHistory{{date amount}}}} \
             favourites{{anime(perPage:10){{nodes{{{FIELDS} mediaListEntry{{score(format:POINT_10_DECIMAL)}}}}}}}}}}}}"
        );
        let answer = ask(&query, json!({}))?;
        let viewer = &answer["data"]["Viewer"];
        let query = format!(
            "query($id:Int){{MediaListCollection(userId:$id,type:ANIME,status_in:[CURRENT,REPEATING],sort:UPDATED_TIME_DESC)\
             {{lists{{entries{{progress media{{{FIELDS}}}}}}}}}}}"
        );
        let id = viewer["id"].as_i64().context("AniList sent an unexpected answer")?;
        let answer = ask(&query, json!({ "id": id }))?;
        let lists = &answer["data"]["MediaListCollection"]["lists"];
        anyhow::ensure!(lists.is_array(), "AniList sent an unexpected answer");
        Profile::read(viewer, lists).context("AniList sent an unexpected answer")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(id: i64, episodes: Value, next: Value) -> Value {
        json!({ "id": id, "title": { "romaji": format!("Show {id}") }, "episodes": episodes, "nextAiringEpisode": next })
    }

    #[test]
    fn reads_a_profile() {
        let viewer = json!({
            "id": 5, "name": "Tester", "siteUrl": "javascript:x", "createdAt": null, "bannerImage": null, "avatar": null,
            "statistics": { "anime": { "count": 2, "episodesWatched": 30, "minutesWatched": 720, "meanScore": 81.5,
                "statuses": [{ "status": "CURRENT", "count": 2 }], "genres": [{ "genre": "Drama", "count": 2 }] } },
            // Midnight in London, in summer and in winter.
            "stats": { "activityHistory": [{ "date": 1785970800, "amount": 3 }, { "date": 86400, "amount": 1 }] },
            "favourites": { "anime": { "nodes": [show(1, json!(12), json!(null)), show(2, json!(12), json!(null))] } },
        });
        let mut viewer = viewer;
        viewer["favourites"]["anime"]["nodes"][0]["mediaListEntry"] = json!({ "score": 9.5 });
        viewer["favourites"]["anime"]["nodes"][1]["mediaListEntry"] = json!({ "score": 0 });
        let entry = json!({ "progress": 4, "media": show(1, json!(12), json!(null)) });
        let lists = json!([{ "entries": [entry] }, { "entries": [entry] }]);
        let p = Profile::read(&viewer, &lists).unwrap();
        assert_eq!((p.name.as_str(), p.page.as_str(), p.since), ("Tester", "", None));
        assert_eq!((p.statuses["CURRENT"], p.mean), (2, 81.5));
        assert_eq!((p.activity[&20671], p.activity[&1]), (3, 1));
        assert_eq!(p.watching.len(), 1, "in two lists, but shown once");
        assert_eq!(p.favourites.iter().map(|(_, s)| *s).collect::<Vec<_>>(), [Some(9.5), None]);
        assert!(Profile::read(&json!({}), &json!([])).is_none());
    }

    #[test]
    fn knows_the_next_episode() {
        let next = |progress, episodes: Value, airs: Value| {
            Watching { show: Show::from_json(&show(1, episodes, airs)).unwrap(), progress }.next(1000)
        };
        let airs = |episode: u32, at: u64| json!({ "episode": episode, "airingAt": at });
        assert_eq!(next(0, json!(12), json!(null)), Some(1));
        assert_eq!(next(12, json!(12), json!(null)), None, "seen them all");
        assert_eq!(next(3, json!(12), airs(5, 2000)), Some(4));
        assert_eq!(next(4, json!(12), airs(5, 2000)), None, "not out yet");
        assert_eq!(next(4, json!(null), airs(5, 500)), Some(5), "came out since AniList was asked");
    }
}
