//! Plays videos in mpv, listening on its control pipe to learn how far you got.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use eframe::egui::Context as Ctx;
use serde_json::{Value, json};

use crate::skip::{self, Part};
use crate::taste::Taste;

#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    pub path: PathBuf,
    pub position: f64,
    pub duration: f64,
    /// Played to the end.
    pub ended: bool,
    pub now: Now,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Now {
    Playing,
    Paused,
    /// Ended, or the player was closed.
    Closed,
}

pub struct Item {
    pub path: PathBuf,
    /// Play from here instead of from `path`.
    pub url: Option<String>,
    pub start: Option<f64>,
}

pub fn find_mpv() -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let scoop = std::env::var_os("USERPROFILE").map(|h| Path::new(&h).join("scoop/apps/mpv/current"));
    let programs = std::env::var_os("ProgramFiles").map(|p| Path::new(&p).join("mpv"));
    std::env::split_paths(&path).chain(scoop).chain(programs).map(|d| d.join("mpv.exe")).find(|p| p.is_file())
}

/// Starts mpv with `items` as its playlist and returns once it is closed.
pub fn play(mpv: &Path, items: &[Item], extra: &[&str], report: impl FnMut(Progress)) -> Result<()> {
    play_on(&new_pipe(), mpv, items, extra, report)
}

/// Like `play`, and does what is asked through `control` meanwhile.
pub fn play_controlled(mpv: &Path, items: &[Item], extra: &[&str], control: &Control, report: impl FnMut(Progress)) -> Result<()> {
    let pipe = new_pipe();
    let (link, to) = (control.clone(), pipe.clone());
    std::thread::spawn(move || link.run(&to));
    let result = play_on(&pipe, mpv, items, extra, report);
    control.change(|live| live.closed = true);
    result
}

