mod anime;
mod cinema;
mod following;
mod past;
mod presence;
#[cfg(test)]
mod preview;
mod profile;
mod storage;
mod sync;
mod updates;
mod upnext;
mod watch;
pub mod window;

use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use anyhow::Result;
use eframe::egui::{self, Align, Color32, Key, Layout, ProgressBar, RichText, Sense, Ui};
use egui_extras::{Column, TableBuilder};

use crate::account::{Account, Watched};
use crate::anilist::{self, Show, Shows, Update};
use crate::discord::Discord;
use crate::engine::{Command, EngineHandle, FileEntry, Snapshot, State, TorrentInfo, TorrentStatus, read_torrent};
use crate::follow::{Follows, QUALITIES, quality_text};
use crate::history::{self, History};
use crate::library::{Finished, Library, StreamSource, Video, is_video, natural};
use crate::nyaa::{self, CATEGORIES, Client, FILTERS, Release};
use crate::player::{self, Item, Progress};
use crate::profile::Profile;
use crate::settings::Settings;
use crate::skip;
use crate::stream::Server;
use crate::theme::{self, Button, button, checkbox, colors, column, panel, section};
use crate::titles;
use crate::wanted::Wanted;

const ROW: f32 = 34.0;
const TABLE_ROW: f32 = 42.0;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Anime,
    Search,
    Downloads,
    Watch,
    Profile,
    Settings,
}

#[derive(Clone, Copy, PartialEq)]
enum SortBy {
    Title,
    Size,
    Date,
    Seeders,
    Leechers,
}

/// Results of work done off the window's thread.
enum Event {
    /// `query` is the one that was used, and `page` the same search on the website.
    Found { request: u64, query: String, page: String, result: Result<Found> },
    /// `search` is empty for the shows that are on now.
    Anime { search: String, page: u32, result: Result<(Vec<Show>, bool)> },
    Checked(following::Checked),
    /// For the window where you choose how to follow a show.
    ReleasesOf { request: u64, result: Result<Vec<Release>> },
    Fetched { hash: String, title: String, paused: bool, save_path: PathBuf, result: Result<Vec<u8>> },
    PickedTorrents(Vec<PathBuf>),
    PickedFolder(PathBuf),
    Played(Progress),
    PlayFailed(String),
    Update(updates::News),
    StreamReady { hash: String, title: String, result: Result<(Vec<u8>, TorrentInfo)> },
    Measured(storage::Usage),
    StreamClosed { path: PathBuf, problem: Option<String> },
    LookedUp { key: String, result: Result<Option<Show>> },
    Songs { path: PathBuf, parts: Vec<skip::Part> },
    /// The release to stream next, or `None` if none was a sure match.
    NextFound { request: u64, result: Result<Option<Release>> },
    Refreshed { ids: Vec<i64>, result: Result<Vec<Show>> },
    GotPicture { of: (i64, Art), texture: Option<egui::TextureHandle> },
    FixFound { text: String, result: Result<Vec<Show>> },
    /// The name of the account and its code.
    SignedIn(Result<(String, String)>),
    Profile { token: String, result: Result<Box<Profile>> },
    Sent { item: Watched, title: String, result: Result<Update> },
}

/// The answer to a search.
struct Found {
    releases: Vec<Release>,
    wanted: Wanted,
    /// Whether Nyaa may have more than it sent.
    cut: bool,
}

/// One show on the Watch page.
struct Shelf {
    id: String,
    title: String,
    show: Option<Show>,
    /// The names in file names that led here, for correcting a wrong match.
    keys: Vec<String>,
    /// With the episode number, if known.
    videos: Vec<(Video, Option<u32>)>,
    /// For streams, the one played last.
    latest: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Art {
    Cover,
    Banner,
    /// These two are of an account, not of a show.
    Avatar,
    ProfileBanner,
}

enum Picture {
    Loading,
    Ready(egui::TextureHandle),
    Missing,
}

/// The window for choosing the right show by hand.
struct Fix {
    keys: Vec<String>,
    text: String,
    searching: bool,
    found: Option<std::result::Result<Vec<Show>, String>>,
}

impl Fix {
    fn new(shelf: &Shelf) -> Self {
        let read = shelf.videos.first().and_then(|(v, _)| titles::guess(v).titles.into_iter().next());
        let text = read.unwrap_or_else(|| shelf.title.clone());
        Self { keys: shelf.keys.clone(), text, searching: false, found: None }
    }
}

/// A torrent with several videos, while you choose which one to stream.
struct Pack {
    id: String,
    name: String,
    data: Vec<u8>,
    videos: Vec<FileEntry>,
}

#[derive(Clone, Copy, PartialEq)]
enum Choice {
    Stream,
    Download,
    ChooseFiles,
}

/// Season, episode and group as typed; empty means any.
#[derive(Default)]
struct WantedFields {
    season: String,
    episode: String,
    complete: bool,
    group: String,
    /// 0 for any.
    quality: u32,
}

impl WantedFields {
    fn read(&self) -> Wanted {
        let episode = self.episode.parse().ok().filter(|_| !self.complete);
        Wanted {
            season: self.season.parse().ok(),
            episode,
            complete: self.complete,
            group: self.group.trim().to_owned(),
            quality: self.quality,
        }
    }
}

struct Message {
    text: String,
    error: bool,
}

pub struct App {
    // Dropped on exit, which saves progress.
    engine: EngineHandle,
    client: Arc<Client>,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    view: Snapshot,
    tab: Tab,
    message: Option<Message>,

    query: String,
    category: usize,
    filter: usize,
    wanted: WantedFields,
    request: u64,
    searching: bool,
    /// What was in the search box when the search started.
    asked: String,
    results: Option<Found>,
    /// Where the website shows the results.
    results_page: String,
    anime: anime::Anime,
    follows: Follows,
    following: following::Following,
    sort: (SortBy, bool),
    /// Info hashes whose torrent file is being fetched.
    fetching: HashSet<String>,

    magnet: String,
    selected: Option<String>,
    removing: Option<Removal>,

    library: Library,
    /// The library as shown, refreshed now and then because it checks the disk.
    shelf: Vec<Shelf>,
    shelf_read: Option<Instant>,
    hide_watched: Cell<bool>,
    /// The show whose page is open, by `Shelf::id`.
    open: Option<String>,
    history: History,
    /// Whether the Watch page shows the history instead of the library.
    show_history: bool,
    clearing: bool,

    account: Account,
    sync: sync::Sync,
    profile: profile::Page,
    anilist: Arc<anilist::Client>,
    shows: Shows,
    /// One lookup at a time; AniList limits requests.
    looking_up: bool,
    lookup_problem: Option<(String, Instant)>,
    art: HashMap<(i64, Art), Picture>,
    posters_dir: PathBuf,
    fix: Option<Fix>,
    mpv: Option<PathBuf>,
    /// Unknown until the first frame.
    place: Option<window::Place>,

    server: Server,
    streams_dir: PathBuf,
    /// Streamed torrents; `view.torrents` holds only the ordinary ones.
    streams: Vec<TorrentStatus>,
    playing: HashSet<PathBuf>,
    /// The app's window, where a video can be shown in it.
    stage: Option<isize>,
    /// The video being watched in the app.
    cinema: Option<cinema::Cinema>,
    /// Those that mpv is still closing.
    leaving: Vec<cinema::Cinema>,
    /// What to go on with once this video is closed.
    after: Option<(PathBuf, upnext::Next)>,
    coming: Option<upnext::Coming>,
    next_request: u64,
    discord: Discord,
    /// What the Discord status is about.
    watching: Option<presence::Watching>,
    updates: updates::Updates,
    storage: storage::Storage,
    pack: Option<Pack>,
    /// Whether watched streams left over from last time were cleaned up.
    tidied: bool,

    settings_path: PathBuf,
    settings: Settings,
    draft: Settings,
}

struct Removal {
    id: String,
    name: String,
    delete_files: bool,
}

impl App {
    pub fn new(ctx: &egui::Context, dir: &Path) -> Result<Self> {
        let settings_path = dir.join("settings.json");
        let (settings, problem) = Settings::load(&settings_path);
        theme::apply(ctx, &settings.theme);
        let (mut library, library_problem) = Library::load(dir.join("library.json"));
        let (account, account_problem) = Account::load(dir.join("account.json"));
        let (history, history_problem) = History::load(dir.join("history.json"), library.watched());
        let (follows, follows_problem) = Follows::load(dir.join("follows.json"));
        let problem = problem.or(library_problem).or(account_problem).or(history_problem).or(follows_problem);
        let streams_dir = dir.join("streaming");
        let engine = EngineHandle::start(&dir.join("torrents"), &streams_dir, settings.engine_config())?;
        let server = Server::start(engine.commands())?;
        // Forget streams whose files are gone.
        for v in library.streams().cloned().collect::<Vec<_>>() {
            let folder_exists = v.path.ancestors().any(|p| p.parent() == Some(&streams_dir) && p.exists());
            if !folder_exists {
                library.remove(&v.path);
            }
        }
        if library.date_streams() {
            library.save()?;
        }
        let (tx, rx) = channel();
        Ok(Self {
            engine,
            client: Arc::new(Client::new()),
            tx,
            rx,
            view: Snapshot::default(),
            tab: Tab::Anime,
            message: problem.map(|text| Message { text, error: true }),
            query: String::new(),
            category: 0,
            filter: 0,
            wanted: Default::default(),
            request: 0,
            searching: false,
            asked: String::new(),
            results: None,
            results_page: String::new(),
            anime: Default::default(),
            follows,
            following: Default::default(),
            sort: (SortBy::Date, true),
            fetching: HashSet::new(),
            magnet: String::new(),
            selected: None,
            removing: None,
            library,
            shelf: Vec::new(),
            shelf_read: None,
            hide_watched: Cell::new(false),
            open: None,
            history,
            show_history: false,
            clearing: false,
            account,
            sync: Default::default(),
            profile: Default::default(),
            anilist: Arc::new(anilist::Client::new()),
            shows: Shows::load(dir.join("shows.json")),
            looking_up: false,
            lookup_problem: None,
            art: HashMap::new(),
            posters_dir: dir.join("posters"),
            fix: None,
            mpv: player::find_mpv(),
            place: None,
            server,
            streams_dir,
            streams: Vec::new(),
            playing: HashSet::new(),
            stage: None,
            cinema: None,
            leaving: Vec::new(),
            after: None,
            coming: None,
            next_request: 0,
            discord: Discord::new(),
            watching: None,
            updates: updates::Updates::new(),
            storage: Default::default(),
            pack: None,
            tidied: false,
            settings_path,
            draft: settings.clone(),
            settings,
        })
    }

    fn info(&mut self, text: impl Into<String>) {
        self.message = Some(Message { text: text.into(), error: false });
    }

    fn error(&mut self, text: impl Into<String>) {
        self.message = Some(Message { text: text.into(), error: true });
    }

