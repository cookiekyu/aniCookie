//! Runs libtorrent on its own thread. The window sends commands and reads snapshots,
//! so slow disk or network work never freezes it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};

use crate::library::{Finished, is_video};

#[cxx::bridge(namespace = "nyaa")]
pub mod ffi {
    #[derive(Clone, Debug)]
    struct EngineConfig {
        listen: String,
        /// Bytes per second; 0 means no limit.
        download_limit: i32,
        upload_limit: i32,
        active_downloads: i32,
        /// Negative means seed forever.
        stop_ratio: f32,
        /// Find peers through DHT and the local network.
        discovery: bool,
        port_forwarding: bool,
    }

    #[derive(Clone, Copy, Debug)]
    enum State {
        Queued,
        FetchingInfo,
        Checking,
        Downloading,
        Seeding,
        Paused,
        Finished,
        Error,
    }

    #[derive(Clone, Debug)]
    struct TorrentStatus {
        id: String,
        name: String,
        save_path: String,
        error: String,
        state: State,
        progress: f32,
        wanted: i64,
        done: i64,
        uploaded: i64,
        ratio: f32,
        down_rate: i32,
        up_rate: i32,
        peers: i32,
        seeds: i32,
        added: i64,
    }

    #[derive(Clone, Debug)]
    struct FileEntry {
        index: i32,
        path: String,
        size: i64,
        done: i64,
        wanted: bool,
    }

    /// Where a file sits in the torrent's data.
    #[derive(Clone, Debug)]
    struct FileSpan {
        offset: i64,
        size: i64,
        piece_length: i32,
    }

    #[derive(Clone, Debug)]
    struct PieceDone {
        id: String,
        piece: i32,
        error: String,
    }

    #[derive(Clone, Debug)]
    struct TorrentInfo {
        id: String,
        name: String,
        files: Vec<FileEntry>,
    }

    unsafe extern "C++" {
        include!("bridge.h");
        type Engine;

        fn read_torrent(data: &[u8]) -> Result<TorrentInfo>;
        fn new_engine(state_dir: &str, cfg: &EngineConfig) -> Result<UniquePtr<Engine>>;
        fn add_magnet(self: Pin<&mut Engine>, uri: &str, save_path: &str, paused: bool) -> Result<String>;
        fn add_file(self: Pin<&mut Engine>, data: &[u8], save_path: &str, paused: bool) -> Result<String>;
        fn pause(self: Pin<&mut Engine>, id: &str) -> Result<()>;
        fn resume(self: Pin<&mut Engine>, id: &str) -> Result<()>;
        fn remove(self: Pin<&mut Engine>, id: &str, delete_files: bool) -> Result<()>;
        fn set_file_wanted(self: Pin<&mut Engine>, id: &str, index: i32, wanted: bool) -> Result<()>;
        fn apply_config(self: Pin<&mut Engine>, cfg: &EngineConfig) -> Result<()>;
        fn start_stream(self: Pin<&mut Engine>, id: &str, index: i32) -> Result<()>;
        fn discard_file(self: Pin<&mut Engine>, id: &str, index: i32) -> Result<()>;
        fn file_span(self: &Engine, id: &str, index: i32) -> Result<FileSpan>;
        fn want_piece(self: Pin<&mut Engine>, id: &str, piece: i32, ms: i32, read: bool) -> Result<()>;
        fn unwant_piece(self: Pin<&mut Engine>, id: &str, piece: i32) -> Result<()>;
        fn pieces(self: &Engine) -> Vec<PieceDone>;
        fn piece_bytes(self: &Engine, i: usize) -> Result<&[u8]>;
        fn clear_pieces(self: Pin<&mut Engine>);
        fn poll(self: Pin<&mut Engine>) -> Result<()>;
        fn tick(self: Pin<&mut Engine>) -> Result<Vec<String>>;
        fn statuses(self: &Engine) -> Result<Vec<TorrentStatus>>;
        fn files(self: &Engine, id: &str, verified_only: bool) -> Result<Vec<FileEntry>>;
        fn shutdown(self: Pin<&mut Engine>) -> Result<()>;
        fn listen_port(self: &Engine) -> Result<u16>;
        #[allow(dead_code)] // used by the tests
        fn connect_peer(self: Pin<&mut Engine>, id: &str, ip: &str, port: u16) -> Result<()>;
    }
}