fn new_pipe() -> String {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    format!(r"\\.\pipe\anicookie-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed))
}

fn play_on(pipe: &str, mpv: &Path, items: &[Item], extra: &[&str], mut report: impl FnMut(Progress)) -> Result<()> {
    let mut command = Command::new(mpv);
    // The app keeps the position itself, so mpv's own memory must not override it.
    command.args(["--resume-playback=no", "--force-window=yes"]).arg(format!("--input-ipc-server={pipe}"));
    if items.iter().any(|i| i.url.is_some()) {
        // Show the window while the first data is on its way, and be patient on slow torrents.
        command.args(["--force-window=immediate", "--network-timeout=2000", "--ytdl=no"]).env("no_proxy", "127.0.0.1");
    }
    command.args(extra);
    for item in items {
        // --{ and --} limit the start time to this one file.
        command.arg("--{").arg(format!("--start={}", item.start.unwrap_or(0.0))).arg(format!("--force-media-title={}", item.path.file_name().unwrap_or_default().to_string_lossy()));
        match &item.url {
            Some(url) => command.arg(url),
            None => command.arg(&item.path),
        };
        command.arg("--}");
    }
    let mut child = command.spawn().context("Could not start mpv")?;
    if let Some(connection) = connect(pipe, &mut child)? {
        // Report a stream under the path of its file.
        let resolve = |source: &str| match items.iter().find(|i| i.url.as_deref() == Some(source)) {
            Some(item) => item.path.clone(),
            None => source.replace('/', "\\").into(),
        };
        follow(connection, resolve, &mut report);
    }
    let status = child.wait()?;
    if !status.success() {
        bail!("mpv could not play this video ({status})");
    }
    Ok(())
}

/// `None` when mpv closed, or never opened its pipe; playback still works then.
fn connect(pipe: &str, child: &mut Child) -> Result<Option<File>> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(15) {
        if let Ok(mut file) = OpenOptions::new().read(true).write(true).open(pipe) {
            for (id, property) in ["path", "duration", "time-pos", "pause"].iter().enumerate() {
                if writeln!(file, r#"{{"command":["observe_property",{},"{property}"]}}"#, id + 1).is_err() {
                    return Ok(None);
                }
            }
            return Ok(Some(file));
        }
        if child.try_wait()?.is_some() {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(None)
}

fn follow(connection: impl std::io::Read, resolve: impl Fn(&str) -> PathBuf, report: &mut impl FnMut(Progress)) {
    let mut now: Option<Progress> = None;
    let mut last_report = Instant::now();
    let mut state = Now::Playing;
    let mut reader = BufReader::new(connection);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let Ok(message) = serde_json::from_slice::<Value>(&line) else { continue };
        match message["event"].as_str() {
            Some("property-change") => match (message["name"].as_str(), &message["data"]) {
                (Some("path"), Value::String(path)) => {
                    now = Some(Progress { path: resolve(path), position: 0.0, duration: 0.0, ended: false, now: state });
                }
                (Some("duration"), Value::Number(n)) => {
                    if let Some(p) = &mut now {
                        p.duration = n.as_f64().unwrap_or(0.0);
                    }
                }
                (Some("time-pos"), Value::Number(n)) => {
                    if let Some(p) = &mut now {
                        p.position = n.as_f64().unwrap_or(0.0);
                        // This arrives for every frame.
                        if last_report.elapsed() >= Duration::from_secs(5) {
                            last_report = Instant::now();
                            report(p.clone());
                        }
                    }
                }
                (Some("pause"), Value::Bool(paused)) => {
                    let before = std::mem::replace(&mut state, if *paused { Now::Paused } else { Now::Playing });
                    if let Some(p) = &mut now {
                        p.now = state;
                        // At 0 it may not have got to where it should start yet.
                        if state != before && p.position > 0.0 {
                            last_report = Instant::now();
                            report(p.clone());
                        }
                    }
                }
                _ => {}
            },
            Some("end-file") => {
                if let Some(mut p) = now.take() {
                    p.ended = message["reason"] == "eof";
                    p.now = Now::Closed;
                    if message["reason"] != "error" {
                        report(p);
                    }
                }
            }
            _ => {}
        }
    }
    // mpv closed before saying the file ended.
    if let Some(mut p) = now {
        p.now = Now::Closed;
        report(p);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Audio,
    Subtitles,
}

/// One of the sounds or subtitles that a video comes with.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub kind: Kind,
    pub id: i64,
    /// Such as `eng`, if the file says.
    pub code: Option<String>,
    /// Such as "English", from the code.
    pub language: Option<String>,
    /// Different for each track of its kind.
    pub name: String,
    pub selected: bool,
}

/// Reads mpv's `track-list`.
fn tracks(list: &Value) -> Vec<Track> {
    let mut found: Vec<Track> = Vec::new();
    for t in list.as_array().into_iter().flatten() {
        let kind = match t["type"].as_str() {
            Some("audio") => Kind::Audio,
            Some("sub") => Kind::Subtitles,
            _ => continue,
        };
        let Some(id) = t["id"].as_i64() else { continue };
        let code = t["lang"].as_str().filter(|l| !l.is_empty() && *l != "und").map(str::to_owned);
        let language = code.as_deref().map(language);
        let title = t["title"].as_str().map(str::trim).filter(|t| !t.is_empty());
        let mut name = match (&language, title) {
            (Some(l), Some(t)) if t.to_lowercase().contains(&l.to_lowercase()) => t.to_owned(),
            (Some(l), Some(t)) => format!("{l}: {t}"),
            (Some(l), None) => l.clone(),
            (None, Some(t)) => t.to_owned(),
            (None, None) => format!("Track {id}"),
        };
        if found.iter().any(|f| f.kind == kind && f.name == name) {
            name = format!("{name} ({id})");
        }
        found.push(Track { kind, id, code, language, name, selected: t["selected"] == true });
    }
    found
}

/// The name of a language from its code, such as `jpn` or `pt-BR`.
pub fn language(code: &str) -> String {
    let (main, region) = code.split_once(['-', '_']).unwrap_or((code, ""));
    let name = match main.to_lowercase().as_str() {
        "ja" | "jpn" => "Japanese",
        "en" | "eng" => "English",
        "zh" | "zho" | "chi" => "Chinese",
        "ko" | "kor" => "Korean",
        "es" | "spa" => "Spanish",
        "pt" | "por" => "Portuguese",
        "fr" | "fra" | "fre" => "French",
        "de" | "deu" | "ger" => "German",
        "it" | "ita" => "Italian",
        "ru" | "rus" => "Russian",
        "ar" | "ara" => "Arabic",
        "id" | "ind" => "Indonesian",
        "ms" | "msa" | "may" => "Malay",
        "th" | "tha" => "Thai",
        "vi" | "vie" => "Vietnamese",
        "fil" | "tl" | "tgl" => "Filipino",
        "hi" | "hin" => "Hindi",
        "pl" | "pol" => "Polish",
        "tr" | "tur" => "Turkish",
        "nl" | "nld" | "dut" => "Dutch",
        "uk" | "ukr" => "Ukrainian",
        _ => return code.to_owned(),
    };
    if region.is_empty() { name.to_owned() } else { format!("{name} ({region})") }
}

/// How a video that plays inside the app is going.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Live {
    pub title: String,
    pub path: Option<PathBuf>,
    pub position: f64,
    /// 0 until it is known.
    pub duration: f64,
    pub paused: bool,
    pub volume: f64,
    /// Whether there is a video before this one, and one after it.
    pub before: bool,
    pub more: bool,
    pub tracks: Vec<Track>,
    /// The songs that its chapters tell about.
    pub songs: Vec<Part>,
    /// mpv is gone.
    pub closed: bool,
}