    /// Runs `work` on another thread and wakes the window when it is done.
    fn spawn(&self, ctx: &egui::Context, work: impl FnOnce() -> Option<Event> + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            if let Some(event) = work() {
                let _ = tx.send(event);
                ctx.request_repaint();
            }
        });
    }

    fn search(&mut self, ctx: &egui::Context) {
        self.search_for(ctx, vec![self.query.trim().to_owned()]);
    }

    /// Tries the queries in turn until one finds something.
    fn search_for(&mut self, ctx: &egui::Context, queries: Vec<String>) {
        self.request += 1;
        self.searching = true;
        self.asked = self.query.clone();
        self.message = None;
        let (request, client, wanted) = (self.request, self.client.clone(), self.wanted.read());
        let (category, filter) = (CATEGORIES[self.category].0, FILTERS[self.filter].0);
        self.spawn(ctx, move || {
            let mut found = None;
            for query in queries {
                let page = nyaa::page_url(&wanted.queries(&query)[0], category, filter);
                let result = find(&client, &query, category, filter, &wanted);
                let nothing = result.as_ref().is_ok_and(|f| f.releases.is_empty());
                // If none finds anything, the first one is the best to show.
                if !nothing || found.is_none() {
                    found = Some(Event::Found { request, page, query, result });
                }
                if !nothing {
                    break;
                }
            }
            found
        });
    }

    fn fetch(&mut self, ctx: &egui::Context, release: Release, paused: bool) {
        let Some(save_path) = self.download_dir() else { return };
        self.fetching.insert(release.info_hash.clone());
        let client = self.client.clone();
        self.spawn(ctx, move || {
            let result = client.torrent_file(&release);
            Some(Event::Fetched { hash: release.info_hash, title: release.title, paused, save_path, result })
        });
    }

    fn fetch_stream(&mut self, ctx: &egui::Context, release: Release) {
        if self.mpv.is_none() {
            return self.error("Streaming needs the mpv player. Install it from mpv.io, then restart this app.");
        }
        self.message = None;
        self.fetching.insert(release.info_hash.clone());
        let client = self.client.clone();
        self.spawn(ctx, move || {
            let result = client.torrent_file(&release).and_then(|data| {
                let info = read_torrent(&data)?;
                Ok((data, info))
            });
            Some(Event::StreamReady { hash: release.info_hash, title: release.title, result })
        });
    }

    /// Adds the torrent and lists the video. Returns the video's path.
    fn begin_stream(&mut self, id: &str, name: &str, data: Vec<u8>, file: &FileEntry) -> PathBuf {
        // A fresh folder each time, so nothing collides with files still being deleted.
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let save_path = self.streams_dir.join(format!("{id}-{}", now.as_millis()));
        let path = save_path.join(&file.path);
        self.engine.send(Command::Stream { data: Some(data), id: id.into(), index: file.index, save_path });
        self.library.add_stream(
            Finished { path: path.clone(), group: name.into(), size: file.size as u64 },
            StreamSource { torrent: id.into(), index: file.index },
        );
        self.library_changed();
        self.tab = Tab::Watch;
        self.open = Some(stream_page(id));
        path
    }

    fn play_stream(&mut self, ctx: &egui::Context, path: &Path) {
        let Some(video) = self.library.get(path).cloned() else { return };
        let (Some(source), Some(mpv)) = (video.stream.clone(), self.mpv.clone()) else {
            return self.error("Streaming needs the mpv player. Install it from mpv.io, then restart this app.");
        };
        // One at a time per torrent, because each one takes over the download.
        if self.is_playing(&source.torrent) {
            return;
        }
        self.playing.insert(path.to_owned());
        self.coming = None;
        self.message = None;
        self.library.touch(path);
        self.library_changed();
        // It was paused when the player closed.
        self.engine.send(Command::Stream { data: None, id: source.torrent.clone(), index: source.index, save_path: PathBuf::new() });
        let url = self.server.url(&source.torrent, source.index);
        let item = Item { path: path.to_owned(), url: Some(url), start: video.resume_at() };
        let (tx, wake) = (self.tx.clone(), ctx.clone());
        let seat = self.take_seat(ctx, Some(path.to_owned()));
        self.spawn(ctx, move || {
            let path = item.path.clone();
            let result = play_in(seat, &mpv, &[item], 0, |p| {
                let _ = tx.send(Event::Played(p));
                wake.request_repaint();
            });
            Some(Event::StreamClosed { path, problem: result.err().map(|e| format!("{e:#}")) })
        });
    }

    fn is_playing(&self, torrent: &str) -> bool {
        let of_torrent = |v: &Video| v.stream.as_ref().is_some_and(|s| s.torrent == torrent);
        self.playing.iter().any(|p| self.library.get(p).is_some_and(of_torrent))
    }

    /// Streams any video of a torrent that is already here, listing it if it is new.
    fn stream_video(&mut self, ctx: &egui::Context, video: Video) {
        let Some(source) = video.stream else { return };
        if self.library.get(&video.path).is_none() {
            self.library.add_stream(Finished { path: video.path.clone(), group: video.group, size: video.size }, source);
        }
        let need = video.size.saturating_sub(crate::storage::on_disk(&video.path));
        let name = video.path.file_name().unwrap_or_default().to_string_lossy();
        self.if_it_fits(ctx, &name, &self.streams_dir.clone(), need, storage::Then::Play(video.path.clone()));
    }

    /// Every video of a streamed torrent, whether or not it was started.
    fn stream_videos(&self, t: &TorrentStatus) -> Vec<Video> {
        let files = self.view.stream_files.get(&t.id).map_or(&[][..], |f| f);
        let mut videos: Vec<Video> = files
            .iter()
            .filter(|f| f.size > 0 && is_video(Path::new(&f.path)))
            .map(|f| {
                let path = Path::new(&t.save_path).join(&f.path);
                self.library.get(&path).cloned().unwrap_or_else(|| Video {
                    path,
                    group: t.name.clone(),
                    size: f.size as u64,
                    stream: Some(StreamSource { torrent: t.id.clone(), index: f.index }),
                    ..Default::default()
                })
            })
            .collect();
        videos.sort_by(|a, b| natural(&a.path.to_string_lossy(), &b.path.to_string_lossy()));
        videos
    }

    /// How much of a streamed video has arrived, from 0 to 1.
    fn loaded(&self, video: &Video) -> f32 {
        let file = video.stream.as_ref().and_then(|s| self.view.stream_files.get(&s.torrent)?.iter().find(|f| f.index == s.index));
        file.map_or(0.0, |f| (f.done as f64 / f.size.max(1) as f64) as f32)
    }

    /// Deletes the watched videos of a stream. It stays listed, to go on with another episode.
    fn tidy_stream(&mut self, torrent: &str) {
        let Some(t) = self.streams.iter().find(|t| t.id == torrent) else { return };
        for v in self.stream_videos(t).iter().filter(|v| v.watched && v.path.exists()) {
            if let Some(s) = &v.stream {
                self.engine.send(Command::Discard { id: torrent.into(), index: s.index });
            }
        }
    }

    fn stream_from_pack(&mut self, ctx: &egui::Context, index: i32) {
        let Some(pack) = self.pack.take() else { return };
        let Some(file) = pack.videos.iter().find(|f| f.index == index) else { return };
        let file = file.clone();
        self.start_stream(ctx, pack.id, pack.name, pack.data, file);
    }

    fn start_stream(&mut self, ctx: &egui::Context, id: String, name: String, data: Vec<u8>, file: FileEntry) {
        let (title, need) = (file_name(&file.path).to_owned(), file.size as u64);
        self.if_it_fits(ctx, &title, &self.streams_dir.clone(), need, storage::Then::Stream { id, name, data, file });
    }

    fn stream_ready(&mut self, ctx: &egui::Context, data: Vec<u8>, info: TorrentInfo) {
        let mut videos: Vec<FileEntry> =
            info.files.into_iter().filter(|f| f.size > 0 && is_video(Path::new(&f.path))).collect();
        videos.sort_by(|a, b| natural(&a.path, &b.path));
        match &videos[..] {
            [] => self.error(format!("{} has no video that can be streamed. You can still download it.", info.name)),
            [only] => self.start_stream(ctx, info.id, info.name, data, only.clone()),
            _ => self.pack = Some(Pack { id: info.id, name: info.name, data, videos }),
        }
    }

    /// Watched to the end: delete the file. Otherwise keep it, but stop using the network.
    fn stream_closed(&mut self, path: &Path, problem: Option<String>) {
        self.playing.remove(path);
        let Some(video) = self.library.get(path).cloned() else { return };
        let Some(source) = video.stream.clone() else { return };
        if !video.watched {
            self.engine.send(Command::Pause(source.torrent));
            if let Some(text) = problem {
                self.error(text);
            }
            return;
        }
        self.engine.send(Command::Pause(source.torrent.clone()));
        self.tidy_stream(&source.torrent);
        self.info(format!("Finished {}. Its temporary file is deleted.", video.name()));
    }

    /// Deletes one episode; the rest of its torrent stays, if there is more.
    fn delete_episode(&mut self, video: &Video) {
        let Some(source) = video.stream.as_ref().filter(|s| !self.is_playing(&s.torrent)) else { return };
        if self.streams.iter().find(|t| t.id == source.torrent).is_some_and(|t| self.stream_videos(t).len() == 1) {
            return self.delete_stream(&source.torrent);
        }
        self.library.remove(&video.path);
        self.library_changed();
        self.engine.send(Command::Discard { id: source.torrent.clone(), index: source.index });
    }

    fn delete_stream(&mut self, torrent: &str) {
        let of_torrent = |v: &&Video| v.stream.as_ref().is_some_and(|s| s.torrent == torrent);
        for path in self.library.streams().filter(of_torrent).map(|v| v.path.clone()).collect::<Vec<_>>() {
            self.library.remove(&path);
        }
        self.engine.send(Command::Remove { id: torrent.into(), delete_files: true });
        self.library_changed();
    }

    fn pick_dialog(&mut self, ctx: &egui::Context) {
        let Some(pack) = &self.pack else { return };
        let (mut chosen, mut close) = (None, false);
        let modal = theme::modal(ctx, "pick").show(ctx, |ui| {
            ui.set_width(640.0);
            ui.heading("Which video do you want to stream?");
            ui.label(&pack.name);
            ui.weak("You can stream the others from its page on the Watch tab.");
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(320.0).show_rows(ui, ROW, pack.videos.len(), |ui, range| {
                for f in &pack.videos[range] {
                    ui.horizontal(|ui| {
                        ui.add_sized([80.0, 32.0], egui::Label::new(size(f.size)));
                        if ui.add(Button::new(file_name(&f.path)).truncate()).clicked() {
                            chosen = Some(f.index);
                        }
                    });
                }
            });
            ui.add_space(8.0);
            close = button(ui, "Close").clicked();
        });
        close |= modal.should_close();
        if let Some(index) = chosen {
            self.stream_from_pack(ctx, index);
        } else if close {
            self.pack = None;
        }
    }

    fn download_dir(&mut self) -> Option<PathBuf> {
        let dir = self.settings.download_dir.clone();
        match std::fs::create_dir_all(&dir) {
            Ok(()) => Some(dir),
            Err(e) => {
                self.error(format!("Cannot use the download folder {}: {e}", dir.display()));
                None
            }
        }
    }

    fn add_magnet(&mut self) {
        let uri = self.magnet.trim().to_owned();
        if !uri.starts_with("magnet:") {
            self.error("That is not a magnet link. It should start with \"magnet:\".");
        } else if let Some(save_path) = self.download_dir() {
            self.message = None;
            self.engine.send(Command::AddMagnet { uri, save_path, paused: false });
            self.magnet.clear();
        }
    }

    fn select(&mut self, id: Option<String>) {
        self.selected = id.clone();
        self.engine.send(Command::Select(id));
    }

    fn handle_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                // Ignore answers to searches that were replaced by a newer one.
                Event::Found { request, query, page, result } if request == self.request => {
                    self.searching = false;
                    match result {
                        Ok(found) => {
                            if self.query == self.asked {
                                self.query = query; // unless you typed something else meanwhile
                            }
                            self.results_page = page;
                            self.results = Some(found);
                            self.sort_results();
                        }
                        Err(e) => self.error(format!("Search failed: {e:#}")),
                    }
                }
                Event::Found { .. } => {}
                Event::Anime { search, page, result } => self.anime_arrived(&search, page, result),
                Event::Checked(checked) => self.follows_checked(ctx, checked),
                Event::ReleasesOf { request, result } => self.releases_arrived(request, result),
                Event::Fetched { hash, title, paused, save_path, result } => {
                    self.fetching.remove(&hash);
                    match result {
                        Ok(data) if paused => {
                            self.took(&hash);
                            self.engine.send(Command::AddFile { data, save_path, paused });
                            self.tab = Tab::Downloads;
                            self.select(Some(hash));
                            self.info("Untick the files you don't want, then press Start.");
                        }
                        Ok(data) => self.add_if_it_fits(ctx, title, data, save_path),
                        Err(e) => self.error(format!("Could not get {title}: {e:#}")),
                    }
                }
                Event::PickedTorrents(paths) => {
                    let Some(save_path) = self.download_dir() else { continue };
                    for path in paths {
                        match std::fs::read(&path) {
                            Ok(data) => {
                                let title = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                                self.add_if_it_fits(ctx, title, data, save_path.clone());
                            }
                            Err(e) => self.error(format!("Could not read {}: {e}", path.display())),
                        }
                    }
                }
                Event::PickedFolder(path) => self.draft.download_dir = path,
                Event::Played(p) => {
                    self.now_watching(&p);
                    let watched = |app: &Self| app.library.get(&p.path).is_some_and(|v| v.watched);
                    let before = watched(self);
                    self.library.set_progress(&p.path, p.position, p.duration, p.ended);
                    self.library_changed();
                    if watched(self) && !before {
                        self.finished_watching(&p.path);
                    }
                }
                Event::PlayFailed(text) => self.error(text),
                Event::Update(news) => self.update_news(ctx, news),
                Event::StreamReady { hash, title, result } => {
                    self.fetching.remove(&hash);
                    self.coming = None;
                    match result {
                        Ok((data, info)) => {
                            self.took(&hash);
                            self.stream_ready(ctx, data, info);
                        }
                        Err(e) => self.error(format!("Could not get {title}: {e:#}")),
                    }
                }
                Event::Measured(usage) => self.measured(usage),
                Event::StreamClosed { path, problem } => {
                    self.stream_closed(&path, problem);
                    if let Some((_, next)) = self.after.take_if(|(of, _)| *of == path) {
                        self.play_next(ctx, next);
                    }
                }
                Event::NextFound { request, result } => self.next_found(ctx, request, result),
                Event::LookedUp { key, result } => {
                    self.looking_up = false;
                    match result {
                        Ok(show) => {
                            self.lookup_problem = None;
                            self.set_show(&[key], show, false);
                        }
                        Err(e) => self.lookup_problem = Some((format!("{e:#}"), Instant::now())),
                    }
                }
                Event::Songs { path, parts } => self.songs_found(path, parts),
                Event::Refreshed { ids, result } => {
                    self.looking_up = false;
                    match result {
                        Ok(shows) => {
                            if let Err(e) = self.shows.refresh(&ids, shows) {
                                self.error(format!("{e:#}"));
                            }
                            self.shelf_read = None;
                        }
                        Err(e) => self.lookup_problem = Some((format!("{e:#}"), Instant::now())),
                    }
                }
                Event::GotPicture { of, texture } => {
                    self.art.insert(of, texture.map_or(Picture::Missing, Picture::Ready));
                }
                Event::SignedIn(result) => self.signed_in(result),
                Event::Profile { token, result } => self.profile_arrived(&token, result),
                Event::Sent { item, title, result } => self.sent(&item, &title, result),
                Event::FixFound { text, result } => {
                    if let Some(fix) = self.fix.as_mut().filter(|f| f.text == text) {
                        fix.searching = false;
                        fix.found = Some(result.map_err(|e| format!("{e:#}")));
                    }
                }
            }
        }
        self.view = self.engine.snapshot();
        let dir = self.streams_dir.clone();
        let is_stream = |t: &TorrentStatus| Path::new(&t.save_path).parent() == Some(&dir);
        (self.streams, self.view.torrents) = std::mem::take(&mut self.view.torrents).into_iter().partition(is_stream);
        if !self.tidied && !self.streams.is_empty() {
            // The app may have been closed before it could tidy up a finished stream.
            self.tidied = true;
            for t in self.streams.clone() {
                if self.view.stream_files.contains_key(&t.id) {
                    self.tidy_stream(&t.id);
                }
            }
        }
        self.expire_streams();
        let mut finished = std::mem::take(&mut self.view.finished);
        finished.retain(|f| !f.path.starts_with(&dir));
        if self.library.add(finished) {
            self.library_changed();
        }
        if let Some(text) = self.view.messages.pop() {
            self.error(text);
        }
    }

    fn library_changed(&mut self) {
        self.shelf_read = None;
        if let Err(e) = self.library.save() {
            self.error(format!("{e:#}"));
        }
    }

    /// Plays the path at `start`; mpv then carries on with the ones after it.
    fn play(&mut self, ctx: &egui::Context, paths: &[PathBuf], start: usize) {
        let Some(first) = paths.get(start) else { return };
        if !first.is_file() {
            return self.error(format!("{} is no longer there", first.display()));
        }
        self.coming = None;
        self.message = None;
        let Some(mpv) = self.mpv.clone().filter(|_| !self.settings.default_player) else {
            if let Err(e) = opener::open(first) {
                self.error(format!("Could not open the video: {e}"));
            }
            return;
        };
        let items: Vec<Item> = paths
            .iter()
            .map(|p| Item { path: p.clone(), url: None, start: self.library.get(p).and_then(Video::resume_at) })
            .collect();
        let (tx, wake) = (self.tx.clone(), ctx.clone());
        let seat = self.take_seat(ctx, None);
        self.spawn(ctx, move || {
            let result = play_in(seat, &mpv, &items, start, |p| {
                let _ = tx.send(Event::Played(p));
                wake.request_repaint();
            });
            result.err().map(|e| Event::PlayFailed(format!("{e:#}")))
        });
    }

    /// Regroups the library by show, and asks AniList about names it has not seen yet.
    fn refresh_shelf(&mut self, ctx: &egui::Context) {
        if self.shelf_read.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
            return;
        }
        self.shelf_read = Some(Instant::now());
        let mut unknown: Option<(String, titles::Guess)> = None;
        let mut shelf: Vec<Shelf> = Vec::new();
        let streams = self.library.streams().map(|v| (None, v.clone())).collect::<Vec<_>>();
        let kept = self.library.groups().into_iter().flat_map(|(g, videos)| videos.into_iter().map(move |v| (Some(g.clone()), v)));
        for (group, video) in kept.chain(streams) {
            let guess = titles::guess(&video);
            let key = guess.key();
            let show = key.as_deref().filter(|_| self.settings.anilist).and_then(|k| self.shows.get(k)).cloned();
            if let Some(key) = &key
                && unknown.is_none()
                && self.shows.needs_lookup(key)
            {
                unknown = Some((key.clone(), guess.clone()));
            }
            // Streams are listed separately; they only need the lookup.
            let Some(group) = group else { continue };
            let id = show.as_ref().map_or_else(|| format!("group {group}"), |s| format!("show {}", s.id));
            let at = shelf.iter().position(|s| s.id == id).unwrap_or_else(|| {
                let title = show.as_ref().map_or(group, |s| s.title().to_owned());
                shelf.push(Shelf { id, title, show, keys: Vec::new(), videos: Vec::new(), latest: None });
                shelf.len() - 1
            });
            if let Some(key) = key.filter(|k| !shelf[at].keys.contains(k)) {
                shelf[at].keys.push(key);
            }
            shelf[at].videos.push((video, guess.episode));
        }
        for s in shelf.iter_mut().filter(|s| s.show.is_some()) {
            watch::by_episode(&mut s.videos);
        }
        self.shelf = shelf;

        if !self.settings.anilist {
            return;
        }
        let waiting = self.lookup_problem.as_ref().is_some_and(|(_, at)| at.elapsed() < Duration::from_secs(90));
        if !self.looking_up && !waiting {
            let client = self.anilist.clone();
            let outdated = self.shows.outdated();
            if let Some((key, guess)) = unknown.or_else(|| self.unknown_watched()).or_else(|| self.unknown_past()) {
                self.looking_up = true;
                self.spawn(ctx, move || Some(Event::LookedUp { key, result: client.find(&guess) }));
            } else if !outdated.is_empty() {
                self.looking_up = true;
                self.spawn(ctx, move || {
                    let result = client.by_id(&outdated);
                    Some(Event::Refreshed { ids: outdated, result })
                });
            }
        }
        let streamed = self.streams.iter().filter_map(|t| self.stream_shelf(t).show);
        let shows: Vec<Show> = self.shelf.iter().filter_map(|s| s.show.clone()).chain(streamed).collect();
        for show in shows {
            self.load_art(ctx, &show, Art::Cover);
        }
    }

    /// Loads a picture once; later calls do nothing.
    fn load_art(&mut self, ctx: &egui::Context, show: &Show, art: Art) {
        let of = (show.id, art);
        let (url, name) = match art {
            Art::Cover => (&show.poster, show.id.to_string()),
            _ => (&show.banner, format!("{}-banner", show.id)),
        };
        self.load_picture(ctx, of, url, name);
    }

    /// The same for any picture; `name` is that of the file it is kept in.
    fn load_picture(&mut self, ctx: &egui::Context, of: (i64, Art), url: &str, name: String) {
        if url.is_empty() || self.art.contains_key(&of) {
            return;
        }
        self.art.insert(of, Picture::Loading);
        let url = url.to_owned();
        let (client, file, textures) = (self.anilist.clone(), self.posters_dir.join(&name), ctx.clone());
        self.spawn(ctx, move || {
            let image = client.picture(&url, &file).ok();
            let texture = image.map(|i| textures.load_texture(name, i, egui::TextureOptions::LINEAR));
            Some(Event::GotPicture { of, texture })
        });
    }

    fn set_show(&mut self, keys: &[String], show: Option<Show>, chosen: bool) {
        if let Err(e) = self.shows.set(keys, show, chosen) {
            self.error(format!("{e:#}"));
        }
        self.shelf_read = None;
    }

    fn fix_search(&mut self, ctx: &egui::Context) {
        let Some(fix) = &mut self.fix else { return };
        fix.searching = true;
        fix.found = None;
        let (client, text) = (self.anilist.clone(), fix.text.clone());
        self.spawn(ctx, move || {
            let result = client.search(text.trim());
            Some(Event::FixFound { text, result })
        });
    }

    fn fix_dialog(&mut self, ctx: &egui::Context) {
        let Some(fix) = &mut self.fix else { return };
        let (mut search, mut close) = (false, false);
        let mut choice: Option<Option<Show>> = None;
        let modal = theme::modal(ctx, "fix").show(ctx, |ui| {
            ui.set_width(560.0);
            ui.visuals_mut().extreme_bg_color = colors(ui).background;
            let title = ui.heading("Which show is this?");
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let field = ui.add(theme::field(&mut fix.text).desired_width(400.0)).labelled_by(title.id);
                if field.changed() {
                    fix.searching = false; // the running search is for the old text
                }
                search = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                search |= ui.add_enabled(!fix.text.trim().is_empty(), Button::new("Search")).clicked();
                if fix.searching {
                    ui.spinner();
                }
            });
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| match &fix.found {
                Some(Ok(shows)) if shows.is_empty() => _ = ui.label("Nothing found. Try the Japanese or English name."),
                Some(Ok(shows)) => {
                    for show in shows {
                        ui.horizontal(|ui| {
                            if ui.add(Button::new(show.title()).truncate()).on_hover_text(&show.romaji).clicked() {
                                choice = Some(Some(show.clone()));
                            }
                            ui.weak(show.facts());
                        });
                    }
                }
                Some(Err(e)) => _ = ui.colored_label(ui.visuals().error_fg_color, e),
                None => {}
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if button(ui, "Use file names instead").clicked() {
                    choice = Some(None);
                }
                close = button(ui, "Cancel").clicked();
            });
        });
        close |= modal.should_close();
        if let Some(show) = choice {
            let keys = std::mem::take(&mut fix.keys);
            self.fix = None;
            // The show's page moves with it, but a stream keeps its own.
            if self.open.as_ref().is_some_and(|id| !id.starts_with("stream ")) {
                self.open = show.as_ref().map(|s| format!("show {}", s.id));
            }
            self.set_show(&keys, show, true);
        } else if close {
            self.fix = None;
        } else if search {
            self.fix_search(ctx);
        }
    }

    fn sort_results(&mut self) {
        let (by, descending) = self.sort;
        if let Some(found) = &mut self.results {
            found.releases.sort_by(|a, b| {
                let order = match by {
                    SortBy::Title => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
                    SortBy::Size => a.size.cmp(&b.size),
                    SortBy::Date => a.date.cmp(&b.date),
                    SortBy::Seeders => a.seeders.cmp(&b.seeders),
                    SortBy::Leechers => a.leechers.cmp(&b.leechers),
                };
                if descending { order.reverse() } else { order }.then(Ordering::Equal)
            });
        }
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        window::drag(ui, ui.max_rect().with_min_x(0.0)); // before what is on it, so that stays clickable
        ui.horizontal_centered(|ui| {
            let count = self.view.torrents.len();
            let downloads = if count == 0 { "Downloads".into() } else { format!("Downloads ({count})") };
            let waiting = self.follows.waiting();
            let anime = if waiting == 0 { "Anime".into() } else { format!("Anime ({waiting})") };
            let unsure = self.unsure();
            let settings = if unsure == 0 { "Settings".into() } else { format!("Settings ({unsure})") };
            let c = colors(ui);
            ui.spacing_mut().item_spacing.x = 0.0;
            // Not selectable, so the window can be dragged by them.
            ui.add(egui::Label::new(theme::bold("Ani", 19.0).color(c.nav_line)).selectable(false));
            ui.add(egui::Label::new(theme::bold("Cookie", 19.0).color(c.nav_active)).selectable(false));
            ui.add_space(30.0);
            for (tab, name) in [
                (Tab::Anime, anime.as_str()),
                (Tab::Search, "Search"),
                (Tab::Watch, "Watch"),
                (Tab::Downloads, downloads.as_str()),
                (Tab::Profile, "Profile"),
                (Tab::Settings, settings.as_str()),
            ] {
                if theme::nav_link(ui, name, self.tab == tab).clicked() {
                    self.tab = tab;
                    self.open = None;
                    self.show_history = false;
                    if self.message.as_ref().is_some_and(|m| !m.error) {
                        self.message = None; // hints belong to the page they came from
                    }
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                window::buttons(ui);
                ui.add_space(16.0);
                let all = || self.view.torrents.iter().chain(&self.streams);
                let down: i64 = all().map(|t| i64::from(t.down_rate)).sum();
                let up: i64 = all().map(|t| i64::from(t.up_rate)).sum();
                let speed = format!("Down {}   Up {}", rate(down), rate(up));
                ui.add(egui::Label::new(RichText::new(speed).color(c.nav_text)).selectable(false));
            });
        });
    }

    fn message_bar(&mut self, ui: &mut Ui) {
        let Some(message) = &self.message else { return };
        let text = RichText::new(&message.text);
        let text = if message.error { text.color(ui.visuals().error_fg_color) } else { text };
        let mut dismissed = false;
        let frame = egui::Frame::new().fill(colors(ui).raised).inner_margin(egui::Margin::symmetric(28, 8));
        egui::Panel::bottom("message").frame(frame).show(ui, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                dismissed = button(ui, "Dismiss").clicked();
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(text).truncate()));
            });
        });
        if dismissed {
            self.message = None;
        }
    }

    fn search_tab(&mut self, ui: &mut Ui) {
        let mut go = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 20.0;
            ui.vertical(|ui| {
                let label = ui.label(theme::bold("Search", 14.0));
                let field = ui.add(theme::field(&mut self.query).hint_text("Search Nyaa").desired_width(300.0)).labelled_by(label.id);
                go = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            });
            ui.vertical(|ui| {
                let label = ui.label(theme::bold("Category", 14.0));
                let selected = CATEGORIES[self.category].1;
                theme::soft(ui, egui::Id::unique("category menu"), |ui, _| egui::ComboBox::from_id_salt("category").width(230.0).selected_text(selected).show_ui(ui, |ui| {
                    for (i, (_, name)) in CATEGORIES.iter().enumerate() {
                        theme::choice(ui, &mut self.category, i, name);
                    }
                }).response).labelled_by(label.id);
            });
            ui.vertical(|ui| {
                let label = ui.label(theme::bold("Filter", 14.0));
                let selected = FILTERS[self.filter].1;
                theme::soft(ui, egui::Id::unique("filter menu"), |ui, _| egui::ComboBox::from_id_salt("filter").width(130.0).selected_text(selected).show_ui(ui, |ui| {
                    for (i, (_, name)) in FILTERS.iter().enumerate() {
                        theme::choice(ui, &mut self.filter, i, name);
                    }
                }).response).labelled_by(label.id);
            });
            ui.vertical(|ui| {
                ui.label(theme::bold(" ", 14.0));
                ui.horizontal(|ui| {
                    go |= ui.add(theme::primary("Search").min_size([90.0, 32.0].into())).clicked();
                    if self.searching {
                        ui.spinner();
                    }
                });
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let w = &mut self.wanted;
            for (name, text, enabled) in [("Season", &mut w.season, true), ("Episode", &mut w.episode, !w.complete)] {
                let label = ui.label(theme::bold(name, 14.0));
                let field = theme::field(text).hint_text("Any").desired_width(60.0).char_limit(4);
                let field = ui.add_enabled(enabled, field).labelled_by(label.id);
                text.retain(|c| c.is_ascii_digit());
                go |= field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                ui.add_space(12.0);
            }
            checkbox(ui, &mut w.complete, "Complete season").on_hover_text("Only torrents with all episodes of a season");
            ui.add_space(12.0);

            let label = ui.label(theme::bold("Group", 14.0));
            let field = ui.add(theme::field(&mut w.group).hint_text("Any").desired_width(140.0)).labelled_by(label.id);
            go |= field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.add_space(12.0);

            let label = ui.label(theme::bold("Quality", 14.0));
            let mut at = QUALITIES.iter().position(|q| *q == w.quality).unwrap_or(0);
            theme::soft(ui, egui::Id::unique("search quality menu"), |ui, _| {
                let menu = egui::ComboBox::from_id_salt("search quality").width(120.0).selected_text(quality_text(w.quality));
                menu.show_ui(ui, |ui| {
                    for (i, q) in QUALITIES.iter().enumerate() {
                        theme::choice(ui, &mut at, i, &quality_text(*q));
                    }
                })
                .response
            })
            .labelled_by(label.id);
            w.quality = QUALITIES[at];
        });
        if go {
            self.search(ui.ctx());
        }
        ui.add_space(18.0);

        let Some(Found { releases: results, wanted, cut }) = &self.results else {
            if !self.searching {
                ui.weak("Search for something, or leave the box empty to see the newest uploads.");
            }
            return;
        };
        if results.is_empty() {
            ui.label(if wanted.is_any() {
                "Nothing found. Try fewer words, another category or no filter.".to_owned()
            } else if wanted.episode.is_some() {
                format!("Nothing found for {}. Older shows are often only shared as a complete season.", wanted.text())
            } else if !wanted.complete {
                format!("Nothing found for {}. Try any group or quality.", wanted.text())
            } else {
                format!("Nothing found for {}. A season that is still airing is not complete yet.", wanted.text())
            });
            if CATEGORIES[self.category].0 == nyaa::ENGLISH_ANIME {
                ui.weak("This category only has English-translated releases. Choose Anime to search the others too.");
            }
            ui.add(theme::Soft(egui::Hyperlink::from_label_and_url("Open on nyaa.si", &self.results_page).open_in_new_tab(true)));
            return;
        }
        section(ui, "Results");
        ui.horizontal(|ui| {
            ui.weak(if !wanted.is_any() {
                let more = if *cut { ". There may be more; add words to narrow it down." } else { "" };
                format!("{} found for {}{more}", results.len(), wanted.text())
            } else if *cut {
                "Showing the 75 newest matches, which is all Nyaa's feed provides. Add words to narrow it down.".to_owned()
            } else {
                format!("{} found", results.len())
            });
            ui.add(theme::Soft(egui::Hyperlink::from_label_and_url("Open on nyaa.si", &self.results_page).open_in_new_tab(true)));
        });

        let known: HashSet<&str> = self.view.torrents.iter().map(|t| t.id.as_str()).collect();
        let mut sort = self.sort;
        let streaming: HashSet<&str> = self.streams.iter().map(|t| t.id.as_str()).collect();
        let mut chosen: Option<(Release, Choice)> = None;
        let mut show_streams = false;
        let (good, bad) = (colors(ui).good, colors(ui).bad);
        panel(ui, |ui| {
            let across = ui.max_rect().x_range();
            TableBuilder::new(ui)
            .id_salt("results")
            .striped(false) // theme::table_row does it
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::remainder().at_least(200.0).clip(true))
            .column(Column::exact(80.0))
            .column(Column::exact(125.0))
            .column(Column::exact(75.0))
            .column(Column::exact(80.0))
            .column(Column::exact(300.0))
            .header(ROW, |mut header| {
                for (name, by) in [
                    ("Title", SortBy::Title),
                    ("Size", SortBy::Size),
                    ("Date (UTC)", SortBy::Date),
                    ("Seeders", SortBy::Seeders),
                    ("Leechers", SortBy::Leechers),
                ] {
                    header.col(|ui| {
                        let arrow = if sort.0 != by { "" } else if sort.1 { " ▼" } else { " ▲" };
                        if ui.add(Button::new(theme::bold(format!("{name}{arrow}"), 13.0)).frame(false)).clicked() {
                            // Numbers start with the largest, titles with A.
                            sort = (by, if sort.0 == by { !sort.1 } else { by != SortBy::Title });
                        }
                    });
                }
                header.col(|_| {});
            })
            .body(|body| {
                body.rows(TABLE_ROW, results.len(), |mut row| {
                    let (index, r) = (row.index(), &results[row.index()]);
                    row.col(|ui| {
                        theme::table_row(ui, across, index);
                        let text = RichText::new(&r.title);
                        let (text, note) = match (r.trusted, r.remake) {
                            (true, _) => (text.color(good), "\nTrusted uploader"),
                            (_, true) => (text.color(bad), "\nRemake"),
                            _ => (text, ""),
                        };
                        ui.add(egui::Hyperlink::from_label_and_url(text, &r.page_url).open_in_new_tab(true))
                            .on_hover_text(format!("{}\n{}{note}", r.title, r.category));
                    });
                    row.col(|ui| _ = ui.label(&r.size_text));
                    row.col(|ui| _ = ui.label(&r.date));
                    row.col(|ui| _ = ui.colored_label(if r.seeders > 0 { good } else { bad }, r.seeders.to_string()));
                    row.col(|ui| _ = ui.label(r.leechers.to_string()));
                    row.col(|ui| {
                        if known.contains(r.info_hash.as_str()) {
                            ui.weak("In downloads");
                        } else if streaming.contains(r.info_hash.as_str()) {
                            show_streams |= button(ui, "Show stream").clicked();
                        } else if self.fetching.contains(&r.info_hash) {
                            ui.spinner();
                        } else {
                            if is_watchable(&r.category)
                                && ui.add(theme::primary("Stream")).on_hover_text("Watch now without keeping the files").clicked()
                            {
                                chosen = Some((r.clone(), Choice::Stream));
                            }
                            if button(ui, "Download").clicked() {
                                chosen = Some((r.clone(), Choice::Download));
                            }
                            if button(ui, "Choose files").on_hover_text("Add without starting, to pick files first").clicked() {
                                chosen = Some((r.clone(), Choice::ChooseFiles));
                            }
                        }
                    });
                });
            });
        });
        if sort != self.sort {
            self.sort = sort;
            self.sort_results();
        }
        if show_streams {
            self.tab = Tab::Watch;
        }
        match chosen {
            Some((release, Choice::Stream)) => self.fetch_stream(ui.ctx(), release),
            Some((release, choice)) => self.fetch(ui.ctx(), release, choice == Choice::ChooseFiles),
            None => {}
        }
    }

    fn downloads_tab(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let field =
                ui.add(theme::field(&mut self.magnet).hint_text("Paste a magnet link").desired_width(420.0));
            let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if ui.add_enabled(!self.magnet.trim().is_empty(), Button::new("Add")).clicked() || entered {
                self.add_magnet();
            }
            if button(ui, "Open torrent file…").clicked() {
                self.spawn(ui.ctx(), || {
                    rfd::FileDialog::new().add_filter("Torrent", &["torrent"]).pick_files().map(Event::PickedTorrents)
                });
            }
        });
        ui.add_space(18.0);
        section(ui, "Downloads");
        if self.view.torrents.is_empty() {
            ui.weak("No downloads yet. Find something on the Search page or paste a magnet link.");
            return;
        }

        if let Some(t) = self.view.torrents.iter().find(|t| Some(&t.id) == self.selected.as_ref()).cloned() {
            let frame = egui::Frame::new().outer_margin(egui::Margin { top: 14, bottom: 20, ..Default::default() });
            egui::Panel::bottom("files").frame(frame).resizable(true).default_size(300.0).min_size(180.0).show_separator_line(false)
                .show(ui, |ui| panel(ui, |ui| self.details(ui, &t)));
        }
        egui::CentralPanel::no_frame().show(ui, |ui| self.torrent_table(ui));
    }

    fn torrent_table(&mut self, ui: &mut Ui) {
        let torrents = &self.view.torrents;
        let mut clicked: Option<String> = None;
        let mut command: Option<Command> = None;
        let mut removing: Option<Removal> = None;
        panel(ui, |ui| {
            let across = ui.max_rect().x_range();
            let c = colors(ui);
            ui.visuals_mut().selection.bg_fill = c.raised.lerp_to_gamma(c.accent, 0.25);
            ui.visuals_mut().selection.stroke.color = c.strong;
            TableBuilder::new(ui)
            .id_salt("torrents")
            .striped(false) // theme::table_row does it
            .sense(Sense::click())
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::remainder().at_least(160.0).clip(true))
            .column(Column::exact(140.0))
            .column(Column::exact(110.0))
            .column(Column::exact(80.0))
            .column(Column::exact(80.0))
            .column(Column::exact(80.0))
            .column(Column::exact(50.0))
            .column(Column::exact(165.0))
            .header(ROW, |mut header| {
                for name in ["Name", "Progress", "Status", "Size", "Down", "Up", "Ratio", ""] {
                    header.col(|ui| _ = ui.label(theme::bold(name, 13.0)));
                }
            })
            .body(|body| {
                body.rows(TABLE_ROW, torrents.len(), |mut row| {
                    let t = &torrents[row.index()];
                    row.set_selected(self.selected.as_ref() == Some(&t.id));
                    row.set_hovered(false);
                    let (index, selected) = (row.index(), self.selected.as_ref() == Some(&t.id));
                    row.col(|ui| {
                        if !selected {
                            theme::table_row(ui, across, index);
                        }
                        ui.add(egui::Label::new(&t.name).truncate().selectable(false));
                    });
                    row.col(|ui| {
                        ui.add(ProgressBar::new(t.progress).desired_width(80.0).fill(c.accent).desired_height(6.0));
                        ui.add(egui::Label::new(percent(t.progress)).selectable(false));
                    });
                    row.col(|ui| {
                        let label = egui::Label::new(state_text(t)).selectable(false);
                        let label = ui.add(label);
                        if t.error.is_empty() {
                            label.on_hover_text(format!("{} peers, {} of them seeds", t.peers, t.seeds));
                        } else {
                            label.on_hover_text(&t.error);
                        }
                    });
                    for text in [
                        size(t.wanted),
                        if t.down_rate > 0 { rate(t.down_rate.into()) } else { String::new() },
                        if t.up_rate > 0 { rate(t.up_rate.into()) } else { String::new() },
                        format!("{:.2}", t.ratio),
                    ] {
                        row.col(|ui| _ = ui.add(egui::Label::new(text).selectable(false)));
                    }
                    row.col(|ui| {
                        if stopped(t.state) {
                            let name = if t.state == State::Finished { "Seed" } else { "Start" };
                            if button(ui, name).clicked() {
                                command = Some(Command::Resume(t.id.clone()));
                            }
                        } else if button(ui, "Pause").clicked() {
                            command = Some(Command::Pause(t.id.clone()));
                        }
                        if button(ui, "Remove").clicked() {
                            removing = Some(Removal { id: t.id.clone(), name: t.name.clone(), delete_files: false });
                        }
                    });
                    if row.response().clicked() {
                        clicked = Some(t.id.clone());
                    }
                });
            });
        });
        match command {
            Some(Command::Resume(id)) => {
                if let Some(t) = self.view.torrents.iter().find(|t| t.id == id).cloned() {
                    // Some of it may be there without having been checked, such as after deleting one of its videos.
                    let root = Path::new(&t.save_path).join(&t.name);
                    let there = if root.is_dir() { crate::storage::folder(&root) } else { crate::storage::on_disk(&root) };
                    let need = (t.wanted as u64).saturating_sub(there.max(t.done as u64));
                    self.if_it_fits(ui.ctx(), &t.name, Path::new(&t.save_path), need, storage::Then::Resume(id));
                }
            }
            Some(c) => self.engine.send(c),
            None => {}
        }
        if removing.is_some() {
            self.removing = removing;
        }
        if let Some(id) = clicked {
            let next = (self.selected.as_ref() != Some(&id)).then_some(id);
            self.select(next);
        }
    }

    fn details(&mut self, ui: &mut Ui, t: &TorrentStatus) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if button(ui, "Open folder").clicked() {
                if let Err(e) = open_folder(Path::new(&t.save_path)) {
                    self.error(format!("{e:#}"));
                }
            }
            ui.add(egui::Label::new(&t.save_path).truncate());
        });
        if !t.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &t.error);
        }
        ui.label(format!(
            "{} of {} done, {} uploaded, {} peers ({} seeds)",
            size(t.done), size(t.wanted), size(t.uploaded), t.peers, t.seeds
        ));
        ui.separator();

        let ready = self.view.files_of.as_ref() == Some(&t.id);
        if !ready || self.view.files.is_empty() {
            ui.weak(if t.state == State::FetchingInfo { "Getting the file list from peers…" } else { "Loading files…" });
            return;
        }
        let set_all = ui
            .horizontal(|ui| {
                let all = button(ui, "Select all").clicked();
                let none = button(ui, "Select none").clicked();
                if all { Some(true) } else if none { Some(false) } else { None }
            })
            .inner;
        let set = |index, wanted| Command::SetFileWanted { id: t.id.clone(), index, wanted };
        let files = &mut self.view.files;
        if let Some(wanted) = set_all {
            for f in files.iter_mut().filter(|f| f.wanted != wanted) {
                f.wanted = wanted;
                self.engine.send(set(f.index, wanted));
            }
        }
        let mut play = None;
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, ui.spacing().interact_size.y, files.len(), |ui, range| {
            for f in &mut files[range] {
                ui.horizontal(|ui| {
                    let fraction = if f.size > 0 { f.done as f32 / f.size as f32 } else { 1.0 };
                    ui.add_sized([44.0, 32.0], egui::Label::new(percent(fraction)));
                    ui.add_sized([80.0, 32.0], egui::Label::new(size(f.size)));
                    if checkbox(ui, &mut f.wanted, &f.path).changed() {
                        self.engine.send(set(f.index, f.wanted));
                    }
                    let path = Path::new(&t.save_path).join(&f.path);
                    if self.library.get(&path).is_some() && button(ui, "Play").clicked() {
                        play = Some(path);
                    }
                });
            }
        });
        if let Some(path) = play {
            self.play(ui.ctx(), &[path], 0);
        }
    }

    fn remove_dialog(&mut self, ctx: &egui::Context) {
        let Some(r) = &mut self.removing else { return };
        let (mut confirm, mut cancel) = (false, false);
        let modal = theme::modal(ctx, "remove").show(ctx, |ui| {
            ui.set_width(420.0);
            ui.heading("Remove this download?");
            ui.add_space(4.0);
            ui.label(&r.name);
            ui.add_space(8.0);
            checkbox(ui, &mut r.delete_files, "Also permanently delete the downloaded files");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                confirm = ui.add(theme::primary(if r.delete_files { "Remove and delete files" } else { "Remove" })).clicked();
                cancel = button(ui, "Cancel").clicked();
            });
        });
        if confirm {
            let command = Command::Remove { id: r.id.clone(), delete_files: r.delete_files };
            if self.selected.as_ref() == Some(&r.id) {
                self.selected = None;
            }
            self.engine.send(command);
        }
        if confirm || cancel || modal.should_close() {
            self.removing = None;
        }
    }

    fn settings_tab(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.settings_contents(ui));
    }

    /// Applies at once and is saved by itself, unlike the settings with a Save button.
    fn set_theme(&mut self, ctx: &egui::Context, id: &str) {
        theme::choose(ctx, id);
        self.settings.theme = id.into();
        self.draft.theme = id.into();
        if let Err(e) = self.settings.save(&self.settings_path) {
            self.error(format!("{e:#}"));
        }
    }

    fn settings_contents(&mut self, ui: &mut Ui) {
        self.account_settings(ui);
        section(ui, "Theme");
        if let Some(p) = panel(ui, |ui| theme::picker(ui, &self.settings.theme)) {
            self.set_theme(ui.ctx(), p.id);
        }
        ui.add_space(18.0);
        settings_group(ui, "Window", |ui| self.resolution_setting(ui));
        settings_group(ui, "Searching", |ui| {
            theme::name(ui, "Subtitles");
            ui.horizontal(|ui| {
                checkbox(ui, &mut self.draft.english_subs, "Only English subtitles");
                ui.weak("When you click a show to find it on Nyaa. You can pick another category there");
            });
            ui.end_row();
        });
        settings_group(ui, "Downloads", |ui| {
            let d = &mut self.draft;
            theme::name(ui, "Download folder");
            ui.horizontal(|ui| {
                ui.label(d.download_dir.display().to_string());
                if button(ui, "Change…").clicked() {
                    let (tx, ctx, start) = (self.tx.clone(), ui.ctx().clone(), d.download_dir.clone());
                    std::thread::spawn(move || {
                        if let Some(path) = rfd::FileDialog::new().set_directory(start).pick_folder() {
                            let _ = tx.send(Event::PickedFolder(path));
                            ctx.request_repaint();
                        }
                    });
                }
            });
            ui.end_row();

            for (name, value) in [("Download limit", &mut d.download_limit), ("Upload limit", &mut d.upload_limit)] {
                let label = theme::name(ui, name);
                ui.horizontal(|ui| {
                    ui.add(theme::Soft(egui::DragValue::new(value).range(0..=2_000_000).speed(10).suffix(" KiB/s"))).labelled_by(label.id);
                    ui.weak("0 means no limit");
                });
                ui.end_row();
            }

            let label = theme::name(ui, "Downloads at once");
            ui.add(theme::Soft(egui::DragValue::new(&mut d.active_downloads).range(1..=50))).labelled_by(label.id);
            ui.end_row();

            theme::name(ui, "Seeding");
            ui.horizontal(|ui| {
                let label = checkbox(ui, &mut d.stop_seeding, "Stop at ratio");
                ui.add_enabled(d.stop_seeding, theme::Soft(egui::DragValue::new(&mut d.stop_ratio).range(0.0..=100.0).speed(0.05).fixed_decimals(2))).labelled_by(label.id);
                ui.weak("1.00 means you have uploaded as much as you downloaded");
            });
            ui.end_row();

        });
        section(ui, "Storage");
        panel(ui, |ui| self.storage_settings(ui));
        ui.add_space(18.0);
        settings_group(ui, "Watching", |ui| {
            let d = &mut self.draft;
            theme::name(ui, "Video player");
            ui.horizontal(|ui| {
                checkbox(ui, &mut d.default_player, "Always use the Windows default player");
                ui.weak(if self.mpv.is_some() { "Otherwise mpv, which remembers your position" } else { "mpv was not found" });
            });
            ui.end_row();
            ui.label("");
            ui.add_enabled_ui(self.mpv.is_some() && !d.default_player, |ui| {
                checkbox(ui, &mut d.own_window, "Play in a separate mpv window, not inside the app")
            });
            ui.end_row();

            theme::name(ui, "Discord");
            ui.horizontal(|ui| {
                let available = self.discord.is_available();
                ui.add_enabled_ui(available, |ui| checkbox(ui, &mut d.discord, "Show what I'm watching on my profile"));
                ui.weak(if available { "Others see the show, the episode and the time. Needs mpv" } else { "Not set up in this version" });
            });
            ui.end_row();

            theme::name(ui, "Names and posters");
            ui.horizontal(|ui| {
                checkbox(ui, &mut d.anilist, "Get them from AniList");
                ui.weak("Sends the show names found in your file names to anilist.co");
            });
            ui.end_row();

            theme::name(ui, "Skip button");
            ui.horizontal(|ui| {
                ui.add_enabled_ui(d.anilist, |ui| checkbox(ui, &mut d.aniskip, "Find openings and endings with AniSkip"));
                ui.weak("Sends the show and episode to aniskip.com if the video has no chapters for them");
            });
            ui.end_row();

        });
        settings_group(ui, "Connection", |ui| {
            let d = &mut self.draft;
            let label = theme::name(ui, "Incoming port");
            ui.horizontal(|ui| {
                ui.add(theme::Soft(egui::DragValue::new(&mut d.port).range(1024..=65535))).labelled_by(label.id);
                checkbox(ui, &mut d.port_forwarding, "Ask the router to open it (UPnP)");
            });
            ui.end_row();
        });
        settings_group(ui, "Updates", |ui| self.update_setting(ui));
        ui.horizontal(|ui| {
            let changed = self.draft != self.settings;
            if ui.add_enabled(changed, theme::primary("Save")).clicked() {
                match self.draft.save(&self.settings_path) {
                    Ok(()) => {
                        self.settings = self.draft.clone();
                        self.engine.send(Command::Configure(self.settings.engine_config()));
                        self.info("Settings saved. The download folder applies to new downloads.");
                    }
                    Err(e) => self.error(format!("{e:#}")),
                }
            }
            if ui.add_enabled(changed, Button::new("Undo changes")).clicked() {
                self.draft = self.settings.clone();
            }
        });
        ui.add_space(28.0); // or the buttons touch the edge of the window
    }
}

