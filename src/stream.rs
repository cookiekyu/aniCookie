//! A small video server for mpv, reachable only from this PC. It hands out a file from a torrent
//! while that torrent is still downloading, waiting for each part and asking for it first.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};

use crate::engine::{Command, PieceRequest};

/// How much to rush beyond the part being played, once playing. It starts with one piece and
/// doubles with every piece sent: libtorrent fetches rushed pieces in random order, so rushing
/// many from the start would delay the very first one, and with it the picture.
const AHEAD: i64 = 32 * 1024 * 1024;

pub struct Server {
    port: u16,
    /// Part of every address, so other programs and web pages cannot guess it.
    token: String,
}

impl Server {
    pub fn start(engine: Sender<Command>) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).context("Could not start the video server")?;
        let port = listener.local_addr()?.port();
        let token = random_token();
        let expected = token.clone();
        std::thread::Builder::new().name("video server".into()).spawn(move || {
            for connection in listener.incoming().flatten() {
                let (engine, token) = (engine.clone(), expected.clone());
                std::thread::spawn(move || {
                    // Errors here mean the player went away or the torrent was removed.
                    let _ = serve(&connection, &engine, &token);
                    let _ = connection.shutdown(Shutdown::Both);
                });
            }
        })?;
        Ok(Self { port, token })
    }

    pub fn url(&self, id: &str, index: i32) -> String {
        format!("http://127.0.0.1:{}/{}/{id}/{index}", self.port, self.token)
    }
}

fn random_token() -> String {
    use std::hash::{BuildHasher, RandomState};
    // Each RandomState is seeded from the system's random source.
    (0..2).map(|i| format!("{:016x}", RandomState::new().hash_one(i))).collect()
}

fn serve(connection: &TcpStream, engine: &Sender<Command>, token: &str) -> Result<()> {
    connection.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut out = connection;
    let mut lines = BufReader::new(connection.take(16 * 1024)).lines();
    let request = lines.next().context("empty request")??;
    let mut range = None;
    for line in lines {
        let line = line?;
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("range")
        {
            range = Some(value.trim().to_owned());
        }
    }

    let mut words = request.split(' ');
    let (method, path) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let target = match parts[..] {
        [t, id, index] if t == token => index.parse::<i32>().ok().map(|i| (id.to_owned(), i)),
        _ => None,
    };
    let Some((id, index)) = target.filter(|_| matches!(method, "GET" | "HEAD")) else {
        return refuse(out, "404 Not Found", "");
    };
    let (reply, answer) = channel();
    engine.send(Command::FileSpan { id: id.clone(), index, reply }).ok().context("closed")?;
    let Ok(span) = answer.recv()? else { return refuse(out, "404 Not Found", "") };

    let (start, end) = match range.as_deref().map(|r| parse_range(r, span.size)) {
        None => (0, span.size),
        Some(Some(r)) => r,
        Some(None) => return refuse(out, "416 Range Not Satisfiable", &format!("Content-Range: bytes */{}\r\n", span.size)),
    };
    let partial = if range.is_some() {
        format!("Content-Range: bytes {start}-{}/{}\r\n", end - 1, span.size)
    } else {
        String::new()
    };
    write!(
        out,
        "HTTP/1.1 {}\r\nContent-Type: application/octet-stream\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\n{partial}Connection: close\r\n\r\n",
        if range.is_some() { "206 Partial Content" } else { "200 OK" },
        end - start
    )?;
    if method == "HEAD" {
        return Ok(());
    }

    let length = i64::from(span.piece_length);
    let last = ((span.offset + span.size - 1) / length) as i32;
    let most = (AHEAD / length).max(2) as i32;
    let mut ahead = 1;
    let mut at = span.offset + start;
    let stop = span.offset + end;
    while at < stop {
        let piece = (at / length) as i32;
        let data = read_piece(connection, engine, &id, piece, last.min(piece + ahead))?;
        ahead = most.min(ahead * 2);
        let from = (at % length) as usize;
        let to = data.len().min(from + (stop - at) as usize);
        let chunk = data.get(from..to).filter(|c| !c.is_empty()).context("short piece")?;
        out.write_all(chunk)?;
        at += chunk.len() as i64;
    }
    Ok(())
}

fn refuse(mut out: &TcpStream, status: &str, extra: &str) -> Result<()> {
    write!(out, "HTTP/1.1 {status}\r\n{extra}Content-Length: 0\r\nConnection: close\r\n\r\n")?;
    Ok(())
}