/// Steers mpv from the app, over a connection of its own: one that waits for news cannot send.
#[derive(Clone)]
pub struct Control {
    live: Arc<Mutex<Live>>,
    taste: Arc<Mutex<Taste>>,
    commands: Sender<Value>,
    waiting: Arc<Mutex<Receiver<Value>>>,
    ctx: Ctx,
}

impl Control {
    /// `taste` is what you chose before; each video starts with it.
    pub fn new(ctx: Ctx, taste: Taste) -> Self {
        let (commands, waiting) = channel();
        let live = Live { volume: taste.volume.unwrap_or(100.0), ..Default::default() };
        Self { live: Arc::new(Mutex::new(live)), taste: Arc::new(Mutex::new(taste)), commands, waiting: Arc::new(Mutex::new(waiting)), ctx }
    }

    pub fn live(&self) -> Live {
        self.live.lock().unwrap().clone()
    }

    /// With what you chose since.
    pub fn taste(&self) -> Taste {
        self.taste.lock().unwrap().clone()
    }

    /// A command with its arguments, as a list.
    pub fn send(&self, command: Value) {
        let _ = self.commands.send(command);
    }

    /// Shows the new position at once, instead of the old one until mpv gets there.
    pub fn jump(&self, to: f64) {
        self.live.lock().unwrap().position = to;
        self.send(json!(["seek", to, "absolute+exact"]));
    }

    /// Between 0 and 100, or what it was if that is louder.
    pub fn louder(&self, by: f64) {
        let before = self.live.lock().unwrap().volume;
        self.set_volume((before + by).clamp(0.0, before.max(100.0)));
    }

    pub fn set_volume(&self, to: f64) {
        let to = to.round();
        // Kept here too, so that quick steps add up.
        self.live.lock().unwrap().volume = to;
        self.taste.lock().unwrap().volume = Some(to);
        self.send(json!(["set_property", "volume", to]));
    }

