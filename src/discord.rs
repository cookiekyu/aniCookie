//! Shows what you are watching on your Discord profile, through the Discord program on this PC.
//! See https://docs.discord.com/developers/topics/rpc

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

/// The Application ID from https://discord.com/developers/applications. It is not a secret.
/// Without one there is no status.
pub const APP_ID: &str = "1588082333750132828";

const PIPE: &str = r"\\.\pipe\discord-ipc-";
const WATCHING: u32 = 3;

/// The kinds of message.
const HANDSHAKE: u32 = 0;
const FRAME: u32 = 1;
const CLOSE: u32 = 2;
const PING: u32 = 3;
const PONG: u32 = 4;

#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    /// The name of the show.
    pub title: String,
    /// Such as `Episode 2`.
    pub line: String,
    /// When it started and will end in seconds since 1970, as if played without a break. `None` while paused.
    pub time: Option<(f64, f64)>,
    /// The address of the cover.
    pub cover: String,
}

impl Activity {
    /// The times of a video that is at `position` of `duration` seconds now.
    pub fn time(position: f64, duration: f64) -> Option<(f64, f64)> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs_f64();
        (duration > 0.0).then_some((now - position, now - position + duration))
    }

    /// Whether Discord shows the same for both. The times are never exactly equal.
    fn is_like(&self, other: &Self) -> bool {
        let same_time = match (self.time, other.time) {
            (Some(a), Some(b)) => (a.0 - b.0).abs() < 2.0 && (a.1 - b.1).abs() < 2.0,
            (a, b) => a.is_none() && b.is_none(),
        };
        same_time && (&self.title, &self.line, &self.cover) == (&other.title, &other.line, &other.cover)
    }

    fn json(&self) -> Value {
        let mut value = json!({ "type": WATCHING, "details": fitting(&self.title), "state": fitting(&self.line) });
        if let Some((start, end)) = self.time {
            value["timestamps"] = json!({ "start": (start * 1000.0) as i64, "end": (end * 1000.0) as i64 });
        }
        if self.cover.starts_with("https://") && self.cover.len() <= 256 {
            value["assets"] = json!({ "large_image": self.cover, "large_text": fitting(&self.title) });
        }
        value
    }
}

/// Discord refuses texts shorter than 2 or longer than 128 characters.
fn fitting(text: &str) -> String {
    match text.chars().count() {
        0 | 1 => format!("{text:\u{200b}<2}"),
        2..=120 => text.into(),
        _ => text.chars().take(119).chain(['…']).collect(),
    }
}

/// Keeps the connection on a thread of its own, so a slow Discord cannot hold up the window.
pub struct Discord {
    id: String,
    pipe: String,
    thread: Option<Sender<Option<Activity>>>,
    shown: Option<Activity>,
}

impl Discord {
    pub fn new() -> Self {
        Self::at(APP_ID, PIPE)
    }

    pub fn at(id: &str, pipe: &str) -> Self {
        Self { id: id.into(), pipe: pipe.into(), thread: None, shown: None }
    }

    pub fn is_available(&self) -> bool {
        !self.id.is_empty()
    }

    /// `None` takes the status away. Does nothing if this is what is shown already.
    pub fn show(&mut self, activity: Option<Activity>) {
        let same = match (&self.shown, &activity) {
            (Some(a), Some(b)) => a.is_like(b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if same || !self.is_available() {
            return;
        }
        self.shown = activity.clone();
        let thread = self.thread.get_or_insert_with(|| {
            let (tx, rx) = channel();
            let (id, pipe) = (self.id.clone(), self.pipe.clone());
            std::thread::spawn(move || keep_showing(&rx, &id, &pipe));
            tx
        });
        let _ = thread.send(activity);
    }
}

/// Discord takes at most 5 changes in 20 seconds.
const PAUSE: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 4 });
/// How long until it looks for Discord again.
const RETRY: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 15 });
/// How often it checks that Discord still shows it, as it may have been restarted.
const REPEAT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 60 });