pub use ffi::{EngineConfig, FileEntry, FileSpan, State, TorrentInfo, TorrentStatus, read_torrent};

pub enum Command {
    AddMagnet { uri: String, save_path: PathBuf, paused: bool },
    AddFile { data: Vec<u8>, save_path: PathBuf, paused: bool },
    Pause(String),
    Resume(String),
    Remove { id: String, delete_files: bool },
    SetFileWanted { id: String, index: i32, wanted: bool },
    /// Whose files to include in the snapshot.
    Select(Option<String>),
    Configure(EngineConfig),
    /// Fetch one file for watching. `data` is the torrent file, unless it was added before.
    Stream { data: Option<Vec<u8>>, id: String, index: i32, save_path: PathBuf },
    /// Delete one streamed file and keep the rest of its torrent, paused.
    Discard { id: String, index: i32 },
    /// Delete downloaded videos. The rest of their torrents stays, if there is anything to keep.
    DeleteVideos(Vec<PathBuf>),
    FileSpan { id: String, index: i32, reply: Sender<Result<FileSpan>> },
    ReadPiece(PieceRequest),
    #[cfg(test)]
    ConnectPeer { id: String, port: u16 },
    Shutdown,
}

/// How much of the end of a streamed file to fetch first.
const TAIL: i64 = 512 * 1024;

pub struct PieceRequest {
    pub id: String,
    pub piece: i32,
    /// Fetch up to this piece in advance.
    pub last: i32,
    pub reply: Sender<Result<Arc<[u8]>>>,
    /// Dead once nobody is waiting any more.
    pub alive: Weak<()>,
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub torrents: Vec<TorrentStatus>,
    pub files_of: Option<String>,
    pub files: Vec<FileEntry>,
    /// Files of every streamed torrent.
    pub stream_files: HashMap<String, Vec<FileEntry>>,
    /// Not shown yet; the window takes these.
    pub messages: Vec<String>,
    /// Videos that became complete; the window takes these too.
    pub finished: Vec<Finished>,
    #[cfg_attr(not(test), allow(dead_code))]
    port: u16,
}

pub struct EngineHandle {
    commands: Sender<Command>,
    snapshot: Arc<Mutex<Snapshot>>,
    thread: Option<JoinHandle<()>>,
}

impl EngineHandle {
    /// `streams_dir` holds one folder per streamed torrent. Everything in it is temporary.
    pub fn start(state_dir: &Path, streams_dir: &Path, config: EngineConfig) -> Result<Self> {
        std::fs::create_dir_all(streams_dir)?;
        let streams_dir = streams_dir.to_owned();
        let state_dir = state_dir.to_str().ok_or_else(|| anyhow!("Unsupported characters in the data folder"))?.to_owned();
        let (commands, inbox) = channel();
        let (ready_tx, ready_rx) = channel();
        let snapshot = Arc::new(Mutex::new(Snapshot::default()));
        let shared = snapshot.clone();
        let thread = std::thread::Builder::new().name("libtorrent".into()).spawn(move || {
            match ffi::new_engine(&state_dir, &config) {
                Ok(mut engine) => {
                    settle_streams(&mut engine, &streams_dir);
                    let _ = ready_tx.send(Ok(()));
                    run(engine, &streams_dir, &inbox, &shared);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow!("Could not start libtorrent: {e}")));
                }
            }
        })?;
        ready_rx.recv().map_err(|_| anyhow!("The download engine stopped unexpectedly"))??;
        Ok(Self { commands, snapshot, thread: Some(thread) })
    }

    pub fn commands(&self) -> Sender<Command> {
        self.commands.clone()
    }

    pub fn send(&self, command: Command) {
        // Only fails when the engine has already shut down.
        let _ = self.commands.send(command);
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut shared = self.snapshot.lock().unwrap();
        let messages = std::mem::take(&mut shared.messages);
        let finished = std::mem::take(&mut shared.finished);
        Snapshot { messages, finished, ..shared.clone() }
    }
}

#[cfg(test)]
impl EngineHandle {
    pub fn listen_port(&self) -> u16 {
        self.snapshot.lock().unwrap().port
    }
}

