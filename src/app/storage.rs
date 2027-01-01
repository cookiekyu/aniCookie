//! The room that videos take: the Storage settings, cleaning up, and the warning when a drive is full.

use super::*;
use crate::storage;

/// How often the numbers are read again while the settings are open.
const EVERY: Duration = Duration::from_secs(5);
/// How often to look for streams that were not played for long.
const EXPIRE_EVERY: Duration = Duration::from_secs(60);

/// What was measured. Watching goes on meanwhile, so check again before deleting anything.
pub(super) struct Usage {
    /// Each streamed torrent, and what it takes.
    streams: Vec<(String, u64)>,
    /// Downloaded videos that are complete and still there.
    downloads: Vec<(PathBuf, u64)>,
    watched: Vec<(PathBuf, u64)>,
    drives: Vec<Drive>,
}

/// A drive that videos are on, or will be on.
struct Drive {
    name: String,
    free: u64,
    all: u64,
    /// What the videos of this app take.
    ours: u64,
}

impl Usage {
    /// A bar for each drive, and one for what the videos of this app consist of.
    fn show(&self, ui: &mut Ui) {
        let c = colors(ui);
        let part = |name, value: u64, color| theme::Part { name, value, text: size(value as i64), color };
        for d in &self.drives {
            let used = d.all.saturating_sub(d.free);
            ui.horizontal(|ui| {
                theme::name(ui, &format!("Drive {}", d.name));
                ui.weak(format!("{} free of {}", size(d.free as i64), size(d.all as i64)));
            });
            let grey = c.panel.lerp_to_gamma(c.text, 0.6);
            theme::bar(ui, &d.name, &[
                part("AniCookie videos", d.ours, c.accent),
                part("Everything else", used.saturating_sub(d.ours), grey),
                part("Free", d.free, c.panel.lerp_to_gamma(c.text, 0.2)),
            ]);
            ui.add_space(8.0);
        }
        let (streams, all, watched) = (total(&self.streams), total(&self.downloads), total(&self.watched));
        ui.horizontal(|ui| {
            theme::name(ui, "AniCookie videos");
            ui.weak(if streams + all == 0 { "Nothing here yet".into() } else { format!("{} in total", size((streams + all) as i64)) });
        });
        let [first, second, third] = theme::series(ui);
        theme::bar(ui, "videos", &[
            part("Unfinished streams", streams, first),
            part("Watched downloads", watched, second),
            part("Downloads to watch", all.saturating_sub(watched), third),
        ]);
        ui.add_space(12.0);
    }
}

fn total<T>(of: &[(T, u64)]) -> u64 {
    of.iter().map(|(_, n)| n).sum()
}

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// What to delete, once you agree.
#[derive(Clone)]
enum Clean {
    Streams(Vec<(String, u64)>),
    Watched(Vec<(PathBuf, u64)>),
}

/// What to do if there is room, or if you want it anyway.
pub(super) enum Then {
    Add { hash: String, title: String, data: Vec<u8>, save_path: PathBuf },
    Stream { id: String, name: String, data: Vec<u8>, file: FileEntry },
    Play(PathBuf),
    Resume(String),
}

/// Something that does not fit, while you are asked about it.
struct Tight {
    name: String,
    drive: String,
    need: u64,
    free: u64,
    then: Then,
}

#[derive(Default)]
pub(super) struct Storage {
    usage: Option<Usage>,
    reading: bool,
    read: Option<Instant>,
    asking: Option<Clean>,
    tight: Vec<Tight>,
    /// Followed episodes you said no to. They are offered again the next time the app starts.
    pub(super) declined: HashSet<String>,
    expired: Option<Instant>,
    /// Stands in for the free space of every drive.
    #[cfg(test)]
    pretend: Option<u64>,
}

impl App {
    fn free(&self, path: &Path) -> Option<u64> {
        #[cfg(test)]
        if self.storage.pretend.is_some() {
            return self.storage.pretend;
        }
        storage::space(path).map(|(free, _)| free)
    }

