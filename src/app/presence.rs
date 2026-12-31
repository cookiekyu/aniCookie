//! What the Discord status says about the video that is playing.

use super::*;
use crate::discord::Activity;
use crate::player::Now;

/// Without news from the player for this long, the video is stuck or gone. While playing there is some every 5 seconds.
const SILENCE: Duration = Duration::from_secs(20);
/// After the end of a video the next one usually follows, so the status stays until then.
const NEXT: Duration = Duration::from_secs(8);

pub(super) struct Watching {
    progress: Progress,
    title: String,
    line: String,
    cover: String,
    at: Instant,
    /// When the video was where `progress` says it was.
    time: Option<(f64, f64)>,
}

impl Watching {
    fn is_over(&self) -> bool {
        let quiet = self.at.elapsed();
        match self.progress.now {
            Now::Playing => quiet > SILENCE,
            Now::Paused => false,
            Now::Closed => !self.progress.ended || quiet > NEXT,
        }
    }
}

impl App {
    pub(super) fn now_watching(&mut self, p: &Progress) {
        // With two players open, the first one is shown until it is paused or closed.
        let other = |w: &Watching| w.progress.path != p.path && w.progress.now == Now::Playing && !w.is_over();
        if self.watching.as_ref().is_some_and(other) {
            return;
        }
        let (title, line, cover) = self.describe(&p.path);
        let time = Activity::time(p.position, p.duration).filter(|_| p.now != Now::Paused);
        self.watching = Some(Watching { progress: p.clone(), title, line, cover, at: Instant::now(), time });
    }

    /// Whether mpv has this video open, as far as is known.
    pub(super) fn in_player(&self, path: &Path) -> bool {
        self.watching.as_ref().is_some_and(|w| w.progress.path == path && w.progress.now != Now::Closed && !w.is_over())
    }

    /// The show, the episode and the cover. Never the name of the file or torrent.
    fn describe(&self, path: &Path) -> (String, String, String) {
        let guess = self.library.get(path).map(titles::guess).unwrap_or_default();
        let show = guess.key().filter(|_| self.settings.anilist).and_then(|k| self.shows.get(&k));
        let title = show.map(|s| s.title().to_owned()).or_else(|| guess.titles.first().cloned());
        let line = match guess.episode {
            _ if show.is_some_and(Show::is_film) => "Film".into(),
            Some(n) => format!("Episode {n}"),
            None => "Video".into(),
        };
        (title.unwrap_or_else(|| "A video".into()), line, show.map(|s| s.poster.clone()).unwrap_or_default())
    }

    pub(super) fn update_presence(&mut self) {
        if self.watching.as_ref().is_some_and(Watching::is_over) {
            self.watching = None;
        }
        let activity = self.watching.as_ref().filter(|_| self.settings.discord).map(|w| Activity {
            title: w.title.clone(),
            line: if w.progress.now == Now::Paused { format!("{}, paused", w.line) } else { w.line.clone() },
            time: w.time,
            cover: w.cover.clone(),
        });
        self.discord.show(activity);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discord::tests::{pipe_name, stand_in};
    use serde_json::Value;

    #[test]
    fn follows_the_player() {
        let tmp = tempfile::tempdir().unwrap();
        let settings = Settings { download_dir: tmp.path().join("files"), port_forwarding: false, port: 26893, ..Default::default() };
        settings.save(&tmp.path().join("settings.json")).unwrap();
        let mut app = App::new(&egui::Context::default(), tmp.path()).unwrap();
        let pipe = pipe_name("app");
        let seen = stand_in(&pipe, 1000);
        app.discord = Discord::at("42", &pipe);
        let mut show = Show::default();
        (show.id, show.romaji, show.poster) = (7, "Sousou no Frieren".into(), "https://img.example/7.jpg".into());
        let path = |name: &str| tmp.path().join(name);
        let (one, two, other) = (path("[Group] Frieren - 01 [1080p].mkv"), path("[Group] Frieren - 02 [1080p].mkv"), path("Unknown Thing - 03.mkv"));
        app.library.add([&one, &two, &other].map(|p| Finished { path: p.clone(), group: "[Group] Torrent".into(), size: 1 }).to_vec());
        let key = titles::guess(app.library.get(&one).unwrap()).key().unwrap();
        app.shows.set(&[key], Some(show), false).unwrap();

        let play = |app: &mut App, path: &Path, position, ended, now| {
            app.now_watching(&Progress { path: path.into(), position, duration: 1440.0, ended, now });
            app.update_presence();
        };
        // It is repeated now and then, so wait for one that is right.
        let wait = |what: &str, right: &dyn Fn(&Value) -> bool| {
            let end = Instant::now() + Duration::from_secs(10);
            while Instant::now() < end {
                if seen.recv_timeout(Duration::from_secs(10)).is_ok_and(|a| right(&a)) {
                    return;
                }
            }
            panic!("never came: {what}");
        };
        play(&mut app, &one, 60.0, false, Now::Playing);
        std::thread::sleep(Duration::from_millis(300));
        assert!(seen.try_recv().is_err(), "off unless you turn it on");
        app.settings.discord = true;
        app.update_presence();
        wait("episode 1", &|a| {
            let time = &a["timestamps"];
            assert!(!a.to_string().contains("Group") && !a.to_string().contains("mkv"), "{a}");
            a["details"] == "Sousou no Frieren"
                && a["state"] == "Episode 1"
                && a["assets"]["large_image"] == "https://img.example/7.jpg"
                && time["end"].as_i64().unwrap() - time["start"].as_i64().unwrap() == 1_440_000
        });
        play(&mut app, &other, 5.0, false, Now::Playing);
        assert_eq!(app.watching.as_ref().unwrap().line, "Episode 1", "a second player does not take over");
        play(&mut app, &one, 70.0, false, Now::Paused);
        wait("paused", &|a| a["state"] == "Episode 1, paused" && a["timestamps"].is_null());
        play(&mut app, &one, 1440.0, true, Now::Closed);
        assert!(app.watching.is_some(), "waits for the next episode");
        play(&mut app, &two, 5.0, false, Now::Playing);
        wait("episode 2", &|a| a["state"] == "Episode 2");
        play(&mut app, &two, 80.0, false, Now::Closed);
        wait("closed", &|a| a.is_null());

        play(&mut app, &other, 5.0, false, Now::Playing);
        wait("no match", &|a| a["details"] == "Unknown Thing" && a["state"] == "Episode 3" && a["assets"].is_null());
        app.settings.discord = false;
        app.update_presence();
        wait("turned off", &|a| a.is_null());
    }
}
