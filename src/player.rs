//! Plays videos in mpv, listening on its control pipe to learn how far you got.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::Value;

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
pub fn play(mpv: &Path, items: &[Item], extra: &[&str], mut report: impl FnMut(Progress)) -> Result<()> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let pipe =
        format!(r"\\.\pipe\anicookie-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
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
    if let Some(connection) = connect(&pipe, &mut child)? {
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
}