    /// Does it, or asks first if `need` more bytes do not fit next to what is already on its way.
    pub(super) fn if_it_fits(&mut self, ctx: &egui::Context, name: &str, folder: &Path, need: u64, then: Then) {
        let drive = storage::drive(folder);
        let coming: i64 = self
            .view
            .torrents
            .iter()
            .chain(&self.streams)
            // While files are being checked, it is not known yet what is missing.
            .filter(|t| !stopped(t.state) && t.state != State::Checking && storage::drive(Path::new(&t.save_path)) == drive)
            .map(|t| (t.wanted - t.done).max(0))
            .sum();
        match self.free(folder).map(|f| f.saturating_sub(coming as u64)) {
            Some(free) if need > free => {
                if let Then::Add { hash, .. } = &then {
                    self.fetching.insert(hash.clone()); // so it is not fetched again meanwhile
                }
                self.storage.tight.push(Tight { name: name.into(), drive, need, free, then });
            }
            _ => self.go_on(ctx, then),
        }
    }

    /// Adds a torrent, if there is room for the part that is not there yet.
    pub(super) fn add_if_it_fits(&mut self, ctx: &egui::Context, title: String, data: Vec<u8>, save_path: PathBuf) {
        // The engine tells what is wrong with a damaged one.
        let (hash, files) = read_torrent(&data).map(|i| (i.id, i.files)).unwrap_or_default();
        let missing = |f: &FileEntry| (f.size as u64).saturating_sub(storage::on_disk(&save_path.join(&f.path)));
        let need = files.iter().map(missing).sum();
        let (name, folder) = (title.clone(), save_path.clone());
        self.if_it_fits(ctx, &name, &folder, need, Then::Add { hash, title, data, save_path });
    }

    fn go_on(&mut self, ctx: &egui::Context, then: Then) {
        match then {
            Then::Add { hash, title, data, save_path } => {
                self.took(&hash);
                self.engine.send(Command::AddFile { data, save_path, paused: false });
                self.info(format!("Added {title}"));
            }
            Then::Stream { id, name, data, file } => {
                let path = self.begin_stream(&id, &name, data, &file);
                self.play_stream(ctx, &path);
            }
            Then::Play(path) => self.play_stream(ctx, &path),
            Then::Resume(id) => self.engine.send(Command::Resume(id)),
        }
    }