    /// Changes to the track with this id, or to none with 0.
    pub fn choose(&self, kind: Kind, id: i64) {
        let mut live = self.live.lock().unwrap();
        for t in live.tracks.iter_mut().filter(|t| t.kind == kind) {
            t.selected = t.id == id;
        }
        let track = live.tracks.iter().find(|t| t.kind == kind && t.id == id);
        let mut taste = self.taste.lock().unwrap();
        taste.choose(kind, track);
        self.send(select(kind, id));
        if let Some(code) = taste.audio_code().filter(|_| kind == Kind::Audio) {
            self.send(json!(["set_property", "alang", code])); // for the videos after this one
        }
    }

    /// Changes to the next track. After the last subtitles come none.
    pub fn choose_next(&self, kind: Kind) {
        let live = self.live();
        let tracks: Vec<_> = live.tracks.iter().filter(|t| t.kind == kind).collect();
        let next = tracks.iter().position(|t| t.selected).map_or(0, |at| at + 1);
        let to = match tracks.get(next) {
            Some(t) => t.id,
            None if kind == Kind::Subtitles => 0,
            None => tracks.first().map_or(0, |t| t.id),
        };
        if !tracks.is_empty() {
            self.choose(kind, to);
        }
    }

    fn change(&self, change: impl FnOnce(&mut Live)) {
        let mut live = self.live.lock().unwrap();
        let before = live.clone();
        change(&mut live);
        if *live != before {
            drop(live);
            self.ctx.request_repaint();
        }
    }