fn keep_showing(rx: &Receiver<Option<Activity>>, id: &str, pipe: &str) {
    let mut wanted = None;
    let mut connection: Option<Connection<File>> = None;
    let mut wait = Duration::MAX;
    let mut last = None::<Instant>;
    loop {
        match rx.recv_timeout(wait.min(Duration::from_secs(3600))) {
            Ok(new) => wanted = new,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        // Taking it away is never put off.
        while let Some(left) = last.filter(|_| wanted.is_some()).and_then(|t| PAUSE.checked_sub(t.elapsed())).filter(|l| !l.is_zero()) {
            match rx.recv_timeout(left) {
                Ok(new) => wanted = new,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        while let Ok(new) = rx.try_recv() {
            wanted = new;
        }
        let Some(activity) = &wanted else {
            if let Some(mut c) = connection.take() {
                let _ = c.set(None);
            }
            wait = Duration::MAX;
            continue;
        };
        last = Some(Instant::now());
        // An old connection may be to a Discord that was closed since.
        let kept = connection.as_mut().is_some_and(|c| c.set(Some(activity)).is_ok());
        if !kept {
            connection = connect(id, pipe).and_then(|mut c| c.set(Some(activity)).map(|()| c)).ok();
        }
        wait = if connection.is_some() { REPEAT } else { RETRY };
    }
}

fn connect(id: &str, pipe: &str) -> Result<Connection<File>> {
    // Each Discord that runs, such as the test version, has the next number.
    let open = |n| OpenOptions::new().read(true).write(true).open(format!("{pipe}{n}")).ok();
    Connection::start((0..10).find_map(open).context("Discord is not running")?, id)
}

struct Connection<S> {
    stream: S,
    count: u64,
}

impl<S: Read + Write> Connection<S> {
    fn start(stream: S, id: &str) -> Result<Self> {
        let mut c = Self { stream, count: 0 };
        c.send(HANDSHAKE, &json!({ "v": 1, "client_id": id }))?;
        let answer = c.receive()?;
        ensure!(answer["evt"] == "READY", "Discord did not accept the app: {answer}");
        Ok(c)
    }

    fn set(&mut self, activity: Option<&Activity>) -> Result<()> {
        self.count += 1;
        let nonce = self.count.to_string();
        let args = json!({ "pid": std::process::id(), "activity": activity.map(Activity::json) });
        self.send(FRAME, &json!({ "cmd": "SET_ACTIVITY", "args": args, "nonce": nonce }))?;
        loop {
            let answer = self.receive()?;
            if answer["nonce"] == nonce.as_str() {
                ensure!(answer["evt"] != "ERROR", "Discord did not accept the status: {answer}");
                return Ok(());
            }
        }
    }

    fn send(&mut self, kind: u32, value: &Value) -> Result<()> {
        let text = value.to_string();
        let mut message = kind.to_le_bytes().to_vec();
        message.extend((text.len() as u32).to_le_bytes());
        message.extend(text.as_bytes());
        Ok(self.stream.write_all(&message)?)
    }

    fn receive(&mut self) -> Result<Value> {
        loop {
            let mut head = [0; 8];
            self.stream.read_exact(&mut head)?;
            let [kind, length] = [0, 4].map(|i| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]));
            ensure!(length <= 1 << 20, "Discord sent something unexpected");
            let mut text = vec![0; length as usize];
            self.stream.read_exact(&mut text)?;
            let value = serde_json::from_slice(&text)?;
            match kind {
                FRAME => return Ok(value),
                PING => self.send(PONG, &value)?,
                CLOSE => bail!("Discord closed the connection: {value}"),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
    use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_TYPE_BYTE, PIPE_WAIT};

    /// Stands in for Discord, and passes on the activities it is sent. It closes each connection after `keep` of them.
    pub fn stand_in(pipe: &str, keep: usize) -> Receiver<Value> {
        let name: Vec<u16> = format!("{pipe}0\0").encode_utf16().collect();
        let (tx, rx) = channel();
        let (ready, is_ready) = channel();
        std::thread::spawn(move || {
            loop {
                let handle = unsafe {
                    CreateNamedPipeW(name.as_ptr(), PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_WAIT, 2, 4096, 4096, 0, std::ptr::null())
                };
                assert_ne!(handle, INVALID_HANDLE_VALUE);
                let _ = ready.send(());
                unsafe { ConnectNamedPipe(handle, std::ptr::null_mut()) };
                let mut c = Connection { stream: unsafe { File::from_raw_handle(handle) }, count: 0 };
                let mut head = [0; 8];
                if c.stream.read_exact(&mut head).is_err() {
                    continue;
                }
                assert_eq!(head[0], 0, "says hello first");
                let mut hello = vec![0; head[4] as usize];
                c.stream.read_exact(&mut hello).unwrap();
                assert_eq!(serde_json::from_slice::<Value>(&hello).unwrap(), json!({ "v": 1, "client_id": "42" }));
                c.send(FRAME, &json!({ "cmd": "DISPATCH", "evt": "READY", "nonce": null })).unwrap();
                for _ in 0..keep {
                    let Ok(m) = c.receive() else { break };
                    assert_eq!((&m["cmd"], &m["args"]["pid"]), (&json!("SET_ACTIVITY"), &json!(std::process::id())));
                    c.send(PING, &json!({})).unwrap();
                    c.send(FRAME, &json!({ "cmd": "SET_ACTIVITY", "evt": null, "nonce": m["nonce"] })).unwrap();
                    // The answer to the ping.
                    let mut pong = [0; 10];
                    if c.stream.read_exact(&mut pong).is_err() {
                        break;
                    }
                    assert_eq!(pong[0], 4);
                    if tx.send(m["args"]["activity"].clone()).is_err() {
                        return;
                    }
                }
            }
        });
        is_ready.recv().unwrap();
        rx
    }

    pub fn pipe_name(test: &str) -> String {
        format!(r"\\.\pipe\anicookie-test-{}-{test}-", std::process::id())
    }

    const SOON: Duration = Duration::from_secs(10);

    fn activity(title: &str) -> Activity {
        Activity { title: title.into(), line: "Episode 2".into(), time: Some((1000.0, 2440.5)), cover: "https://img.example/a.jpg".into() }
    }

    #[test]
    fn shows_changes_and_takes_away() {
        let pipe = pipe_name("shows");
        let mut discord = Discord::at("42", &pipe);
        discord.show(Some(activity("Too early")));
        std::thread::sleep(Duration::from_millis(100));
        let seen = stand_in(&pipe, 100);
        let first = seen.recv_timeout(SOON).unwrap();
        assert_eq!(
            first,
            json!({
                "type": 3, "details": "Too early", "state": "Episode 2",
                "timestamps": { "start": 1_000_000, "end": 2_440_500 },
                "assets": { "large_image": "https://img.example/a.jpg", "large_text": "Too early" },
            }),
            "Discord was started later"
        );
        discord.show(Some(Activity { time: None, cover: String::new(), ..activity("Paused") }));
        let next = std::iter::from_fn(|| seen.recv_timeout(SOON).ok()).find(|a| *a != first).unwrap();
        assert_eq!(next, json!({ "type": 3, "details": "Paused", "state": "Episode 2" }));
        discord.show(None);
        assert!(std::iter::from_fn(|| seen.recv_timeout(SOON).ok()).any(|a| a.is_null()));
    }

    #[test]
    fn comes_back_after_discord_restarts() {
        let pipe = pipe_name("restarts");
        let seen = stand_in(&pipe, 1);
        let mut discord = Discord::at("42", &pipe);
        discord.show(Some(activity("Show")));
        for _ in 0..3 {
            assert_eq!(seen.recv_timeout(SOON).unwrap()["details"], "Show");
        }
    }

    #[test]
    #[ignore = "needs Discord, and shows a status on your profile for 10 seconds"]
    fn real_discord_accepts_it() {
        let mut c = connect(APP_ID, PIPE).unwrap();
        let cover = "https://s4.anilist.co/file/anilistcdn/media/anime/cover/large/bx154587-n1fmjRv4JQUd.jpg".into();
        let test = Activity { title: "Testing the status".into(), line: "Episode 2".into(), time: Activity::time(60.0, 1440.0), cover };
        c.set(Some(&test)).unwrap();
        c.set(Some(&Activity { title: "K".into(), time: None, cover: String::new(), ..test.clone() })).unwrap();
        c.set(Some(&test)).unwrap();
        std::thread::sleep(Duration::from_secs(10));
        c.set(None).unwrap();
    }

    #[test]
    fn small_differences_are_not_sent() {
        let a = activity("Show");
        let later = |s| Activity { time: Some((1000.0 + s, 2440.5 + s)), ..a.clone() };
        assert!(a.is_like(&later(0.7)));
        assert!(!a.is_like(&later(30.0)), "skipped ahead");
        assert!(!a.is_like(&Activity { time: None, ..a.clone() }), "paused");
        assert!(!a.is_like(&activity("Other")));
    }

    #[test]
    fn texts_fit() {
        assert_eq!(fitting("K").chars().count(), 2);
        assert_eq!(fitting("Your Name."), "Your Name.");
        assert_eq!(fitting(&"長".repeat(300)).chars().count(), 120);
    }
}