    pub(super) fn tight_dialog(&mut self, ctx: &egui::Context) {
        let Some(t) = self.storage.tight.first() else { return };
        let (mut anyway, mut cancel) = (false, false);
        let modal = theme::modal(ctx, "tight").show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading(format!("Not enough space on {}", t.drive));
            ui.add_space(4.0);
            ui.label(&t.name);
            ui.add_space(4.0);
            ui.label(format!("It needs {}. There is {} left, after what your other downloads still need.", size(t.need as i64), size(t.free as i64)));
            ui.weak("You can free some space under Storage in Settings.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let text = if matches!(t.then, Then::Add { .. } | Then::Resume(_)) { "Download anyway" } else { "Stream anyway" };
                cancel = ui.add(theme::primary("Cancel")).clicked();
                anyway = button(ui, text).clicked();
            });
        });
        if !anyway && !cancel && !modal.should_close() {
            return;
        }
        let t = self.storage.tight.remove(0);
        if let Then::Add { hash, .. } = &t.then {
            self.fetching.remove(hash);
            if !anyway {
                self.storage.declined.insert(hash.clone());
            }
        }
        if anyway {
            self.go_on(ctx, t.then);
        }
    }

    /// Deletes the streams that were not played for as long as the settings say.
    pub(super) fn expire_streams(&mut self) {
        if !self.settings.expire_streams || self.storage.expired.is_some_and(|t| t.elapsed() < EXPIRE_EVERY) {
            return;
        }
        self.storage.expired = Some(Instant::now());
        let days = self.settings.expire_days.max(1);
        let old = |t: &&TorrentStatus| {
            let of_torrent = |v: &&Video| v.stream.as_ref().is_some_and(|s| s.torrent == t.id);
            let played = self.library.streams().filter(of_torrent).map(|v| v.used).max().unwrap_or(0);
            let last = played.max(t.added.max(0) as u64);
            !self.is_playing(&t.id) && history::now().saturating_sub(last) >= u64::from(days) * 24 * 60 * 60
        };
        let old: Vec<String> = self.streams.iter().filter(old).map(|t| t.id.clone()).collect();
        if !old.is_empty() {
            self.info(format!("Deleted {} not played for {}", count(old.len(), "stream"), count(days as usize, "day")));
            self.delete_streams(&old);
        }
    }

    fn delete_streams(&mut self, ids: &[String]) {
        for id in ids {
            if self.open.as_ref() == Some(&stream_page(id)) {
                self.open = None;
            }
            self.delete_stream(id);
        }
        self.storage.read = None;
    }

    /// Measures on another thread, because there can be many files.
    fn measure(&mut self, ctx: &egui::Context) {
        if self.storage.reading || self.storage.read.is_some_and(|t| t.elapsed() < EVERY) {
            return;
        }
        self.storage.reading = true;
        // Finished ones are only listed; there is nothing left to clear.
        let finished = |t: &&TorrentStatus| self.stream_shelf(t).videos.iter().all(|(v, _)| v.watched);
        let streams: Vec<_> = self.streams.iter().filter(|t| !finished(t)).map(|t| (t.id.clone(), PathBuf::from(&t.save_path))).collect();
        let videos: Vec<_> = self.library.downloads().map(|v| (v.path.clone(), v.watched)).collect();
        let folders = [self.settings.download_dir.clone(), self.streams_dir.clone()];
        self.spawn(ctx, move || {
            let of_streams: Vec<_> = streams.iter().map(|(_, path)| (path.clone(), storage::folder(path))).collect();
            let mut usage = Usage {
                streams: streams.into_iter().zip(&of_streams).map(|((id, _), (_, bytes))| (id, *bytes)).collect(),
                downloads: Vec::new(),
                watched: Vec::new(),
                drives: Vec::new(),
            };
            for (path, watched) in videos.into_iter().filter(|(p, _)| p.is_file()) {
                let bytes = storage::on_disk(&path);
                if watched {
                    usage.watched.push((path.clone(), bytes));
                }
                usage.downloads.push((path, bytes));
            }
            let videos = || of_streams.iter().chain(&usage.downloads);
            for folder in folders.iter().chain(videos().map(|(path, _)| path)) {
                let name = storage::drive(folder);
                if usage.drives.iter().all(|d| d.name != name)
                    && let Some((free, all)) = storage::space(folder)
                {
                    let ours = videos().filter(|(path, _)| storage::drive(path) == name).map(|(_, bytes)| bytes).sum();
                    usage.drives.push(Drive { name, free, all, ours });
                }
            }
            Some(Event::Measured(usage))
        });
    }

    pub(super) fn measured(&mut self, usage: Usage) {
        self.storage.usage = Some(usage);
        self.storage.reading = false;
        self.storage.read = Some(Instant::now());
    }

    pub(super) fn storage_settings(&mut self, ui: &mut Ui) {
        self.measure(ui.ctx());
        if let Some(usage) = &self.storage.usage {
            usage.show(ui);
        }
        egui::Grid::new("Storage").num_columns(2).min_col_width(140.0).spacing([24.0, 12.0]).show(ui, |ui| self.storage_rows(ui));
    }

    fn storage_rows(&mut self, ui: &mut Ui) {
        let mut clean = None;
        let usage = self.storage.usage.as_ref();
        theme::name(ui, "Unfinished streams");
        ui.horizontal(|ui| {
            let Some(u) = usage else {
                ui.weak("Measuring…");
                return;
            };
            let idle: Vec<_> = u.streams.iter().filter(|(id, _)| !self.is_playing(id)).cloned().collect();
            ui.label(format!("{} in {}", size(total(&u.streams) as i64), count(u.streams.len(), "stream")));
            if ui.add_enabled(!idle.is_empty(), Button::new("Clear unfinished streams…")).clicked() {
                clean = Some(Clean::Streams(idle));
            }
        });
        ui.end_row();

        theme::name(ui, "Downloaded videos");
        ui.horizontal(|ui| {
            let Some(u) = usage else {
                ui.weak("Measuring…");
                return;
            };
            let (all, watched) = (size(total(&u.downloads) as i64), size(total(&u.watched) as i64));
            ui.label(format!("{all} in {}, {watched} of it watched", count(u.downloads.len(), "video")));
            if ui.add_enabled(!u.watched.is_empty(), Button::new("Delete watched downloads…")).clicked() {
                clean = Some(Clean::Watched(u.watched.clone()));
            }
        });
        ui.end_row();

        theme::name(ui, "Old streams");
        ui.horizontal(|ui| {
            let d = &mut self.draft;
            let label = checkbox(ui, &mut d.expire_streams, "Delete streams I have not played for");
            let suffix = if d.expire_days == 1 { " day" } else { " days" };
            let days = egui::DragValue::new(&mut d.expire_days).range(1..=365).suffix(suffix);
            ui.add_enabled(d.expire_streams, theme::Soft(days)).labelled_by(label.id);
        });
        ui.end_row();
        if clean.is_some() {
            self.storage.asking = clean;
        }
    }

    pub(super) fn clean_dialog(&mut self, ctx: &egui::Context) {
        let Some(clean) = &self.storage.asking else { return };
        let (heading, text, names, bytes) = match clean {
            Clean::Streams(all) => {
                let name = |id: &String| self.streams.iter().find(|t| t.id == *id).map_or_else(String::new, |t| t.name.clone());
                let names: Vec<String> = all.iter().map(|(id, _)| name(id)).collect();
                (format!("Delete {}?", count(all.len(), "unfinished stream")), "You lose your place in them. This cannot be undone.", names, total(all))
            }
            Clean::Watched(all) => {
                let names = all.iter().map(|(p, _)| file_name(&p.to_string_lossy()).to_owned()).collect();
                (
                    format!("Delete {}?", count(all.len(), "watched video")),
                    "They are deleted permanently and are no longer seeded. A torrent with nothing else to keep is removed, with its subtitles. This cannot be undone.",
                    names,
                    total(all),
                )
            }
        };
        let (mut confirm, mut cancel) = (false, false);
        let modal = theme::modal(ctx, "clean").show(ctx, |ui| {
            ui.set_width(560.0);
            ui.heading(heading);
            ui.add_space(4.0);
            ui.label(text);
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                for name in &names {
                    ui.add(egui::Label::new(RichText::new(name).weak()).truncate());
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                confirm = ui.add(theme::primary(format!("Delete, frees {}", size(bytes as i64)))).clicked();
                cancel = button(ui, "Cancel").clicked();
            });
        });
        if !confirm {
            if cancel || modal.should_close() {
                self.storage.asking = None;
            }
            return;
        }
        // Something may have been played or unticked since the numbers were read.
        match self.storage.asking.take() {
            Some(Clean::Streams(all)) => {
                let ids: Vec<String> = all.into_iter().map(|(id, _)| id).filter(|id| !self.is_playing(id)).collect();
                self.delete_streams(&ids);
                self.info(format!("Deleted {}", count(ids.len(), "stream")));
            }
            Some(Clean::Watched(all)) => {
                let still = |p: &PathBuf| self.library.get(p).is_some_and(|v| v.watched) && !self.in_player(p);
                let paths: Vec<PathBuf> = all.into_iter().map(|(p, _)| p).filter(still).collect();
                self.info(format!("Deleting {}", count(paths.len(), "watched video")));
                self.engine.send(Command::DeleteVideos(paths));
                (self.shelf_read, self.storage.read) = (None, None);
            }
            None => {}
        }
    }
}