    fn run(&self, pipe: &str) {
        let waiting = self.waiting.lock().unwrap();
        let mut link = loop {
            if self.live().closed {
                return;
            }
            match OpenOptions::new().read(true).write(true).open(pipe) {
                Ok(file) => break BufReader::new(file),
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        };
        let _ = self.serve(&mut link, &waiting); // it ends when mpv closes
    }

    fn serve(&self, link: &mut BufReader<File>, waiting: &Receiver<Value>) -> Result<()> {
        ask(link, &json!(["disable_event", "all"]))?;
        let mut set_up = Value::Null; // the video that got the tracks you like
        loop {
            match waiting.recv_timeout(Duration::from_millis(100)) {
                Ok(command) => _ = ask(link, &command)?,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
                Err(RecvTimeoutError::Timeout) => {}
            }
            while let Ok(command) = waiting.try_recv() {
                ask(link, &command)?;
            }
            let mut get = |name: &str| ask(link, &json!(["get_property", name]));
            let (title, path) = (get("media-title")?, get("path")?);
            let (position, duration) = (get("time-pos")?, get("duration")?);
            let (paused, volume) = (get("pause")?, get("volume")?);
            let (at, count) = (get("playlist-pos")?, get("playlist-count")?);
            let mut tracks = tracks(&get("track-list")?);
            let songs = skip::from_chapters(&get("chapter-list")?, duration.as_f64().unwrap_or(0.0));
            if path != set_up && position.is_number() && !tracks.is_empty() {
                let taste = self.taste();
                for kind in [Kind::Audio, Kind::Subtitles] {
                    let Some(id) = taste.pick(&tracks, kind) else { continue };
                    ask(link, &select(kind, id))?;
                    tracks.iter_mut().filter(|t| t.kind == kind).for_each(|t| t.selected = t.id == id);
                }
                set_up = path.clone();
            }
            self.change(|live| {
                live.title = title.as_str().unwrap_or_default().to_owned();
                live.path = path.as_str().map(|p| p.replace('/', "\\").into());
                live.position = position.as_f64().unwrap_or(live.position);
                live.duration = duration.as_f64().unwrap_or(0.0);
                live.paused = paused == true;
                live.volume = volume.as_f64().unwrap_or(live.volume);
                live.tracks = tracks;
                live.songs = songs;
                live.before = at.as_i64().is_some_and(|at| at > 0);
                live.more = at.as_i64().zip(count.as_i64()).is_some_and(|(at, count)| at + 1 < count);
            });
        }
    }
}

/// The command for a track, or for none with 0.
fn select(kind: Kind, id: i64) -> Value {
    let property = if kind == Kind::Audio { "aid" } else { "sid" };
    json!(["set_property", property, if id == 0 { json!("no") } else { json!(id) }])
}

/// Sends a command and returns the data of its answer, if any.
fn ask(link: &mut BufReader<File>, command: &Value) -> Result<Value> {
    let mut text = json!({ "command": command }).to_string();
    text.push('\n');
    link.get_mut().write_all(text.as_bytes())?;
    let mut line = Vec::new();
    loop {
        line.clear();
        if link.read_until(b'\n', &mut line)? == 0 {
            bail!("mpv closed");
        }
        // Anything else is news from before it was turned off.
        if let Ok(mut answer) = serde_json::from_slice::<Value>(&line)
            && answer.get("error").is_some()
            && answer.get("event").is_none()
        {
            return Ok(answer["data"].take());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_two_files() {
        let log = r#"{"event":"property-change","id":1,"name":"path","data":"C:/v/a.mkv"}
{"event":"property-change","id":2,"name":"duration","data":100.0}
{"event":"property-change","id":3,"name":"time-pos","data":99.9}
{"event":"end-file","reason":"eof"}
{"event":"property-change","id":3,"name":"time-pos"}
{"event":"property-change","id":1,"name":"path","data":"C:\\v\\b.mkv"}
{"event":"property-change","id":2,"name":"duration","data":50}
{"event":"property-change","id":4,"name":"pause","data":false}
{"event":"property-change","id":4,"name":"pause","data":true}
{"event":"property-change","id":3,"name":"time-pos","data":12.5}
{"event":"property-change","id":4,"name":"pause","data":false}
"#;
        let mut seen = Vec::new();
        follow(log.as_bytes(), |s| s.replace('/', "\\").into(), &mut |p| seen.push(p));
        assert_eq!(
            seen,
            [
                Progress { path: r"C:\v\a.mkv".into(), position: 99.9, duration: 100.0, ended: true, now: Now::Closed },
                Progress { path: r"C:\v\b.mkv".into(), position: 12.5, duration: 50.0, ended: false, now: Now::Playing },
                Progress { path: r"C:\v\b.mkv".into(), position: 12.5, duration: 50.0, ended: false, now: Now::Closed },
            ]
        );
    }

    /// Uses the real mpv, with no window or sound, on clips made by ffmpeg.
    #[test]
    #[ignore = "needs mpv and ffmpeg"]
    fn real_mpv_reports_resume_and_next_file() {
        let dir = tempfile::tempdir().unwrap();
        let clip = |name: &str| {
            let path = dir.path().join(name);
            let made = Command::new("ffmpeg")
                .args(["-loglevel", "error", "-f", "lavfi", "-i", "testsrc=duration=4:size=160x120:rate=10"])
                .arg(&path)
                .status()
                .unwrap();
            assert!(made.success());
            path
        };
        let (a, b) = (clip("第1話, a.mkv"), clip("第2話 [b].mkv"));
        let items = [Item { path: a.clone(), start: Some(3.0), url: None }, Item { path: b.clone(), start: None, url: None }];
        let mut seen = Vec::new();
        let start = Instant::now();
        play(&find_mpv().unwrap(), &items, &["--no-config", "--vo=null", "--ao=null", "--force-window=no"], |p| seen.push(p)).unwrap();
        // 1 s left of the first clip plus 4 s of the second.
        assert!(start.elapsed() < Duration::from_millis(7500), "did not resume: {:?}", start.elapsed());
        let ended: Vec<_> = seen.iter().filter(|p| p.ended).map(|p| p.path.clone()).collect();
        assert_eq!(ended, [a, b], "{seen:?}");
        assert!(seen.iter().all(|p| p.duration > 3.5), "{seen:?}");
    }

    #[test]
    fn names_the_tracks() {
        let list = json!([
            { "type": "video", "id": 1, "selected": true },
            { "type": "audio", "id": 1, "lang": "jpn", "selected": true },
            { "type": "audio", "id": 2, "lang": "eng", "title": "English Dub" },
            { "type": "sub", "id": 1, "lang": "eng", "title": "Full Subtitles", "selected": true },
            { "type": "sub", "id": 2, "lang": "eng", "title": "Full Subtitles" },
            { "type": "sub", "id": 3, "lang": "pt-BR" },
            { "type": "sub", "id": 4, "lang": "und" },
            { "type": "sub", "id": 5, "lang": "xyz", "title": " " },
        ]);
        let all = tracks(&list);
        let names: Vec<_> = all.iter().map(|t| (t.kind, t.id, t.name.as_str(), t.selected)).collect();
        use Kind::*;
        assert_eq!(
            names,
            [
                (Audio, 1, "Japanese", true),
                (Audio, 2, "English Dub", false),
                (Subtitles, 1, "English: Full Subtitles", true),
                (Subtitles, 2, "English: Full Subtitles (2)", false),
                (Subtitles, 3, "Portuguese (BR)", false),
                (Subtitles, 4, "Track 4", false),
                (Subtitles, 5, "xyz", false),
            ]
        );
        assert_eq!((all[1].language.as_deref(), all[5].language.as_deref()), (Some("English"), None));
        assert!(tracks(&Value::Null).is_empty());
    }

    /// Uses the real mpv, with no window or sound.
    #[test]
    #[ignore = "needs mpv and ffmpeg"]
    fn real_mpv_is_steered_from_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let clip = dir.path().join("a clip.mkv");
        let made = Command::new("ffmpeg")
            .args(["-loglevel", "error", "-f", "lavfi", "-i", "testsrc=duration=60:size=160x120:rate=10"])
            .arg(&clip)
            .status()
            .unwrap();
        assert!(made.success());
        let control = Control::new(Ctx::default(), Taste::default());
        let (link, path) = (control.clone(), clip.clone());
        let playing = std::thread::spawn(move || {
            let mut seen = Vec::new();
            let items = [Item { path, url: None, start: None }];
            let hidden = ["--no-config", "--vo=null", "--ao=null", "--force-window=no"];
            play_controlled(&find_mpv().unwrap(), &items, &hidden, &link, |p| seen.push(p)).unwrap();
            seen
        });
        let wait = |what: &str, done: &dyn Fn(&Live) -> bool| {
            let start = Instant::now();
            while !done(&control.live()) {
                assert!(start.elapsed() < Duration::from_secs(10), "{what}: {:?}", control.live());
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        wait("started", &|l| l.duration > 59.0 && l.position > 0.0 && l.title == "a clip.mkv" && !l.more);
        control.send(json!(["cycle", "pause"]));
        wait("paused", &|l| l.paused);
        control.jump(30.0); // also works while nothing moves
        assert_eq!(control.live().position, 30.0);
        control.send(json!(["set_property", "volume", 40]));
        wait("quieter", &|l| l.volume == 40.0 && (29.5..30.5).contains(&l.position) && l.path.as_ref() == Some(&clip));
        control.louder(-15.0);
        control.louder(-5.0);
        wait("quieter still", &|l| l.volume == 20.0);
        control.louder(500.0);
        wait("loudest", &|l| l.volume == 100.0);
        control.send(json!(["quit"]));
        let last = playing.join().unwrap().pop().unwrap();
        assert!(control.live().closed);
        assert!(last.now == Now::Closed && !last.ended && (29.5..30.5).contains(&last.position), "{last:?}");
    }

    /// Uses the real mpv, with no window or sound.
    #[test]
    #[ignore = "needs mpv and ffmpeg"]
    fn real_mpv_keeps_your_choices() {
        let dir = tempfile::tempdir().unwrap();
        let text = dir.path().join("text.srt");
        std::fs::write(&text, "1\n00:00:00,000 --> 00:00:50,000\nHello\n").unwrap();
        // The second video has its tracks in another order and with other names.
        let clip = |name: &str, tracks: [(&str, &str); 4]| {
            let path = dir.path().join(name);
            let mut make = Command::new("ffmpeg");
            make.args(["-loglevel", "error", "-f", "lavfi", "-i", "testsrc=duration=60:size=160x120:rate=10", "-f", "lavfi", "-i", "sine=duration=60"]);
            make.arg("-i").arg(&text).args(["-map", "0", "-map", "1", "-map", "1", "-map", "2", "-map", "2"]);
            for ((language, title), at) in tracks.iter().zip(["a:0", "a:1", "s:0", "s:1"]) {
                make.arg(format!("-metadata:s:{at}")).arg(format!("language={language}"));
                make.arg(format!("-metadata:s:{at}")).arg(format!("title={title}"));
            }
            assert!(make.args(["-disposition:a:0", "default", "-disposition:s:0", "default"]).arg(&path).status().unwrap().success());
            path
        };
        let a = clip("a.mkv", [("jpn", ""), ("eng", "Dub"), ("eng", "Full"), ("spa", "")]);
        let b = clip("b.mkv", [("jpn", "Stereo"), ("eng", "English 2.0"), ("eng", "Signs"), ("spa", "Latin")]);
        let c = clip("c.mkv", [("eng", ""), ("jpn", ""), ("spa", ""), ("eng", "")]);
        let start = |paths: &[&PathBuf], taste: Taste| {
            let items: Vec<_> = paths.iter().map(|p| Item { path: p.to_path_buf(), url: None, start: None }).collect();
            let options = taste.options();
            let control = Control::new(Ctx::default(), taste);
            let link = control.clone();
            let playing = std::thread::spawn(move || {
                let hidden = ["--no-config", "--vo=null", "--ao=null", "--force-window=no"];
                let options: Vec<_> = hidden.into_iter().chain(options.iter().map(String::as_str)).collect();
                play_controlled(&find_mpv().unwrap(), &items, &options, &link, |_| {}).unwrap();
            });
            (control, playing)
        };
        let wait = |control: &Control, path: &PathBuf, audio: i64, subtitles: i64| {
            let begun = Instant::now();
            let on = |l: &Live, kind| l.tracks.iter().find(|t| t.kind == kind && t.selected).map_or(0, |t| t.id);
            let right = |l: &Live| l.path.as_ref() == Some(path) && (on(l, Kind::Audio), on(l, Kind::Subtitles)) == (audio, subtitles);
            while !right(&control.live()) {
                assert!(begun.elapsed() < Duration::from_secs(10), "{path:?} {audio} {subtitles}: {:?}", control.live());
                std::thread::sleep(Duration::from_millis(20));
            }
            std::thread::sleep(Duration::from_millis(400)); // mpv agrees, and it stays so
            assert!(right(&control.live()), "{path:?}: {:?}", control.live());
        };

        let (control, playing) = start(&[&a, &b], Taste::default());
        wait(&control, &a, 1, 1);
        control.choose_next(Kind::Audio);
        control.choose(Kind::Subtitles, 2);
        control.set_volume(35.0);
        wait(&control, &a, 2, 2);
        control.send(json!(["playlist-next"]));
        wait(&control, &b, 2, 2);
        control.send(json!(["quit"]));
        playing.join().unwrap();

        let (control, playing) = start(&[&c], control.taste()); // another time
        wait(&control, &c, 1, 1);
        assert_eq!(control.live().volume, 35.0);
        control.choose_next(Kind::Subtitles);
        control.choose_next(Kind::Subtitles);
        wait(&control, &c, 1, 0);
        control.choose_next(Kind::Audio);
        control.choose_next(Kind::Audio);
        wait(&control, &c, 1, 0); // around, without a stop at no sound
        control.choose_next(Kind::Audio);
        control.send(json!(["quit"]));
        playing.join().unwrap();

        let (control, playing) = start(&[&a], control.taste());
        wait(&control, &a, 1, 0);
        control.send(json!(["quit"]));
        playing.join().unwrap();
    }
}