impl Drop for EngineHandle {
    /// Waits until progress is saved.
    fn drop(&mut self) {
        self.send(Command::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Which folder of `streams_dir` this torrent is in, if any.
fn stream_folder(t: &TorrentStatus, streams_dir: &Path) -> Option<PathBuf> {
    let path = Path::new(&t.save_path);
    (path.parent() == Some(streams_dir)).then(|| path.to_owned())
}

/// At startup: streams wait until you play them again, and leftover folders are deleted.
fn settle_streams(engine: &mut cxx::UniquePtr<ffi::Engine>, streams_dir: &Path) {
    let Ok(torrents) = engine.statuses() else { return };
    let mut kept = Vec::new();
    for t in &torrents {
        if let Some(folder) = stream_folder(t, streams_dir) {
            let _ = engine.pin_mut().pause(&t.id);
            kept.push(folder);
        }
    }
    for entry in std::fs::read_dir(streams_dir).into_iter().flatten().flatten() {
        if !kept.contains(&entry.path()) && entry.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Pieces the video server is waiting for, and those being fetched ahead of it.
#[derive(Default)]
struct Reads {
    waiting: HashMap<(String, i32), Vec<PieceRequest>>,
    ahead: HashMap<String, BTreeSet<i32>>,
}

impl Reads {
    fn add(&mut self, engine: &mut cxx::UniquePtr<ffi::Engine>, request: PieceRequest) {
        self.waiting.retain(|_, requests| {
            requests.retain(|r| r.alive.strong_count() > 0);
            !requests.is_empty()
        });
        let (id, piece) = (request.id.clone(), request.piece);
        let window: BTreeSet<i32> = (piece..=request.last.max(piece)).collect();
        let old = self.ahead.insert(id.clone(), window.clone()).unwrap_or_default();

        // After a jump, stop spending bandwidth on the part that was skipped.
        for p in old.difference(&window) {
            if !self.waiting.contains_key(&(id.clone(), *p)) {
                let _ = engine.pin_mut().unwant_piece(&id, *p);
            }
        }
        for p in window.difference(&old).filter(|p| **p != piece) {
            if !self.waiting.contains_key(&(id.clone(), *p)) {
                let _ = engine.pin_mut().want_piece(&id, *p, (p - piece) * 200, false);
            }
        }
        match engine.pin_mut().want_piece(&id, piece, 0, true) {
            Ok(()) => self.waiting.entry((id, piece)).or_default().push(request),
            Err(e) => _ = request.reply.send(Err(e.into())),
        }
    }

    fn deliver(&mut self, engine: &mut cxx::UniquePtr<ffi::Engine>) {
        let done = engine.pieces();
        for (i, p) in done.into_iter().enumerate() {
            let Some(requests) = self.waiting.remove(&(p.id, p.piece)) else { continue };
            let data: std::result::Result<Arc<[u8]>, String> = match engine.piece_bytes(i) {
                Ok(bytes) if p.error.is_empty() => Ok(bytes.into()),
                Ok(_) => Err(p.error),
                Err(e) => Err(e.to_string()),
            };
            for r in requests {
                let _ = r.reply.send(data.clone().map_err(|e| anyhow!(e)));
            }
        }
        engine.pin_mut().clear_pieces();
    }

    /// Asks again for everything still missing, in case a piece turned up unannounced
    /// (for example when existing files were being checked). Forgets removed torrents.
    fn refresh(&mut self, engine: &mut cxx::UniquePtr<ffi::Engine>) {
        self.waiting.retain(|(id, piece), _| engine.pin_mut().want_piece(id, *piece, 0, true).is_ok());
    }

    fn forget(&mut self, id: &str) {
        self.ahead.remove(id);
        self.waiting.retain(|(i, _), _| i != id);
    }
}

fn run(
    mut engine: cxx::UniquePtr<ffi::Engine>,
    streams_dir: &Path,
    inbox: &Receiver<Command>,
    shared: &Mutex<Snapshot>,
) {
    const TICK: Duration = Duration::from_millis(500);
    const REFRESH: Duration = Duration::from_secs(2);
    let mut selected: Option<String> = None;
    let mut messages: Vec<String> = Vec::new();
    let mut seen = HashMap::new();
    let mut reads = Reads::default();
    let mut last_refresh = Instant::now();
    let mut last_update: Option<Instant> = None;
    // Folders of removed streams, deleted once libtorrent has let go of them.
    let mut leftovers: Vec<(Instant, PathBuf)> = Vec::new();
    loop {
        let due = last_update.map_or(Duration::ZERO, |t| TICK.saturating_sub(t.elapsed()));
        // A waiting player should get its data promptly.
        let wait = if reads.waiting.is_empty() { due } else { due.min(Duration::from_millis(10)) };
        let mut changed = false;
        let mut next = inbox.recv_timeout(wait);
        loop {
            match next {
                Ok(Command::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                    if let Err(e) = engine.pin_mut().shutdown() {
                        eprintln!("Could not save progress: {e}");
                    }
                    return;
                }
                Err(RecvTimeoutError::Timeout) => break,
                Ok(Command::FileSpan { id, index, reply }) => {
                    let _ = reply.send(engine.file_span(&id, index).map_err(Into::into));
                }
                Ok(Command::ReadPiece(request)) => reads.add(&mut engine, request),
                Ok(Command::Select(id)) => {
                    selected = id;
                    changed = true;
                }
                Ok(Command::DeleteVideos(paths)) => {
                    changed = true;
                    messages.extend(delete_videos(&mut engine, &paths));
                }
                Ok(command) => {
                    changed = true;
                    if let Command::Remove { id, .. } | Command::Stream { id, .. } | Command::Discard { id, .. } = &command {
                        reads.forget(id);
                    }
                    let folder = match &command {
                        Command::Remove { id, delete_files: true } => engine
                            .statuses()
                            .ok()
                            .and_then(|all| all.iter().find(|t| t.id == *id).and_then(|t| stream_folder(t, streams_dir))),
                        _ => None,
                    };
                    match apply(engine.pin_mut(), command) {
                        Ok(()) => leftovers.extend(folder.map(|f| (Instant::now(), f))),
                        Err(e) => messages.push(e.to_string()),
                    }
                }
            }
            next = inbox.recv_timeout(Duration::ZERO);
        }

        if last_refresh.elapsed() >= REFRESH {
            last_refresh = Instant::now();
            reads.refresh(&mut engine);
        }
        if let Err(e) = engine.pin_mut().poll() {
            messages.push(e.to_string());
        }
        reads.deliver(&mut engine);
        if !changed && last_update.is_some_and(|t| t.elapsed() < TICK) {
            continue;
        }
        last_update = Some(Instant::now());

        leftovers.retain(|(since, folder)| {
            since.elapsed() < Duration::from_secs(1) || (std::fs::remove_dir_all(folder).is_err() && folder.exists())
        });
        match engine.pin_mut().tick() {
            Ok(m) => messages.extend(m),
            Err(e) => messages.push(e.to_string()),
        }
        let mut torrents = engine.statuses().unwrap_or_default();
        torrents.sort_by(|a, b| b.added.cmp(&a.added).then_with(|| a.name.cmp(&b.name)));
        if selected.as_ref().is_some_and(|id| !torrents.iter().any(|t| t.id == *id)) {
            selected = None;
        }
        let files = selected.as_ref().and_then(|id| engine.files(id, false).ok()).unwrap_or_default();

        let stream_files = torrents
            .iter()
            .filter(|t| stream_folder(t, streams_dir).is_some())
            .filter_map(|t| Some((t.id.clone(), engine.files(&t.id, false).ok()?)))
            .collect();

        let mut finished = finished_videos(&engine, &torrents, &mut seen);

        let mut s = shared.lock().unwrap();
        s.finished.append(&mut finished);
        s.port = engine.listen_port().unwrap_or(0);
        s.torrents = torrents;
        s.files_of = selected.clone();
        s.files = files;
        s.stream_files = stream_files;
        s.messages.append(&mut messages);
    }
}

/// What comes with a video and is of no use without it.
fn is_companion(path: &str) -> bool {
    const KINDS: &[&str] = &["ass", "ssa", "srt", "vtt", "sub", "idx", "sup", "ttf", "otf", "nfo", "txt", "url", "md5", "sfv", "jpg", "jpeg", "png"];
    Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| KINDS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Returns what went wrong.
fn delete_videos(engine: &mut cxx::UniquePtr<ffi::Engine>, paths: &[PathBuf]) -> Vec<String> {
    let mut left: HashSet<&PathBuf> = paths.iter().collect();
    let mut problems = Vec::new();
    for t in engine.statuses().unwrap_or_default() {
        let files = engine.files(&t.id, false).unwrap_or_default();
        let (gone, rest): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| paths.contains(&Path::new(&t.save_path).join(&f.path)));
        if gone.is_empty() {
            continue;
        }
        for f in &gone {
            left.remove(&Path::new(&t.save_path).join(&f.path));
        }
        let keep = rest.iter().any(|f| f.size > 0 && (f.wanted || f.done == f.size) && !is_companion(&f.path));
        let result = if keep {
            let discarded = gone.iter().try_for_each(|f| engine.pin_mut().discard_file(&t.id, f.index));
            // That leaves it paused.
            let resumed = if matches!(t.state, State::Paused | State::Error) { Ok(()) } else { engine.pin_mut().resume(&t.id) };
            discarded.and(resumed)
        } else {
            engine.pin_mut().remove(&t.id, true)
        };
        problems.extend(result.err().map(|e| e.to_string()));
    }
    // Their torrents were removed before.
    for path in left {
        if let Err(e) = std::fs::remove_file(path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            problems.push(format!("Could not delete {}: {e}", path.display()));
        }
    }
    problems
}

/// Complete videos in torrents that changed since the last call. `seen` holds what was looked at.
fn finished_videos(
    engine: &ffi::Engine,
    torrents: &[TorrentStatus],
    seen: &mut HashMap<String, (State, i64)>,
) -> Vec<Finished> {
    seen.retain(|id, _| torrents.iter().any(|t| t.id == *id));
    let mut found = Vec::new();
    for t in torrents {
        let now = (t.state, t.done);
        let settled = t.state != State::Downloading && seen.get(&t.id) == Some(&now);
        if t.done == 0 || settled || matches!(t.state, State::Checking | State::FetchingInfo) {
            continue;
        }
        seen.insert(t.id.clone(), now);
        let files = engine.files(&t.id, true).unwrap_or_default();
        found.extend(files.into_iter().filter(|f| f.size > 0 && f.done == f.size && is_video(Path::new(&f.path))).map(
            |f| Finished { path: Path::new(&t.save_path).join(&f.path), group: t.name.clone(), size: f.size as u64 },
        ));
    }
    found
}

fn apply(mut engine: std::pin::Pin<&mut ffi::Engine>, command: Command) -> Result<()> {
    match command {
        Command::AddMagnet { uri, save_path, paused } => {
            engine.add_magnet(&uri, &save_path.to_string_lossy(), paused)?;
        }
        Command::AddFile { data, save_path, paused } => {
            engine.add_file(&data, &save_path.to_string_lossy(), paused)?;
        }
        Command::Pause(id) => engine.pause(&id)?,
        Command::Resume(id) => engine.resume(&id)?,
        Command::Remove { id, delete_files } => engine.remove(&id, delete_files)?,
        Command::SetFileWanted { id, index, wanted } => engine.set_file_wanted(&id, index, wanted)?,
        Command::Discard { id, index } => engine.discard_file(&id, index)?,
        Command::Configure(config) => engine.apply_config(&config)?,
        Command::Stream { data, id, index, save_path } => {
            if let Some(data) = data {
                std::fs::create_dir_all(&save_path)?;
                engine.as_mut().add_file(&data, &save_path.to_string_lossy(), true)?;
            }
            engine.as_mut().start_stream(&id, index)?;
            // Players read the index at the end of the file before showing anything.
            let span = engine.file_span(&id, index)?;
            let piece = |offset: i64| (offset / i64::from(span.piece_length)) as i32;
            let end = span.offset + span.size;
            for p in piece(span.offset.max(end - TAIL))..=piece(end - 1) {
                engine.as_mut().want_piece(&id, p, 0, false)?;
            }
        }
        #[cfg(test)]
        Command::ConnectPeer { id, port } => engine.connect_peer(&id, "127.0.0.1", port)?,
        // Handled by `run`.
        Command::Select(_) | Command::DeleteVideos(_) | Command::FileSpan { .. } | Command::ReadPiece(_) | Command::Shutdown => {}
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use sha1::{Digest, Sha1};

    const PIECE: usize = 16 * 1024;

    pub fn config(stop_ratio: f32) -> EngineConfig {
        EngineConfig {
            listen: "127.0.0.1:0".into(),
            download_limit: 0,
            upload_limit: 0,
            active_downloads: 5,
            stop_ratio,
            discovery: false,
            port_forwarding: false,
        }
    }

    /// Writes two files into `dir/パック` and returns a torrent describing them.
    pub fn make_torrent(dir: &Path) -> Vec<u8> {
        make_named(dir, ["a.bin", "b.bin"], None)
    }

    pub fn make_named(dir: &Path, names: [&str; 2], first: Option<Vec<u8>>) -> Vec<u8> {
        let a = first.unwrap_or_else(|| (0..PIECE * 8).map(|i| (i * 7 % 251) as u8).collect());
        let b: Vec<u8> = (0..PIECE * 4).map(|i| (i * 13 % 241) as u8).collect();
        let root = dir.join("パック");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join(names[0]), &a).unwrap();
        std::fs::write(root.join(names[1]), &b).unwrap();

        let pieces: Vec<u8> = [a.clone(), b.clone()].concat().chunks(PIECE).flat_map(|p| Sha1::digest(p).to_vec()).collect();
        let mut t = format!(
            "d4:infod5:filesld6:lengthi{}e4:pathl{}:{}eed6:lengthi{}e4:pathl{}:{}eee4:name{}:パック12:piece lengthi{PIECE}e6:pieces{}:",
            a.len(), names[0].len(), names[0], b.len(), names[1].len(), names[1], "パック".len(), pieces.len()
        ).into_bytes();
        t.extend(pieces);
        t.extend(b"ee");
        t
    }

    fn wait(engine: &mut cxx::UniquePtr<ffi::Engine>, what: &str, mut done: impl FnMut(&TorrentStatus) -> bool) -> TorrentStatus {
        let start = Instant::now();
        loop {
            engine.pin_mut().tick().unwrap();
            let all = engine.statuses().unwrap();
            if let Some(t) = all.iter().find(|t| done(t)) {
                return t.clone();
            }
            assert!(start.elapsed() < Duration::from_secs(20), "timed out: {what}; {all:?}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn picks_files_downloads_resumes_and_removes() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, dst) = (tmp.path().join("src"), tmp.path().join("保存先"));
        std::fs::create_dir_all(&dst).unwrap();
        let torrent = make_torrent(&src);
        let state = tmp.path().join("state");
        let state = state.to_str().unwrap();

        let mut seeder = ffi::new_engine(tmp.path().join("seed").to_str().unwrap(), &config(-1.0)).unwrap();
        let id = seeder.pin_mut().add_file(&torrent, src.to_str().unwrap(), false).unwrap();
        wait(&mut seeder, "seeder ready", |t| t.state == State::Seeding);
        let port = seeder.listen_port().unwrap();
        assert_ne!(port, 0);

        // Added paused, so nothing arrives before the files are chosen.
        let mut leech = ffi::new_engine(state, &config(-1.0)).unwrap();
        leech.pin_mut().add_file(&torrent, dst.to_str().unwrap(), true).unwrap();
        assert!(leech.pin_mut().add_file(&torrent, dst.to_str().unwrap(), true).is_err(), "duplicate");
        wait(&mut leech, "paused", |t| t.state == State::Paused);
        let files = leech.files(&id, true).unwrap();
        assert_eq!(files.len(), 2);
        leech.pin_mut().set_file_wanted(&id, 1, false).unwrap();
        leech.pin_mut().resume(&id).unwrap();
        wait(&mut leech, "downloading", |t| t.state == State::Downloading);
        leech.pin_mut().connect_peer(&id, "127.0.0.1", port).unwrap();
        wait(&mut leech, "first file done", |t| t.state == State::Seeding && t.progress == 1.0);
        let one = dst.join("パック").join("a.bin");
        leech.pin_mut().shutdown().unwrap();
        drop(leech);
        assert_eq!(std::fs::read(&one).unwrap(), std::fs::read(src.join("パック/a.bin")).unwrap());
        assert!(!dst.join("パック/b.bin").exists());

        // After a restart it remembers the torrent, its progress and the skipped file.
        let mut leech = ffi::new_engine(state, &config(-1.0)).unwrap();
        let t = wait(&mut leech, "restored", |t| t.state == State::Seeding);
        assert_eq!((t.id.as_str(), t.name.as_str()), (id.as_str(), "パック"));
        let files = leech.files(&id, true).unwrap();
        assert!(files[0].wanted && files[0].done == files[0].size && !files[1].wanted);

        // Now fetch the second file too.
        leech.pin_mut().set_file_wanted(&id, 1, true).unwrap();
        wait(&mut leech, "downloading again", |t| t.state == State::Downloading);
        leech.pin_mut().connect_peer(&id, "127.0.0.1", port).unwrap();
        wait(&mut leech, "all done", |t| t.state == State::Seeding && t.done == (PIECE * 12) as i64);

        // Removing keeps the files and does not come back after a restart.
        leech.pin_mut().remove(&id, false).unwrap();
        leech.pin_mut().tick().unwrap();
        leech.pin_mut().shutdown().unwrap();
        drop(leech);
        assert!(one.exists() && dst.join("パック/b.bin").exists());
        let leech = ffi::new_engine(state, &config(-1.0)).unwrap();
        assert!(leech.statuses().unwrap().is_empty());
    }

    #[test]
    fn reports_only_complete_videos() {
        let tmp = tempfile::tempdir().unwrap();
        let mut torrent = make_torrent(tmp.path());
        let at = torrent.windows(5).position(|w| w == b"a.bin").unwrap();
        torrent[at..at + 5].copy_from_slice(b"a.mkv");
        let root = tmp.path().join("パック");
        std::fs::rename(root.join("a.bin"), root.join("a.mkv")).unwrap();
        let engine = EngineHandle::start(&tmp.path().join("state"), &tmp.path().join("streaming"), config(-1.0)).unwrap();
        engine.send(Command::AddFile { data: torrent, save_path: tmp.path().into(), paused: false });
        let mut found = Vec::new();
        for _ in 0..100 {
            found.extend(engine.snapshot().finished);
            if !found.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        std::thread::sleep(Duration::from_millis(1200));
        found.extend(engine.snapshot().finished);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].path, root.join("a.mkv"));
        assert!(found[0].path.is_file());
    }

    #[test]
    fn ratio_rule_stops_seeding_unless_started_by_hand() {
        let tmp = tempfile::tempdir().unwrap();
        let torrent = make_torrent(tmp.path());
        let mut e = ffi::new_engine(tmp.path().join("state").to_str().unwrap(), &config(0.0)).unwrap();
        let id = e.pin_mut().add_file(&torrent, tmp.path().to_str().unwrap(), false).unwrap();
        wait(&mut e, "stopped", |t| t.state == State::Finished);
        e.pin_mut().resume(&id).unwrap();
        wait(&mut e, "seeding by hand", |t| t.state == State::Seeding);
        for _ in 0..10 {
            e.pin_mut().tick().unwrap();
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(e.statuses().unwrap()[0].state, State::Seeding);
    }

    #[test]
    fn bad_input_is_an_error_not_a_crash() {
        let tmp = tempfile::tempdir().unwrap();
        let mut e = ffi::new_engine(tmp.path().to_str().unwrap(), &config(-1.0)).unwrap();
        assert!(e.pin_mut().add_magnet("magnet:?nope", ".", false).is_err());
        assert!(e.pin_mut().add_file(b"<html>", ".", false).is_err());
        assert!(e.pin_mut().pause("missing").is_err());
        e.pin_mut().add_magnet("magnet:?xt=urn:btih:45008e48c8800b7d7643337b2e70a634e4c69f6a&dn=Test", ".", false).unwrap();
        wait(&mut e, "magnet waits for info", |t| t.state == State::FetchingInfo && t.name == "Test");
        let start = Instant::now();
        e.pin_mut().shutdown().unwrap();
        assert!(start.elapsed() < Duration::from_secs(5), "closing must not wait for a magnet link");
    }
}