#[cfg(test)]
impl App {
    /// Shows made-up numbers from now on, for pictures.
    pub(super) fn example_usage(&mut self) {
        let gib = 1u64 << 30;
        let videos: Vec<_> = (1..=12).map(|i| (PathBuf::from(format!("[Group] A show with a name - {i:02} [1080p].mkv")), gib * 7 / 5)).collect();
        let drives = vec![Drive { name: "C:".into(), free: 327 * gib, all: 930 * gib, ours: 21 * gib }];
        self.measured(Usage { streams: vec![("a".into(), 3 * gib), ("b".into(), gib)], watched: videos[..9].into(), downloads: videos, drives });
        self.storage.reading = true; // keeps these numbers
    }

    pub(super) fn is_measured(&self) -> bool {
        self.storage.usage.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::make_named;
    use egui_kittest::{Harness, kittest::Queryable};

    fn open(dir: &Path, port: u16) -> Harness<'static, App> {
        let settings = Settings { download_dir: dir.join("files"), port_forwarding: false, anilist: false, port, ..Default::default() };
        settings.save(&dir.join("settings.json")).unwrap();
        let dir = dir.to_owned();
        Harness::builder()
            .with_size([1280.0, 800.0])
            .with_theme(egui::Theme::Dark)
            .allow_missing_glyphs()
            .build_eframe(move |cc| App::new(&cc.egui_ctx, &dir).unwrap())
    }