/// Waits as long as it takes for the piece to arrive, unless the player hangs up.
fn read_piece(connection: &TcpStream, engine: &Sender<Command>, id: &str, piece: i32, last: i32) -> Result<Arc<[u8]>> {
    let alive = Arc::new(());
    // libtorrent cancels a read when its deadline is dropped, which can race with a seek back.
    for _ in 0..20 {
        let (reply, answer) = channel();
        let request = PieceRequest { id: id.into(), piece, last, reply, alive: Arc::downgrade(&alive) };
        engine.send(Command::ReadPiece(request)).ok().context("closed")?;
        loop {
            match answer.recv_timeout(Duration::from_millis(250)) {
                Ok(Ok(data)) => return Ok(data),
                Ok(Err(_)) => break,
                Err(RecvTimeoutError::Timeout) if hung_up(connection) => bail!("player left"),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => bail!("torrent removed"),
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(anyhow!("could not read piece {piece}"))
}

fn hung_up(connection: &TcpStream) -> bool {
    if connection.set_nonblocking(true).is_err() {
        return true;
    }
    let gone = match connection.peek(&mut [0]) {
        Ok(n) => n == 0,
        Err(e) => e.kind() != std::io::ErrorKind::WouldBlock,
    };
    connection.set_nonblocking(false).is_err() || gone
}

/// Turns `bytes=a-b`, `bytes=a-` or `bytes=-n` into start and end (exclusive).
fn parse_range(text: &str, size: i64) -> Option<(i64, i64)> {
    let (from, to) = text.strip_prefix("bytes=")?.split_once('-')?;
    let (start, end) = match (from.trim(), to.trim()) {
        ("", n) => (size - n.parse::<i64>().ok()?.min(size), size),
        (a, "") => (a.parse().ok()?, size),
        (a, b) => (a.parse().ok()?, b.parse::<i64>().ok()?.saturating_add(1).min(size)),
    };
    (0 <= start && start < end).then_some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{EngineHandle, State, TorrentStatus, tests as fake};
    use std::path::Path;
    use std::time::Instant;

    fn wait(engine: &EngineHandle, what: &str, done: impl Fn(&[TorrentStatus]) -> bool) -> Vec<TorrentStatus> {
        let start = Instant::now();
        loop {
            let s = engine.snapshot();
            if done(&s.torrents) {
                return s.torrents;
            }
            assert!(start.elapsed() < Duration::from_secs(15), "timed out: {what}: {:?} {:?}", s.torrents, s.messages);
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn get(url: &str, range: &str) -> (u16, Vec<u8>) {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .proxy(None)
            .build()
            .into();
        let mut r = agent.get(url).header("Range", range).call().unwrap();
        (r.status().as_u16(), r.body_mut().read_to_vec().unwrap())
    }

    fn seed(dir: &Path, src: &Path, torrent: &[u8]) -> (EngineHandle, u16) {
        let seeder = EngineHandle::start(&dir.join("seed"), &dir.join("none"), fake::config(-1.0)).unwrap();
        seeder.send(Command::AddFile { data: torrent.into(), save_path: src.into(), paused: false });
        wait(&seeder, "seeder", |t| t.first().is_some_and(|t| t.done > 0 && t.state != State::Checking));
        let port = seeder.listen_port();
        (seeder, port)
    }

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-", 100), Some((0, 100)));
        assert_eq!(parse_range("bytes=10-19", 100), Some((10, 20)));
        assert_eq!(parse_range("bytes=90-500", 100), Some((90, 100)));
        assert_eq!(parse_range("bytes=-5", 100), Some((95, 100)));
        for bad in ["bytes=100-", "bytes=9-3", "bytes=x-", "10-20", "bytes=-0"] {
            assert_eq!(parse_range(bad, 100), None, "{bad}");
        }
    }

    #[test]
    fn plays_before_the_download_is_complete_then_cleans_up() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let torrent = fake::make_torrent(&src);
        let original = std::fs::read(src.join("パック/a.bin")).unwrap();
        // The seeder lacks one piece (index 6), so the download can never complete.
        let mut broken = original.clone();
        broken[6 * 16384] ^= 0xff;
        std::fs::write(src.join("パック/a.bin"), &broken).unwrap();
        let (seeder, port) = seed(tmp.path(), &src, &torrent);

        let (state, streams) = (tmp.path().join("state"), tmp.path().join("streaming"));
        let save_path = streams.join("one");
        let engine = EngineHandle::start(&state, &streams, fake::config(-1.0)).unwrap();
        let info = crate::engine::read_torrent(&torrent).unwrap();
        engine.send(Command::Stream { data: Some(torrent.clone()), id: info.id.clone(), index: 0, save_path: save_path.clone() });
        let server = Server::start(engine.commands()).unwrap();
        let url = server.url(&info.id, 0);

        // Ask first, connect to the seeder later: the server has to wait for the data.
        let early = std::thread::spawn({
            let url = url.clone();
            move || get(&url, "bytes=20000-60000")
        });
        std::thread::sleep(Duration::from_millis(600));
        assert!(!early.is_finished());
        engine.send(Command::ConnectPeer { id: info.id.clone(), port });
        assert_eq!(early.join().unwrap(), (206, original[20000..=60000].to_vec()));
        // The end works too, across the missing piece.
        assert_eq!(get(&url, "bytes=-100"), (206, original[original.len() - 100..].to_vec()));
        let t = &wait(&engine, "partial", |t| t[0].done >= 7 * 16384)[0];
        assert!(t.done < t.wanted && t.wanted == original.len() as i64, "{t:?}");

        // Someone who gives up on the missing piece does not block others.
        let mut quitter = TcpStream::connect(("127.0.0.1", server.port)).unwrap();
        write!(quitter, "GET /{}/{}/0 HTTP/1.1\r\nRange: bytes=98304-\r\n\r\n", server.token, info.id).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        drop(quitter);
        assert_eq!(get(&url, "bytes=0-9"), (206, original[..10].to_vec()));

        assert_eq!(get(&url, "bytes=999999999-").0, 416);
        assert_eq!(get(&url.replace(&server.token, "guess"), "bytes=0-9").0, 404);
        assert!(!save_path.join("パック/b.bin").exists(), "only the chosen file is fetched");

        // Kept across a restart, but not downloading by itself. Leftovers are cleared.
        drop(engine);
        std::fs::create_dir_all(streams.join("leftover/x")).unwrap();
        let engine = EngineHandle::start(&state, &streams, fake::config(-1.0)).unwrap();
        wait(&engine, "restored paused", |t| t.len() == 1 && t[0].state == State::Paused);
        assert!(save_path.exists() && !streams.join("leftover").exists());
        engine.send(Command::Stream { data: None, id: info.id.clone(), index: 0, save_path: save_path.clone() });
        let server = Server::start(engine.commands()).unwrap();
        assert_eq!(get(&server.url(&info.id, 0), "bytes=0-9"), (206, original[..10].to_vec()));

        engine.send(Command::Remove { id: info.id.clone(), delete_files: true });
        wait(&engine, "removed", |t| t.is_empty());
        let start = Instant::now();
        while save_path.exists() {
            assert!(start.elapsed() < Duration::from_secs(10), "temporary files were left behind");
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(streams.exists() && src.join("パック/a.bin").exists());
        drop(seeder);
    }

    /// Passes a peer's data on at `rate` bytes per second. Returns the port to connect to.
    fn slow_relay(peer: u16, rate: f64) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for near in listener.incoming().flatten() {
                let Ok(far) = TcpStream::connect(("127.0.0.1", peer)) else { return };
                let (mut up, mut to) = (near.try_clone().unwrap(), far.try_clone().unwrap());
                std::thread::spawn(move || std::io::copy(&mut up, &mut to));
                std::thread::spawn(move || {
                    let (mut far, mut near, mut chunk) = (far, near, [0; 8192]);
                    let mut free = Instant::now();
                    while let Ok(n @ 1..) = far.read(&mut chunk) {
                        free = free.max(Instant::now()) + Duration::from_secs_f64(n as f64 / rate);
                        std::thread::sleep(free.saturating_duration_since(Instant::now()));
                        if near.write_all(&chunk[..n]).is_err() {
                            break;
                        }
                    }
                });
            }
        });
        port
    }

    #[test]
    fn what_a_player_needs_first_arrives_first() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let video: Vec<u8> = (0..6_000_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        let torrent = fake::make_named(&src, ["clip.mkv", "other.bin"], Some(video.clone()));
        let (_seeder, port) = seed(tmp.path(), &src, &torrent);
        let streams = tmp.path().join("streaming");
        let engine = EngineHandle::start(&tmp.path().join("state"), &streams, fake::config(-1.0)).unwrap();
        let id = crate::engine::read_torrent(&torrent).unwrap().id;
        let server = Server::start(engine.commands()).unwrap();
        engine.send(Command::Stream { data: Some(torrent), id: id.clone(), index: 0, save_path: streams.join("one") });
        engine.send(Command::ConnectPeer { id: id.clone(), port: slow_relay(port, 1_000_000.0) });

        // Like mpv: read the start, then the index at the end, and only then play. The first
        // connection asks for the whole file, as players do.
        let url = server.url(&id, 0);
        let address = url.trim_start_matches("http://").split_once('/').unwrap();
        let mut player = TcpStream::connect(address.0).unwrap();
        write!(player, "GET /{} HTTP/1.1\r\nRange: bytes=0-\r\n\r\n", address.1).unwrap();
        let mut start = vec![0; 100_000];
        player.read_exact(&mut start).unwrap();
        drop(player);
        assert_eq!(get(&url, "bytes=-1000"), (206, video[video.len() - 1000..].to_vec()));
        let progress = engine.snapshot().torrents[0].progress;
        assert!(progress < 0.35, "could only start playing at {progress}");
    }

    #[test]
    fn deletes_one_video_and_keeps_the_others() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let torrent = fake::make_torrent(&src);
        let read = |name: &str| std::fs::read(src.join("パック").join(name)).unwrap();
        let (a, b) = (read("a.bin"), read("b.bin"));
        let (seeder, port) = seed(tmp.path(), &src, &torrent);
        let (state, streams) = (tmp.path().join("state"), tmp.path().join("streaming"));
        let save_path = streams.join("one");
        let engine = EngineHandle::start(&state, &streams, fake::config(-1.0)).unwrap();
        let id = crate::engine::read_torrent(&torrent).unwrap().id;
        let stream = |engine: &EngineHandle, data: Option<Vec<u8>>, index| {
            engine.send(Command::Stream { data, id: id.clone(), index, save_path: save_path.clone() });
            engine.send(Command::ConnectPeer { id: id.clone(), port });
        };
        let server = Server::start(engine.commands()).unwrap();
        stream(&engine, Some(torrent.clone()), 0);
        assert_eq!(get(&server.url(&id, 0), "bytes=0-"), (206, a.clone()));
        // Stopped, then the second one from the same torrent.
        engine.send(Command::Pause(id.clone()));
        stream(&engine, None, 1);
        assert_eq!(get(&server.url(&id, 1), "bytes=0-"), (206, b.clone()));

        engine.send(Command::Discard { id: id.clone(), index: 1 });
        wait(&engine, "discarded", |t| !save_path.join("パック/b.bin").exists() && t.len() == 1 && t[0].wanted == 0);
        assert!(save_path.join("パック/a.bin").exists());

        // The first one is still here without anyone to fetch it from, also after a restart.
        drop((engine, server, seeder));
        let engine = EngineHandle::start(&state, &streams, fake::config(-1.0)).unwrap();
        let server = Server::start(engine.commands()).unwrap();
        engine.send(Command::Stream { data: None, id: id.clone(), index: 0, save_path: save_path.clone() });
        assert_eq!(get(&server.url(&id, 0), "bytes=0-"), (206, a));

        // The deleted one can be fetched again.
        let (_seeder, port) = seed(&tmp.path().join("again"), &src, &torrent);
        engine.send(Command::Stream { data: None, id: id.clone(), index: 1, save_path: save_path.clone() });
        engine.send(Command::ConnectPeer { id: id.clone(), port });
        assert_eq!(get(&server.url(&id, 1), "bytes=0-"), (206, b));
    }

    /// Real mpv, no window or sound, playing a clip that arrives from a local peer.
    #[test]
    #[ignore = "needs mpv and ffmpeg"]
    fn real_mpv_plays_a_stream() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let clip = src.join("clip.mkv");
        let made = std::process::Command::new("ffmpeg")
            .args(["-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=duration=4:size=640x360:rate=24"])
            .args(["-c:v", "mpeg4", "-q:v", "2"])
            .arg(&clip)
            .status()
            .unwrap();
        assert!(made.success());
        let torrent = fake::make_named(&src, ["clip.mkv", "other.bin"], Some(std::fs::read(&clip).unwrap()));
        let (_seeder, port) = seed(tmp.path(), &src, &torrent);
        let streams = tmp.path().join("streaming");
        let engine = EngineHandle::start(&tmp.path().join("state"), &streams, fake::config(-1.0)).unwrap();
        let id = crate::engine::read_torrent(&torrent).unwrap().id;
        engine.send(Command::Stream { data: Some(torrent), id: id.clone(), index: 0, save_path: streams.join("one") });
        engine.send(Command::ConnectPeer { id: id.clone(), port });
        let server = Server::start(engine.commands()).unwrap();
        let file = streams.join("one/パック/clip.mkv");
        let item = crate::player::Item { path: file.clone(), start: Some(1.0), url: Some(server.url(&id, 0)) };
        let mut seen = Vec::new();
        let hidden = ["--no-config", "--vo=null", "--ao=null", "--force-window=no"];
        crate::player::play(&crate::player::find_mpv().unwrap(), &[item], &hidden, |p| seen.push(p)).unwrap();
        let end = seen.last().unwrap();
        assert!(end.ended && end.path == file && end.position > 3.6 && end.duration > 3.9, "{seen:?}");
    }
}