impl eframe::App for App {
    /// Also runs while the window is minimised.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_events(ctx);
        self.check_follows(ctx);
        self.check_updates(ctx, false);
        self.update_presence();
        ctx.request_repaint_after(Duration::from_millis(500));
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        if let Some(place) = window::Place::of(frame)
            && self.place.replace(place).is_none()
        {
            self.resize_window(ui.ctx());
        }
        self.stage = cinema::stage(frame);
        self.refresh_shelf(ui.ctx());
        self.send_watched(ui.ctx());
        if self.cinema(ui) {
            return;
        }
        let nav = egui::Frame::new().fill(colors(ui).nav).inner_margin(egui::Margin { left: 28, ..Default::default() });
        egui::Panel::top("tabs").frame(nav).exact_size(60.0).show_separator_line(false).show(ui, |ui| self.top_bar(ui));
        self.message_bar(ui);
        self.update_bar(ui);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(colors(ui).background)).show(ui, |ui| {
            if self.tab == Tab::Watch {
                return self.watch_tab(ui); // its banners reach the edges
            }
            if self.tab == Tab::Anime {
                return self.anime_tab(ui);
            }
            if self.tab == Tab::Profile {
                return self.profile_tab(ui);
            }
            ui.add_space(28.0);
            column(ui, |ui| match self.tab {
                Tab::Search => self.search_tab(ui),
                Tab::Downloads => self.downloads_tab(ui),
                _ => self.settings_tab(ui),
            });
        });
        self.remove_dialog(ui.ctx());
        self.pick_dialog(ui.ctx());
        self.fix_dialog(ui.ctx());
        self.follow_dialog(ui.ctx());
        self.clear_dialog(ui.ctx());
        self.clean_dialog(ui.ctx());
        self.tight_dialog(ui.ctx());
        window::edges(ui); // last, to be on top of what reaches the edges
    }

    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        self.place_video(ctx, &output.platform_output);
    }

    fn on_exit(&mut self) {
        self.close_cinema();
    }
}