    fn wait(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) {
        for _ in 0..200 {
            h.step();
            if done(h.state()) {
                return h.run_steps(2);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("timed out: {what}; message: {:?}", h.state().message.as_ref().map(|m| &m.text));
    }

    /// Presses a button whose dialog or numbers may still be on their way.
    fn press(h: &mut Harness<'_, App>, label: &str) {
        h.get_by_label(label).click();
        h.run_steps(3);
    }

    fn remeasure(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&Usage) -> bool) {
        for _ in 0..50 {
            h.state_mut().storage.read = None;
            h.run_steps(2);
            wait(h, what, |a| !a.storage.reading);
            if h.state().storage.usage.as_ref().is_some_and(&done) {
                return h.run_steps(2);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("the numbers never fit: {what}");
    }

    #[test]
    fn deletes_watched_downloads_and_keeps_the_rest() {
        let tmp = tempfile::tempdir().unwrap();
        let files = tmp.path().join("files");
        let mut h = open(tmp.path(), 26896);
        // The files are there already, so these are complete at once.
        let pack = make_named(&files, ["Show 1.mkv", "Show 2.mkv"], None);
        let film = make_named(&files, ["Film.mkv", "Film.ass"], None);
        let album = make_named(&files, ["Clip.mkv", "Song.flac"], None);
        let root = files.join("パック");
        let path = |name: &str| root.join(name);
        std::fs::write(path("Alone.mkv"), "x").unwrap();
        std::fs::write(path("Unwatched.mkv"), "x").unwrap();
        for data in [pack, film, album] {
            h.state().engine.send(Command::AddFile { data, save_path: files.clone(), paused: false });
        }
        wait(&mut h, "complete", |a| a.library.downloads().count() == 4 && a.view.torrents.iter().all(|t| t.state == State::Seeding));
        let app = h.state_mut();
        app.library.add(["Alone.mkv", "Unwatched.mkv"].map(|n| Finished { path: path(n), group: String::new(), size: 1 }).into());
        for name in ["Show 1.mkv", "Film.mkv", "Clip.mkv", "Alone.mkv"] {
            app.library.set_watched(&path(name), true);
        }
        app.tab = Tab::Settings;
        app.options.open(options::Category::Storage);
        remeasure(&mut h, "four watched", |u| u.watched.len() == 4 && u.downloads.len() == 6 && total(&u.downloads) > total(&u.watched));

        press(&mut h, "Delete watched downloads…");
        h.get_by_label("Delete 4 watched videos?");
        press(&mut h, "Cancel");
        assert!(path("Show 1.mkv").exists() && h.state().storage.asking.is_none());

        // Unticked while being asked: that one stays.
        press(&mut h, "Delete watched downloads…");
        h.state_mut().library.set_watched(&path("Alone.mkv"), false);
        let label = format!("Delete, frees {}", size(total(&h.state().storage.usage.as_ref().unwrap().watched) as i64));
        press(&mut h, &label);
        wait(&mut h, "deleted", |a| !path("Show 1.mkv").exists() && !path("Film.mkv").exists() && !path("Clip.mkv").exists() && a.view.torrents.len() == 2);
        wait(&mut h, "subtitles went too", |_| !path("Film.ass").exists());
        for name in ["Show 2.mkv", "Song.flac", "Alone.mkv", "Unwatched.mkv"] {
            assert!(path(name).exists(), "{name}");
        }
        wait(&mut h, "the rest is seeded again", |a| a.view.torrents.iter().all(|t| t.state == State::Seeding && t.progress == 1.0));
        assert!(!path("Show 1.mkv").exists(), "not downloaded again");
        assert!(h.state().library.get(&path("Show 1.mkv")).unwrap().watched, "still counts as watched");

        // The last one of a torrent, and one without a torrent.
        for name in ["Show 2.mkv", "Alone.mkv"] {
            h.state_mut().library.set_watched(&path(name), true);
        }
        remeasure(&mut h, "two watched", |u| u.watched.len() == 2);
        press(&mut h, "Delete watched downloads…");
        let label = format!("Delete, frees {}", size(total(&h.state().storage.usage.as_ref().unwrap().watched) as i64));
        press(&mut h, &label);
        wait(&mut h, "all deleted", |a| a.view.torrents.len() == 1 && !path("Show 2.mkv").exists() && !path("Alone.mkv").exists());
        assert!(path("Song.flac").exists() && path("Unwatched.mkv").exists());
        assert!(!h.state().message.as_ref().is_some_and(|m| m.error), "{:?}", h.state().message.as_ref().map(|m| &m.text));
    }

    #[test]
    fn clears_streams_by_hand_and_by_age() {
        let tmp = tempfile::tempdir().unwrap();
        let mut h = open(tmp.path(), 26897);
        let stream = |h: &mut Harness<'_, App>, names: [&str; 2]| {
            let data = make_named(&tmp.path().join("src"), names, None);
            let info = read_torrent(&data).unwrap();
            let path = h.state_mut().begin_stream(&info.id, &info.name, data, &info.files[0]);
            let before = h.state().streams.len();
            wait(h, "listed", |a| a.streams.len() == before + 1);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, vec![1; 300_000]).unwrap();
            path
        };
        let (old, new) = (stream(&mut h, ["Old 1.mkv", "Old 2.mkv"]), stream(&mut h, ["New 1.mkv", "New 2.mkv"]));
        let long_ago = history::now() - 15 * 24 * 60 * 60;
        h.state_mut().library.set_used(&old, long_ago);
        let check = |h: &mut Harness<'_, App>| {
            // As if both were added long ago, so that only playing them counts.
            for t in &mut h.state_mut().streams {
                t.added = 0;
            }
            h.state_mut().storage.expired = None;
            h.state_mut().expire_streams();
        };
        check(&mut h);
        assert_eq!(h.state().library.streams().count(), 2, "off by default");
        h.state_mut().settings.expire_streams = true;
        h.state_mut().playing.insert(old.clone());
        check(&mut h);
        assert_eq!(h.state().library.streams().count(), 2, "it is playing");
        h.state_mut().playing.clear();
        check(&mut h);
        wait(&mut h, "expired", |a| !old.exists() && a.streams.len() == 1);
        assert!(new.exists() && h.state().library.get(&new).is_some());

        h.state_mut().tab = Tab::Settings;
        h.state_mut().options.open(options::Category::Storage);
        remeasure(&mut h, "one stream", |u| u.streams.len() == 1 && total(&u.streams) > 0);
        press(&mut h, "Clear unfinished streams…");
        h.get_by_label("Delete 1 unfinished stream?");
        let label = format!("Delete, frees {}", size(total(&h.state().storage.usage.as_ref().unwrap().streams) as i64));
        press(&mut h, &label);
        wait(&mut h, "cleared", |a| a.streams.is_empty() && !new.exists());
        assert_eq!(h.state().library.streams().count(), 0);
    }

    #[test]
    fn asks_before_filling_the_drive() {
        let tmp = tempfile::tempdir().unwrap();
        let mut h = open(tmp.path(), 26898);
        let ctx = h.ctx.clone();
        let data = make_named(&tmp.path().join("src"), ["Show 1.mkv", "Show 2.mkv"], None);
        let id = read_torrent(&data).unwrap().id;
        let add = |h: &mut Harness<'_, App>| {
            let event = Event::Fetched { hash: id.clone(), title: "A show".into(), paused: false, save_path: tmp.path().join("files"), result: Ok(data.clone()) };
            h.state_mut().tx.send(event).unwrap();
            h.run_steps(4);
        };
        h.state_mut().storage.pretend = Some(1000);
        add(&mut h);
        h.get_by_label_contains("Not enough space on");
        assert!(h.state().fetching.contains(&id) && h.state().view.torrents.is_empty());
        press(&mut h, "Cancel");
        assert!(h.state().storage.declined.contains(&id) && !h.state().fetching.contains(&id) && h.state().storage.tight.is_empty());

        // A stream asks too.
        let info = read_torrent(&data).unwrap();
        h.state_mut().stream_ready(&ctx, data.clone(), info.clone());
        h.state_mut().stream_from_pack(&ctx, info.files[0].index);
        h.run_steps(3);
        h.get_by_label("Stream anyway");
        press(&mut h, "Cancel");
        assert!(h.state().library.streams().next().is_none());