/// Plays in the app if there is a `seat`, or else in mpv's own window.
fn play_in(seat: Option<cinema::Seat>, mpv: &Path, items: &[Item], start: usize, report: impl FnMut(Progress)) -> Result<()> {
    let start = format!("--playlist-start={start}");
    let Some(seat) = seat else { return player::play(mpv, items, &[&start], report) };
    let options: Vec<&str> = seat.options.iter().map(String::as_str).chain([start.as_str()]).collect();
    player::play_controlled(mpv, items, &options, &seat.control, report)
}

/// Runs the searches for what is wanted and keeps what fits.
fn find(client: &Client, query: &str, category: &str, filter: &str, wanted: &Wanted) -> Result<Found> {
    let mut found = Found { releases: Vec::new(), wanted: wanted.clone(), cut: false };
    let mut seen = HashSet::new();
    for q in wanted.queries(query) {
        let releases = client.search(&q, category, filter)?;
        found.cut |= releases.len() >= 75;
        let fits = |r: &Release| wanted.is_any() || wanted.fits(&r.title, query);
        found.releases.extend(releases.into_iter().filter(|r| fits(r) && seen.insert(r.info_hash.clone())));
    }
    Ok(found)
}

fn settings_group(ui: &mut Ui, title: &str, rows: impl FnOnce(&mut Ui)) {
    section(ui, title);
    panel(ui, |ui| {
        egui::Grid::new(title).num_columns(2).min_col_width(140.0).spacing([24.0, 12.0]).show(ui, rows);
    });
    ui.add_space(18.0);
}