        add(&mut h);
        press(&mut h, "Download anyway");
        wait(&mut h, "added", |a| a.view.torrents.len() == 1 && a.view.torrents[0].state == State::Downloading);

        // What that one still needs counts, so the next does not fit in what looks free.
        let need = h.state().view.torrents[0].wanted as u64;
        h.state_mut().storage.pretend = Some(need + 10);
        h.state_mut().if_it_fits(&ctx, "Next", tmp.path(), 11, Then::Resume(id.clone()));
        assert_eq!(h.state().storage.tight.len(), 1);
        h.state_mut().storage.tight.clear();
        h.state_mut().if_it_fits(&ctx, "Next", tmp.path(), 10, Then::Resume(id.clone()));
        assert!(h.state().storage.tight.is_empty());

        // With room, it is added without asking.
        h.state_mut().storage.pretend = None;
        let other = make_named(&tmp.path().join("src"), ["Other 1.mkv", "Other 2.mkv"], None);
        h.state_mut().add_if_it_fits(&ctx, "Other".into(), other, tmp.path().join("files"));
        wait(&mut h, "added at once", |a| a.view.torrents.len() == 2);
    }

    /// Saves pictures to `target/screenshots`.
    #[test]
    #[ignore = "needs a graphics driver"]
    fn storage_pictures() {
        let _turn = crate::app::tests::drawing();
        let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/screenshots");
        std::fs::create_dir_all(&out).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let mut h = open(tmp.path(), 26899);
        let gib = 1u64 << 30;
        h.state_mut().tab = Tab::Settings;
        h.state_mut().options.open(options::Category::Storage);
        wait(&mut h, "measured", |a| a.storage.usage.is_some());
        h.state_mut().example_usage();
        for theme in ["hinano", "hinano-light", "nord", "auto"] {
            let ctx = h.ctx.clone();
            h.state_mut().set_theme(&ctx, theme);
            h.run_steps(60);
            h.render().unwrap().save(out.join(format!("43-storage-{theme}.png"))).unwrap();
        }
        h.render().unwrap().save(out.join("40-storage.png")).unwrap();
        press(&mut h, "Delete watched downloads…");
        h.run_steps(30);
        h.render().unwrap().save(out.join("41-storage-delete.png")).unwrap();
        press(&mut h, "Cancel");
        h.state_mut().storage.pretend = Some(gib);
        let ctx = h.ctx.clone();
        h.state_mut().if_it_fits(&ctx, "[Group] A show with a name (01-12) [1080p]", tmp.path(), 17 * gib, Then::Resume("x".into()));
        h.run_steps(30);
        h.render().unwrap().save(out.join("42-storage-full.png")).unwrap();
    }
}