fn is_watchable(category: &str) -> bool {
    let c = category.to_lowercase();
    c.starts_with("anime") || c.starts_with("live action")
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

fn clock(seconds: f64) -> String {
    let s = seconds as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

fn stopped(state: State) -> bool {
    matches!(state, State::Paused | State::Finished | State::Error)
}

fn state_text(t: &TorrentStatus) -> &'static str {
    match t.state {
        State::Queued => "Queued",
        State::FetchingInfo => "Getting info",
        State::Checking => "Checking files",
        State::Downloading if t.peers == 0 => "Looking for peers",
        State::Downloading => "Downloading",
        State::Seeding => "Seeding",
        State::Paused => "Paused",
        State::Finished => "Finished",
        _ => "Error",
    }
}

fn percent(fraction: f32) -> String {
    // Round down, so 100% always means complete.
    format!("{}%", (fraction * 100.0).floor())
}

fn size(bytes: i64) -> String {
    let mut value = bytes as f64;
    for unit in ["B", "KiB", "MiB", "GiB"] {
        if value < 1024.0 {
            return if unit == "B" { format!("{value} B") } else { format!("{value:.1} {unit}") };
        }
        value /= 1024.0;
    }
    format!("{value:.1} TiB")
}

fn rate(bytes: i64) -> String {
    format!("{}/s", size(bytes))
}

fn open_folder(path: &Path) -> Result<()> {
    anyhow::ensure!(path.is_dir(), "The folder {} does not exist", path.display());
    std::process::Command::new("explorer").arg(path).spawn()?;
    Ok(())
}

/// The `Shelf::id` of a streamed torrent.
fn stream_page(torrent: &str) -> String {
    format!("stream {torrent}")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    /// Windows' software renderer can crash when several tests draw at once, so they take turns.
    pub(crate) fn drawing() -> std::sync::MutexGuard<'static, ()> {
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        TURN.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn formats_numbers() {
        assert_eq!(size(512), "512 B");
        assert_eq!(size(1_610_612_736), "1.5 GiB");
        assert_eq!(percent(0.9999), "99%");
        assert_eq!(percent(1.0), "100%");
        assert_eq!(clock(754.9), "12:34");
        assert_eq!(clock(3661.0), "1:01:01");
    }

    #[test]
    fn a_stream_stays_listed_but_its_watched_files_go() {
        let tmp = tempfile::tempdir().unwrap();
        let settings = Settings { download_dir: tmp.path().join("files"), port_forwarding: false, port: 26882, ..Default::default() };
        settings.save(&tmp.path().join("settings.json")).unwrap();
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, tmp.path()).unwrap();
        let wait = |app: &mut App, what: &str, done: &dyn Fn(&App) -> bool| {
            for _ in 0..100 {
                app.handle_events(&ctx);
                if done(app) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            panic!("timed out: {what}");
        };
        let torrent = crate::engine::tests::make_named(&tmp.path().join("src"), ["Show 1.mkv", "Show 2.mkv"], None);
        let info = read_torrent(&torrent).unwrap();
        app.stream_ready(&ctx, torrent.clone(), info.clone());
        assert!(app.pack.take().is_some(), "two videos, so it asks which");

        let path = app.begin_stream(&info.id, &info.name, torrent, &info.files[0]);
        let folder = tmp.path().join("streaming");
        wait(&mut app, "listed", &|a| a.streams.len() == 1 && a.view.torrents.is_empty());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);

        // Closed part-way: kept, but idle.
        let tx = app.tx.clone();
        let played = |position| Event::Played(Progress { path: path.clone(), position, duration: 1000.0, ended: false, now: player::Now::Playing });
        let closed = || Event::StreamClosed { path: path.clone(), problem: None };
        tx.send(played(400.0)).unwrap();
        tx.send(closed()).unwrap();
        wait(&mut app, "paused", &|a| a.streams.first().is_some_and(|t| t.state == State::Paused));
        assert_eq!(app.library.get(&path).unwrap().resume_at(), Some(400.0));

        // The other video is listed too, and can be streamed from the same torrent.
        let shelf = |a: &App| a.stream_shelf(&a.streams[0]);
        assert_eq!((shelf(&app).videos.len(), shelf(&app).next()), (2, 0));
        let second = shelf(&app).videos[1].0.clone();
        let index = second.stream.as_ref().unwrap().index;
        app.library.add_stream(Finished { path: second.path.clone(), group: String::new(), size: second.size }, second.stream.clone().unwrap());
        app.engine.send(Command::Stream { data: None, id: info.id.clone(), index, save_path: PathBuf::new() });
        wait(&mut app, "switched", &|a| {
            a.streams[0].state != State::Paused && a.view.stream_files[&info.id].iter().all(|f| f.wanted == (f.index == index))
        });
        assert_eq!(shelf(&app).next(), 1);

        // Finished: only its own file is deleted, and the half-watched one is next.
        std::fs::create_dir_all(second.path.parent().unwrap()).unwrap();
        std::fs::write(&second.path, "x").unwrap();
        std::fs::write(&path, "half watched").unwrap();
        let finish = |path: &Path| {
            tx.send(Event::Played(Progress { path: path.into(), position: 950.0, duration: 1000.0, ended: false, now: player::Now::Playing })).unwrap();
            tx.send(Event::StreamClosed { path: path.into(), problem: None }).unwrap();
        };
        finish(&second.path);
        wait(&mut app, "discarded", &|a| !second.path.exists() && a.streams.len() == 1);
        assert!(path.exists() && app.library.get(&second.path).unwrap().watched);
        assert_eq!(app.library.get(&path).unwrap().resume_at(), Some(400.0));
        assert_eq!(shelf(&app).next(), 0);

        // Deleted by hand: only that one goes, and it can be started afresh.
        app.library.set_progress(&second.path, 300.0, 1000.0, false);
        std::fs::write(&second.path, "x").unwrap();
        let started = app.library.get(&second.path).unwrap().clone();
        app.delete_episode(&started);
        wait(&mut app, "deleted by hand", &|a| !second.path.exists() && a.streams.len() == 1);
        assert!(path.exists() && app.library.get(&second.path).is_none());
        assert_eq!(shelf(&app).videos[1].0.resume_at(), None);
        app.library.add_stream(Finished { path: second.path.clone(), group: String::new(), size: second.size }, second.stream.clone().unwrap());
        app.library.set_watched(&second.path, true);

        // Once everything is watched it is still listed, also the next time the app starts.
        finish(&path);
        wait(&mut app, "last one discarded", &|a| !path.exists() && a.streams.len() == 1);
        assert!(shelf(&app).videos.iter().all(|(v, _)| v.watched));
        drop(app);
        let mut app = App::new(&ctx, tmp.path()).unwrap();
        wait(&mut app, "still listed", &|a| a.streams.len() == 1 && a.view.stream_files.contains_key(&info.id));
        assert!(shelf(&app).videos.iter().all(|(v, _)| v.watched), "after a restart");
        app.delete_stream(&info.id);
        wait(&mut app, "deleted", &|a| a.streams.is_empty() && std::fs::read_dir(&folder).unwrap().count() == 0);
        assert!(app.library.streams().next().is_none());
        let past: Vec<_> = app.history.entries().map(|e| e.path.clone()).collect();
        assert_eq!(past, [path, second.path], "still in the history");
    }

    #[test]
    fn a_stream_survives_the_move_from_the_old_name() {
        let tmp = tempfile::tempdir().unwrap();
        let (old, new) = (tmp.path().join("nyaa-downloader/data"), tmp.path().join("anicookie/data"));
        std::fs::create_dir_all(&old).unwrap();
        let settings = Settings { download_dir: tmp.path().join("files"), port_forwarding: false, port: 26886, ..Default::default() };
        settings.save(&old.join("settings.json")).unwrap();
        let ctx = egui::Context::default();
        let listed = |app: &mut App| {
            for _ in 0..100 {
                app.handle_events(&ctx);
                if !app.streams.is_empty() || !app.view.torrents.is_empty() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            panic!("the torrent is not there");
        };
        let mut app = App::new(&ctx, &old).unwrap();
        let torrent = crate::engine::tests::make_named(&tmp.path().join("src"), ["Show 1.mkv", "Show 2.mkv"], None);
        let info = read_torrent(&torrent).unwrap();
        let path = app.begin_stream(&info.id, &info.name, torrent, &info.files[0]);
        app.library.set_progress(&path, 400.0, 1000.0, false);
        app.library_changed();
        listed(&mut app);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "half watched").unwrap();
        drop(app);

        crate::moving::take_over(&old, &new).unwrap();
        let mut app = App::new(&ctx, &new).unwrap();
        listed(&mut app);
        assert_eq!((app.streams.len(), app.view.torrents.len()), (1, 0), "still a stream, not a download");
        let path = new.join(path.strip_prefix(&old).unwrap());
        assert_eq!(app.library.get(&path).unwrap().resume_at(), Some(400.0));
        assert!(path.is_file() && !old.exists());
        assert_eq!(app.settings.port, 26886);
    }

    /// Uses the real site, and saves pictures to `target/screenshots`.
    #[test]
    #[ignore = "needs the network and a graphics driver"]
    fn live_search_for_an_episode_and_a_season() {
        let _turn = drawing();
        let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/screenshots");
        std::fs::create_dir_all(&out).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let settings = Settings { download_dir: tmp.path().join("files"), port_forwarding: false, port: 26885, ..Default::default() };
        settings.save(&tmp.path().join("settings.json")).unwrap();
        let mut h = Harness::builder()
            .with_size([1280.0, 800.0])
            .with_theme(egui::Theme::Dark)
            .allow_missing_glyphs() // titles can be in any script
            .build_eframe(|cc| App::new(&cc.egui_ctx, tmp.path()).unwrap());
        let mut search = |season: &str, episode: &str, complete: bool, picture: &str| {
            let app = h.state_mut();
            app.tab = Tab::Search;
            app.query = "Sousou no Frieren".into();
            app.wanted = WantedFields { season: season.into(), episode: episode.into(), complete, ..Default::default() };
            app.results = None;
            let ctx = h.ctx.clone();
            h.state_mut().search(&ctx);
            for _ in 0..300 {
                h.step();
                if h.state().results.is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            h.run_steps(3);
            h.render().unwrap().save(out.join(picture)).unwrap();
            let found = h.state().results.as_ref().expect("no answer");
            found.releases.iter().map(|r| r.title.clone()).collect::<Vec<_>>()
        };
        let one = search("2", "5", false, "16-episode.png");
        assert!(one.len() > 10 && one.iter().any(|t| t.contains("S02E05")) && one.iter().any(|t| t.contains("- 05")), "{one:#?}");
        let whole = search("1", "", true, "17-complete.png");
        println!("{one:#?}\n{whole:#?}");
        assert!(whole.len() > 20 && whole.iter().any(|t| t.contains("01 ~ 28")) && whole.iter().all(|t| !t.contains("S01E")), "{whole:#?}");
    }

    /// Saves pictures of each page to `target/screenshots`, using a real search.
    /// `cargo test screenshots -- --ignored`
    #[test]
    #[ignore = "needs the network and a graphics driver"]
    fn screenshots() {
        let _turn = drawing();
        let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/screenshots");
        std::fs::create_dir_all(&out).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let settings = Settings { download_dir: tmp.path().join("files"), port_forwarding: false, port: 26881, ..Default::default() };
        settings.save(&tmp.path().join("settings.json")).unwrap();
        let mut h = Harness::builder()
            .with_size([1280.0, 800.0])
            .with_theme(egui::Theme::Dark)
            .allow_missing_glyphs() // titles can be in any script
            .with_step_dt(1.0 / 60.0) // as on a real screen, so animations can be seen
            .build_eframe(|cc| App::new(&cc.egui_ctx, tmp.path()).unwrap());
        fn wait(h: &mut Harness<'_, App>, done: impl Fn(&App) -> bool) {
            for _ in 0..300 {
                h.step();
                if done(h.state()) {
                    return h.run_steps(3);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            panic!("timed out; message: {:?}", h.state().message.as_ref().map(|m| &m.text));
        }
        let save = |h: &mut Harness<'_, App>, name: &str| h.render().unwrap().save(out.join(name)).unwrap();

        assert!(h.state().tab == Tab::Anime, "the first page");
        h.state_mut().tab = Tab::Search;
        h.state_mut().query = "ubuntu".into();
        h.run_steps(2);
        let ctx = h.ctx.clone();
        h.state_mut().search(&ctx);
        wait(&mut h, |a| a.results.is_some());
        save(&mut h, "1-search.png");
        h.get_all_by_label("Download").next().unwrap().hover();
        h.run_steps(45);
        save(&mut h, "13-hover-result.png");

        h.get_all_by_label("Choose files").next().unwrap().click();
        wait(&mut h, |a| !a.view.files.is_empty());
        save(&mut h, "2-downloads.png");

        h.get_by_label("Remove").click();
        h.run_steps(3);
        save(&mut h, "3-remove.png");
        h.get_by_label("Cancel").click();
        h.run_steps(3);

        let show = tmp.path().join("shows");
        std::fs::create_dir_all(&show).unwrap();
        let mut videos = Vec::new();
        for (name, group) in [
            ("[Group] Sousou no Frieren - 01 [1080p].mkv", "Frieren"),
            ("[Group] Sousou no Frieren - 02 [1080p].mkv", "Frieren"),
            ("[Group] Sousou no Frieren - 03 [1080p].mkv", "Frieren"),
            ("[Other] Sousou no Frieren - 10 [720p].mkv", "Frieren 10"),
            ("Kimi no Na wa. (2016) [BD 1080p].mkv", "Film"),
            ("My Holiday Video In Norway 2019.mkv", "Holiday"),
        ] {
            std::fs::write(show.join(name), "x").unwrap();
            videos.push(Finished { path: show.join(name), group: group.into(), size: 734_003_200 });
        }
        let app = h.state_mut();
        app.library.add(videos.clone());
        app.library.set_watched(&videos[0].path, true);
        app.library.set_progress(&videos[1].path, 754.0, 1440.0, false);
        app.library_changed();
        // A real torrent with made-up contents, half watched.
        let torrent = crate::engine::tests::make_named(&tmp.path().join("src"), ["[Group] Ao no Hako S2 - 01.mkv", "[Group] Ao no Hako S2 - 02.mkv"], None);
        let info = read_torrent(&torrent).unwrap();
        let file = info.files[0].clone();
        let streamed = h.state_mut().begin_stream(&info.id, "Example", torrent.clone(), &file);
        h.state_mut().library.set_progress(&streamed, 300.0, 1440.0, false);
        wait(&mut h, |a| !a.streams.is_empty());
        let pictures = |a: &App, art| {
            a.art.iter().filter(|((_, kind), p)| *kind == art && matches!(p, Picture::Ready(_))).count()
        };
        wait(&mut h, |a| pictures(a, Art::Cover) == 3 && !a.looking_up && a.shelf.len() == 3);
        // The stream just started, so its page is open.
        h.get_by_label("Resume episode 1");
        h.get_by_label("Episode 2");
        wait(&mut h, |a| pictures(a, Art::Banner) == 1);
        h.set_size(egui::vec2(1280.0, 1000.0)); // tall enough for the episodes
        h.state_mut().message = None;
        h.run_steps(3);
        save(&mut h, "8-stream.png");
        h.set_size(egui::vec2(1280.0, 800.0));
        // The page's own button, and one for the episode that was started.
        assert_eq!(h.get_all_by_label("Delete").count(), 2);
        h.get_all_by_label("Delete").last().unwrap().click();
        h.run_steps(3);
        wait(&mut h, |a| a.library.get(&streamed).is_none() && a.streams.len() == 1);
        h.get_by_label("Play episode 1");
        h.get_by_label("← Library").click();
        h.run_steps(3);
        for title in ["Blue Box Season 2", "Your Name.", "Frieren: Beyond Journey’s End", "Holiday"] {
            h.get_by_label(title);
        }
        h.get_by_label("Your Name.").hover();
        let mut last = h.render().unwrap();
        let mut moving = 0;
        for i in 0..45 {
            h.step();
            let now = h.render().unwrap();
            moving += usize::from(now != last);
            last = now;
            if i == 10 {
                save(&mut h, "11-hover-midway.png");
            }
        }
        assert!((15..42).contains(&moving), "the hover effect took {moving} frames");
        save(&mut h, "5-watch.png");
        for p in &crate::palettes::PALETTES[1..] {
            h.state_mut().set_theme(&ctx, p.id);
            h.run_steps(3);
            save(&mut h, &format!("theme-{}.png", p.id));
        }
        h.state_mut().set_theme(&ctx, "auto");
        ctx.set_theme(egui::Theme::Dark);
        h.run_steps(3);

        // The history, with one that is still here and one that was streamed.
        let (now, day) = (history::now(), 24 * 60 * 60);
        let past = |path: &Path| Video { path: path.into(), ..Default::default() };
        let app = h.state_mut();
        for (path, at) in [(&videos[5].path, 0), (&videos[4].path, now - 9 * day), (&streamed, now - day), (&videos[0].path, now)] {
            app.history.add(&past(path), at).unwrap();
        }
        h.get_by_label("History").click();
        h.run_steps(45);
        for label in ["TODAY", "YESTERDAY", "EARLIER", "Blue Box Season 2", "Film"] {
            h.get_by_label(label);
        }
        assert_eq!((h.get_all_by_label("Play again").count(), h.get_all_by_label("Find on Nyaa").count()), (3, 1));
        save(&mut h, "22-history.png");
        ctx.set_theme(egui::Theme::Light);
        h.run_steps(3);
        save(&mut h, "23-history-light.png");
        ctx.set_theme(egui::Theme::Dark);
        h.get_all_by_label("Remove").next().unwrap().click();
        h.run_steps(3);
        assert_eq!(h.state().history.entries().len(), 3);
        h.get_by_label("Clear history").click();
        h.run_steps(3);
        save(&mut h, "24-clear-history.png");
        h.get_by_label("Clear").click();
        h.run_steps(3);
        assert_eq!(h.state().history.entries().len(), 0);
        h.get_by_label("Library").click();
        h.run_steps(45);
        h.get_by_label("Frieren: Beyond Journey’s End").click();
        h.run_steps(3);
        wait(&mut h, |a| pictures(a, Art::Banner) == 2);
        h.get_by_label("Resume episode 2");
        h.get_by_label("Resume 12:34");
        h.get_by_label("Episode 10");
        save(&mut h, "9-show.png");
        h.get_by_label("Resume 12:34").hover();
        h.run_steps(45);
        save(&mut h, "12-hover-row.png");
        // The way back stays in view, and works, at the bottom of the page.
        let top = h.get_by_label("← Library").rect();
        let before = h.get_by_label("Resume 12:34").rect().top();
        h.get_by_label("Episode 10").scroll_to_me();
        h.run_steps(45);
        assert!(h.get_by_label("Resume 12:34").rect().top() < before - 50.0, "the page scrolled");
        assert!((h.get_by_label("← Library").rect().min - top.min).length() < 1.0);
        save(&mut h, "19-back-button.png");
        h.get_by_label("← Library").click();
        h.run_steps(3);
        assert!(h.state().open.is_none());
        h.get_by_label("Frieren: Beyond Journey’s End").click();
        h.run_steps(45);
        h.get_by_label("Wrong show?").click();
        h.run_steps(2);
        wait(&mut h, |a| a.fix.as_ref().is_some_and(|f| f.found.is_some()));
        save(&mut h, "7-fix.png");
        h.get_by_label("Cancel").click();
        h.run_steps(3);
        ctx.set_theme(egui::Theme::Light);
        h.run_steps(3);
        save(&mut h, "10-light.png");
        ctx.set_theme(egui::Theme::Dark);
        h.state_mut().delete_stream(&info.id);
        h.state_mut().stream_ready(&ctx, torrent, info);
        h.run_steps(3);
        save(&mut h, "6-pick.png");
        h.get_by_label("Close").click();
        h.run_steps(3);

        h.get_by_label("Settings").click();
        h.run_steps(3);
        save(&mut h, "4-settings.png");

        // Chosen by hand: applies at once, and is still there next time.
        h.set_size(egui::vec2(1280.0, 1000.0));
        h.run_steps(3);
        h.get_by_label("Tachibana Hinano").click();
        h.run_steps(45);
        save(&mut h, "25-themes.png");
        assert_eq!(Settings::load(&tmp.path().join("settings.json")).0.theme, "hinano");
        assert!(h.state().draft == h.state().settings);
        h.get_by_label("Tachibana Hinano Light").click();
        h.run_steps(45);
        assert!(!ctx.global_style().visuals.dark_mode);
        save(&mut h, "26-themes-light.png");
        h.get_by_label("AniList").click();
        h.run_steps(3);
        assert_eq!(h.state().settings.theme, "auto");
    }
}
