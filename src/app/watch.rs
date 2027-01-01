//! The Watch page: cover cards for every show, and a page per show with its episodes.

use super::upnext::Next;
use super::*;
use crate::theme::{Card, CardClicks, column, cover_fit, grid, panel, parse_color, section, shade};
use eframe::egui::{Rect, pos2, vec2};

/// What was pressed, carried out once the page is drawn.
enum Act {
    Open(String),
    Back,
    /// A show's videos, and which one to start with.
    Play(Vec<PathBuf>, usize),
    Stream(Video),
    Mark(PathBuf, bool),
    /// Everything that was streamed of a show.
    Delete(Vec<String>),
    /// Looks for the next episode on Nyaa.
    Find(Show, u32),
    /// Streams it right away.
    Next(Next),
    /// One episode of a stream.
    DeleteEpisode(Video),
    Fix(Fix),
    History(bool),
    Past(past::Act),
}

impl Shelf {
    /// The first video from the latest one on that is not watched yet, or the first one.
    pub(super) fn next(&self) -> usize {
        let from = self.latest.unwrap_or(0);
        let unwatched = |i: &usize| !self.videos[*i].0.watched;
        (from..self.videos.len()).chain(0..from).find(unwatched).unwrap_or(0)
    }

    fn left(&self) -> usize {
        self.videos.iter().filter(|(v, _)| !v.watched).count()
    }

    /// The episode you are at, and how many the show has if known: the next one to watch, or the
    /// last one here when all are watched. `None` for films and files without a number.
    fn at(&self) -> Option<(&Video, u32, Option<u32>)> {
        let show = self.show.as_ref().filter(|s| !s.is_film())?;
        let (v, n) = match self.left() {
            0 => self.videos.iter().filter(|(_, n)| n.is_some()).max_by_key(|(_, n)| *n)?,
            _ => self.videos.get(self.next())?,
        };
        // Some releases keep counting from earlier seasons, which does not fit this season's total.
        let n = (*n)?;
        Some((v, n, show.episodes.filter(|all| (1..=*all).contains(&n))))
    }

    /// Through the whole show if its length is known, otherwise through the videos here.
    fn progress(&self) -> f32 {
        match self.at() {
            Some((v, n, Some(all))) => ((n - 1) as f32 + played(v)) / all as f32,
            // A full bar would look like the end of the show.
            Some((_, _, None)) if self.left() == 0 => 0.0,
            _ => self.videos.iter().map(|(v, _)| played(v)).sum::<f32>() / self.videos.len().max(1) as f32,
        }
    }

    /// For example `Episode 3 of 12, at 10:24`.
    fn progress_text(&self) -> Option<String> {
        let (v, n, all) = self.at()?;
        if v.watched && all == Some(n) {
            return Some("Finished".into());
        }
        let mut text = format!("Episode {n}");
        if let Some(all) = all {
            text += &format!(" of {all}");
        }
        if v.watched {
            text += " watched";
        } else if let Some(at) = v.resume_at() {
            text += &format!(", at {}", clock(at));
        }
        Some(text)
    }

    /// The episode after the last one here, if there can be one yet.
    fn after(&self) -> Option<(&Show, u32)> {
        let next = self.videos.iter().filter_map(|(_, n)| *n).max()? + 1;
        Some((self.can_have(next)?, next))
    }

    /// The show, if it has this episode and it has aired.
    pub(super) fn can_have(&self, episode: u32) -> Option<&Show> {
        let show = self.show.as_ref().filter(|s| !s.is_film())?;
        let exists = show.episodes.is_none_or(|all| episode <= all) && show.next.is_none_or(|(coming, _)| episode < coming);
        exists.then_some(show)
    }

    /// What to go on with when everything here is watched.
    fn up_next(&self) -> Option<(u32, Next)> {
        let (show, episode) = self.after().filter(|_| self.left() == 0)?;
        let (seen, _) = self.videos.iter().find(|(_, n)| *n == Some(episode - 1))?;
        Some((episode, Next::Find { show: show.clone(), episode, seen: seen.clone() }))
    }

    /// For example `Resume episode 2`.
    fn play_text(&self) -> String {
        let Some((v, episode)) = self.videos.get(self.next()) else { return String::new() };
        let verb = if v.resume_at().is_some() {
            "Resume"
        } else if v.watched {
            "Play again"
        } else {
            "Play"
        };
        match episode {
            Some(n) if !v.watched && self.show.as_ref().is_some_and(|s| !s.is_film()) => format!("{verb} episode {n}"),
            _ => verb.into(),
        }
    }

    fn play_from(&self, index: usize) -> Act {
        Act::Play(self.videos.iter().map(|(v, _)| v.path.clone()).collect(), index)
    }
}

fn played(v: &Video) -> f32 {
    match v.resume_at() {
        Some(at) => (at / v.duration.max(1.0)) as f32,
        None => f32::from(u8::from(v.watched)),
    }
}

impl App {
    /// Describes one stream the way downloaded shows are described.
    pub(super) fn stream_shelf(&self, t: &TorrentStatus) -> Shelf {
        let latest = self.library.streams().find(|v| v.stream.as_ref().is_some_and(|s| s.torrent == t.id));
        let mut videos: Vec<_> = self.stream_videos(t).into_iter().map(|v| (titles::guess(&v).episode, v)).collect();
        if videos.is_empty() {
            videos.extend(latest.map(|v| (titles::guess(v).episode, v.clone())));
        }
        let video = latest.or(videos.first().map(|(_, v)| v));
        let guess = video.map(titles::guess).unwrap_or_default();
        let key = guess.key();
        let show = key.as_deref().filter(|_| self.settings.anilist).and_then(|k| self.shows.get(k)).cloned();
        let single = video.filter(|_| videos.len() == 1).map(Video::name);
        let title = show.as_ref().map_or_else(|| single.unwrap_or_else(|| t.name.clone()), |s| s.title().to_owned());
        let latest = latest.map(|v| v.path.clone());
        let mut videos: Vec<_> = videos.into_iter().map(|(n, v)| (v, n)).collect();
        if show.is_some() {
            by_episode(&mut videos);
        }
        Shelf {
            id: stream_page(&t.id),
            title,
            show,
            keys: key.into_iter().collect(),
            latest: videos.iter().position(|(v, _)| Some(&v.path) == latest.as_ref()),
            videos,
        }
    }

    /// The streams, with those of the same show together.
    pub(super) fn stream_shelves(&self) -> Vec<(Shelf, Vec<TorrentStatus>)> {
        let mut all: Vec<(Shelf, Vec<TorrentStatus>)> = Vec::new();
        for t in &self.streams {
            let shelf = self.stream_shelf(t);
            let same = |s: &Shelf| match (&s.show, &shelf.show) {
                (Some(a), Some(b)) => a.id == b.id,
                (None, None) => s.keys.iter().any(|k| shelf.keys.contains(k)),
                _ => false,
            };
            let Some((into, torrents)) = all.iter_mut().find(|(s, _)| same(s)) else {
                all.push((shelf, vec![t.clone()]));
                continue;
            };
            torrents.push(t.clone());
            into.videos.extend(shelf.videos);
            by_episode(&mut into.videos);
            into.keys.extend(shelf.keys.into_iter().filter(|k| !into.keys.contains(k)).collect::<Vec<_>>());
            into.latest = self.library.streams().find_map(|v| into.videos.iter().position(|(w, _)| w.path == v.path));
            if into.show.is_none()
                && let Some(name) = into.videos.first().and_then(|(v, _)| titles::guess(v).titles.into_iter().next())
            {
                into.title = name;
            }
        }
        all
    }

    pub(super) fn watch_tab(&mut self, ui: &mut Ui) {
        let shelves = std::mem::take(&mut self.shelf);
        let streams = self.stream_shelves();
        let open = self.open.clone();
        let is_open = |s: &Shelf| Some(&s.id) == open.as_ref();
        let stream = streams.iter().find(|(_, all)| all.iter().any(|t| Some(stream_page(&t.id)) == open));
        let page = stream.map(|(s, all)| (s, Some(&all[..]))).or_else(|| shelves.iter().find(|s| is_open(s)).map(|s| (s, None)));
        let mut act = None;
        if let Some((shelf, stream)) = page {
            if let Some(show) = &shelf.show {
                self.load_art(ui.ctx(), show, Art::Banner);
            }
            let page = ui.max_rect();
            egui::ScrollArea::vertical().id_salt(&shelf.id).auto_shrink(false).show(ui, |ui| {
                self.show_page(ui, shelf, stream, &mut act);
            });
            self.back_button(ui, page, &mut act);
        } else {
            egui::ScrollArea::vertical().id_salt(("shelves", self.show_history)).auto_shrink(false).show(ui, |ui| {
                ui.add_space(28.0);
                column(ui, |ui| {
                    self.switch(ui, &mut act);
                    if self.show_history {
                        self.past(ui, &shelves, &mut |a| act = Some(Act::Past(a)));
                    } else {
                        self.shelves(ui, &shelves, &streams, &mut act);
                    }
                });
                ui.add_space(28.0);
            });
        }
        self.shelf = shelves;

        let ctx = ui.ctx().clone();
        match act {
            Some(Act::Open(id)) => self.open = Some(id),
            Some(Act::Back) => (self.open, self.show_history) = (None, false),
            Some(Act::History(show)) => self.show_history = show,
            Some(Act::Past(act)) => self.past_act(&ctx, act),
            Some(Act::Play(paths, first)) => self.play(&ctx, &paths, first),
            Some(Act::Stream(video)) => self.stream_video(&ctx, video),
            Some(Act::Delete(ids)) => {
                self.open = None;
                for id in ids {
                    self.delete_stream(&id);
                }
            }
            Some(Act::Find(show, episode)) => self.find_episode(&ctx, &show, Some(episode)),
            Some(Act::Next(next)) => self.play_next(&ctx, next),
            Some(Act::DeleteEpisode(video)) => self.delete_episode(&video),
            Some(Act::Mark(path, watched)) => {
                let before = self.library.get(&path).is_some_and(|v| v.watched);
                self.library.set_watched(&path, watched);
                self.library_changed();
                if watched && !before {
                    self.finished_watching(&path);
                } else if !watched {
                    self.not_watched(&path);
                }
            }
            Some(Act::Fix(fix)) => {
                self.fix = Some(fix);
                self.fix_search(&ctx);
            }
            None => {}
        }
    }

    /// Between the library and the history.
    fn switch(&self, ui: &mut Ui, act: &mut Option<Act>) {
        ui.horizontal(|ui| {
            for (name, history) in [("Library", false), ("History", true)] {
                let button = if self.show_history == history { theme::primary(name) } else { Button::new(name) };
                if ui.add(button.min_size(vec2(96.0, 32.0))).clicked() {
                    *act = Some(Act::History(history));
                }
            }
        });
        ui.add_space(18.0);
    }

    fn art(&self, shelf: &Shelf, art: Art) -> Option<&egui::TextureHandle> {
        match self.art.get(&(shelf.show.as_ref()?.id, art))? {
            Picture::Ready(texture) => Some(texture),
            _ => None,
        }
    }

    fn shelves(&self, ui: &mut Ui, shelves: &[Shelf], streams: &[(Shelf, Vec<TorrentStatus>)], act: &mut Option<Act>) {
        if !streams.is_empty() {
            ui.horizontal(|ui| {
                section(ui, "Streaming");
                ui.weak("Each video is deleted when you finish it. The show stays until you delete it.");
            });
            ui.add_space(6.0);
            self.cards(ui, streams.len(), |ui, i, width| {
                let (shelf, _) = &streams[i];
                let playing = self.busy(shelf);
                let done = shelf.left() == 0;
                let next = shelf.videos.get(shelf.next()).filter(|_| !done);
                let name = || next.map_or_else(|| "Watched".into(), |(v, n)| video_name(shelf, v, *n));
                let mut note = shelf.progress_text().unwrap_or_else(name);
                // Once started, how far you got matters more.
                let fresh = next.filter(|(v, _)| v.resume_at().is_none());
                if let Some(loaded) = fresh.map(|(v, _)| self.loaded(v)).filter(|l| *l > 0.0 && *l < 1.0) {
                    note += &format!(", {} loaded", percent(loaded));
                }
                let looking = shelf.show.as_ref().is_some_and(|s| self.looking_for(s));
                let after = shelf.up_next().filter(|_| !playing && !looking);
                let play = match &after {
                    Some((episode, _)) => format!("Play episode {episode}"),
                    None if playing || done => String::new(),
                    None => shelf.play_text(),
                };
                let clicks = self.card(ui, shelf, &note, playing.then(|| "Playing".into()), &play, width);
                if clicks.play {
                    *act = after.map(|(_, n)| Act::Next(n)).or(next.map(|(v, _)| Act::Stream(v.clone())));
                } else if clicks.open {
                    *act = Some(Act::Open(shelf.id.clone()));
                }
            });
            ui.add_space(14.0);
        }

        if shelves.is_empty() {
            if streams.is_empty() {
                section(ui, "Library");
                panel(ui, |ui| {
                    ui.label("Nothing to watch yet. Press Stream on a search result, or download something.");
                });
            }
            return;
        }
        let shown: Vec<&Shelf> = shelves.iter().filter(|s| !self.hide_watched.get() || s.left() > 0).collect();
        ui.horizontal(|ui| {
            section(ui, "Library");
            if self.looking_up {
                ui.spinner();
                ui.weak("Looking up shows on AniList");
            } else if let Some((problem, _)) = self.lookup_problem.as_ref().filter(|_| self.settings.anilist) {
                ui.weak(format!("{problem}. Trying again shortly."));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut hide = self.hide_watched.get();
                if checkbox(ui, &mut hide, "Hide watched").changed() {
                    self.hide_watched.set(hide);
                }
            });
        });
        if self.mpv.is_none() || self.settings.default_player {
            ui.weak("Playing in your default player. Position and watched marks are only automatic with mpv.");
        }
        ui.add_space(6.0);
        if shown.is_empty() {
            ui.weak("You have watched everything here.");
        }
        self.cards(ui, shown.len(), |ui, i, width| {
            let shelf = shown[i];
            let (left, all) = (shelf.left(), shelf.videos.len());
            let files = || match (left, all) {
                (0, _) => "Watched".to_owned(),
                (_, 1) => shelf.videos.first().map(|(v, n)| video_name(shelf, v, *n)).unwrap_or_default(),
                _ => format!("{left} of {all} left to watch"),
            };
            let note = shelf.progress_text().unwrap_or_else(files);
            let badge = (all > 1 && left > 0).then(|| left.to_string());
            let clicks = self.card(ui, shelf, &note, badge, &shelf.play_text(), width);
            if clicks.play {
                *act = Some(shelf.play_from(shelf.next()));
            } else if clicks.open {
                *act = Some(Act::Open(shelf.id.clone()));
            }
        });
    }

    pub(super) fn cards(&self, ui: &mut Ui, count: usize, mut add: impl FnMut(&mut Ui, usize, f32)) {
        let (per_row, width) = grid(ui.available_width());
        for start in (0..count).step_by(per_row) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = theme::GAP;
                for i in start..count.min(start + per_row) {
                    let id = ui.scope_id().with(("card", i));
                    theme::rise(ui, id, 0.05 * (i - start) as f64, |ui| add(ui, i, width));
                }
            });
            ui.add_space(6.0);
        }
    }

    fn card(&self, ui: &mut Ui, shelf: &Shelf, note: &str, badge: Option<String>, play: &str, width: f32) -> CardClicks {
        let card = Card {
            title: &shelf.title,
            note,
            cover: self.art(shelf, Art::Cover),
            color: shelf.show.as_ref().and_then(|s| parse_color(&s.color)),
            progress: shelf.progress(),
            badge,
            play,
            hint: "",
        };
        ui.push_id(&shelf.id, |ui| card.show(ui, width)).inner
    }

    fn show_page(&self, ui: &mut Ui, shelf: &Shelf, stream: Option<&[TorrentStatus]>, act: &mut Option<Act>) {
        const COVER: egui::Vec2 = vec2(190.0, 270.0);
        const OVERLAP: f32 = 90.0;
        let c = theme::colors(ui);
        let show = shelf.show.as_ref();
        ui.spacing_mut().item_spacing.y = 0.0;

        let banner = self.art(shelf, Art::Banner);
        let height = if banner.is_some() { 260.0 } else { 150.0 };
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        if let Some(texture) = banner {
            cover_fit(ui.painter(), texture, rect, 0);
            shade(ui.painter(), rect);
        } else {
            let color = show.and_then(|s| parse_color(&s.color)).unwrap_or(c.raised);
            ui.painter().rect_filled(rect, 0, c.nav.lerp_to_gamma(color, 0.35));
        }

        egui::Frame::new().fill(c.panel).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            column(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 28.0;
                    ui.vertical(|ui| {
                        let (space, _) = ui.allocate_exact_size(vec2(COVER.x, COVER.y - OVERLAP), Sense::hover());
                        let cover = Rect::from_min_max(pos2(space.left(), space.top() - OVERLAP), space.max);
                        if let Some(texture) = self.art(shelf, Art::Cover) {
                            cover_fit(ui.painter(), texture, cover, 4);
                        } else {
                            ui.painter().rect_filled(cover, 4, c.raised);
                        }
                        ui.add_space(14.0);
                        self.main_button(ui, shelf, stream, COVER.x, act);
                        if self.settings.anilist && !shelf.keys.is_empty() {
                            ui.add_space(8.0);
                            let text = if show.is_some() { "Wrong show?" } else { "Find on AniList" };
                            if ui.add_sized([COVER.x, 36.0], Button::new(text)).clicked() {
                                *act = Some(Act::Fix(Fix::new(shelf)));
                            }
                        }
                        ui.add_space(20.0);
                    });
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        ui.add_space(20.0);
                        ui.add(egui::Label::new(theme::bold(&shelf.title, 24.0).color(c.strong)).wrap());
                        if let Some(show) = show {
                            if show.romaji != show.title() {
                                ui.add(egui::Label::new(RichText::new(&show.romaji).weak()).wrap());
                            }
                            if !show.description.is_empty() {
                                ui.add_space(6.0);
                                ui.add(egui::Label::new(&show.description).wrap());
                            }
                        }
                        ui.add_space(20.0);
                    });
                });
            });
        });

        ui.add_space(28.0);
        column(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 28.0;
                ui.allocate_ui(vec2(COVER.x, 0.0), |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(COVER.x);
                        ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
                        self.sidebar(ui, shelf);
                    });
                });
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    if let Some(all) = stream.filter(|_| shelf.videos.len() > 1) {
                        section(ui, "Episodes");
                        for t in all.iter().filter(|t| !t.error.is_empty()) {
                            ui.colored_label(ui.visuals().error_fg_color, &t.error);
                        }
                        ui.weak("Each episode downloads when you play it, and is deleted when you finish watching it.");
                        for i in 0..shelf.videos.len() {
                            self.stream_episode(ui, shelf, i, all, act);
                        }
                    } else if let Some([t, ..]) = stream {
                        section(ui, "Stream");
                        panel(ui, |ui| self.stream_status(ui, shelf, t));
                    } else {
                        section(ui, if show.is_some_and(Show::is_film) { "Film" } else { "Episodes" });
                        for i in 0..shelf.videos.len() {
                            episode(ui, shelf, i, act);
                        }
                    }
                });
            });
        });
        ui.add_space(28.0);
    }

    /// Stays in the corner of `page` while what is under it scrolls, so call it after that is drawn.
    fn back_button(&self, ui: &mut Ui, page: Rect, act: &mut Option<Act>) {
        let mut corner = ui.new_child(egui::UiBuilder::new().max_rect(page.shrink2(vec2(28.0, 16.0))));
        // Nearly solid, to be readable on top of text.
        let back = Button::new(RichText::new("← Library").color(Color32::WHITE)).fill(Color32::from_black_alpha(215));
        let escape = ui.input(|i| i.key_pressed(Key::Escape)) && self.fix.is_none() && self.pack.is_none();
        if corner.add(back).clicked() || escape {
            *act = Some(Act::Back);
        }
    }

    fn main_button(&self, ui: &mut Ui, shelf: &Shelf, stream: Option<&[TorrentStatus]>, width: f32, act: &mut Option<Act>) {
        let size = vec2(width, 36.0);
        let Some((v, _)) = shelf.videos.get(shelf.next()) else { return };
        let Some(all) = stream else {
            if ui.add_sized(size, theme::primary(shelf.play_text())).clicked() {
                *act = Some(shelf.play_from(shelf.next()));
            }
            return;
        };
        let playing = self.busy(shelf);
        let text = if playing { "Playing".into() } else { shelf.play_text() };
        // With everything watched, the next one is what you came for.
        let after = shelf.up_next().filter(|_| !playing);
        let looking = shelf.show.as_ref().is_some_and(|s| self.looking_for(s));
        if let Some((episode, next)) = &after {
            let text = if looking { format!("Looking for episode {episode}") } else { format!("Play episode {episode}") };
            let play = ui.add_enabled_ui(!looking, |ui| ui.add_sized(size, theme::primary(text))).inner;
            if play.on_hover_text("Streams it from the same group if possible, in the same quality").clicked() {
                *act = Some(Act::Next(next.clone()));
            }
            ui.add_space(8.0);
            let find = ui.add_sized(size, Button::new(format!("Find episode {episode}")));
            if find.on_hover_text("Searches Nyaa, to choose a release yourself").clicked()
                && let Some(show) = &shelf.show
            {
                *act = Some(Act::Find(show.clone(), *episode));
            }
            ui.add_space(8.0);
        }
        let play = if after.is_some() { Button::new(text) } else { theme::primary(text) };
        if ui.add_enabled_ui(!playing, |ui| ui.add_sized(size, play).clicked()).inner {
            *act = Some(Act::Stream(v.clone()));
        }
        ui.add_space(8.0);
        if ui.add_enabled_ui(!playing && !looking, |ui| ui.add_sized(size, Button::new("Delete")).clicked()).inner {
            *act = Some(Act::Delete(all.iter().map(|t| t.id.clone()).collect()));
        }
    }

    fn busy(&self, shelf: &Shelf) -> bool {
        shelf.videos.iter().any(|(v, _)| self.playing.contains(&v.path))
    }

    fn stream_episode(&self, ui: &mut Ui, shelf: &Shelf, index: usize, all: &[TorrentStatus], act: &mut Option<Act>) {
        let v = &shelf.videos[index].0;
        let playing = self.playing.contains(&v.path);
        let loaded = self.loaded(v);
        let note = if v.watched && !playing {
            "Watched".into()
        } else if playing && loaded < 1.0 {
            let torrent = v.stream.as_ref().and_then(|s| all.iter().find(|t| t.id == s.torrent));
            format!("{} loaded, {}", percent(loaded), rate(torrent.map_or(0, |t| t.down_rate.into())))
        } else if loaded > 0.0 && v.resume_at().is_some() || playing {
            format!("{} loaded", percent(loaded))
        } else {
            String::new()
        };
        let text = if playing { "Playing".into() } else { episode_button(v) };
        let free = !self.busy(shelf);
        let started = !v.watched && self.library.get(&v.path).is_some();
        let mut delete = false;
        if episode_row(ui, shelf, index, text, free, |ui| {
            // Keeps its place when there is nothing to delete, so the columns line up.
            ui.scope(|ui| {
                if !started {
                    ui.set_invisible();
                }
                let button = Button::new("Delete").min_size(vec2(72.0, 32.0));
                delete = ui.add_enabled(free, button).on_hover_text("Delete this episode's file and forget your place").clicked();
            });
            ui.add_sized([170.0, 32.0], egui::Label::new(RichText::new(note).weak()));
        }) {
            *act = Some(Act::Stream(v.clone()));
        }
        if delete {
            *act = Some(Act::DeleteEpisode(v.clone()));
        }
    }

    fn sidebar(&self, ui: &mut Ui, shelf: &Shelf) {
        if let Some(show) = &shelf.show {
            panel(ui, |ui| {
                for (i, (name, value)) in show.details().into_iter().enumerate() {
                    if i > 0 {
                        ui.add_space(10.0);
                    }
                    ui.label(theme::bold(name, 13.0));
                    ui.add(egui::Label::new(RichText::new(value).weak()).wrap());
                }
                if !show.page.is_empty() {
                    ui.add_space(10.0);
                    ui.add(theme::Soft(egui::Hyperlink::from_label_and_url("Open on AniList", &show.page)));
                }
            });
        }
    }

    fn stream_status(&self, ui: &mut Ui, shelf: &Shelf, t: &TorrentStatus) {
        if let Some((v, n)) = shelf.videos.first() {
            ui.label(theme::bold(video_name(shelf, v, *n), 14.0)).on_hover_text(v.name());
            if let Some(at) = v.resume_at() {
                ui.add(ProgressBar::new(played(v)).desired_height(6.0));
                ui.weak(format!("Stopped at {} of {}", clock(at), clock(v.duration)));
            }
        }
        if shelf.left() == 0 && !self.busy(shelf) {
            ui.weak("Watched. The video is deleted; Play again downloads it again.");
            return;
        }
        if t.error.is_empty() {
            let mut status = format!("{} loaded", percent(t.progress));
            if t.progress < 1.0 && !stopped(t.state) {
                status += &format!(", {}, {} peers", rate(t.down_rate.into()), t.peers);
            }
            ui.label(status);
        } else {
            ui.colored_label(ui.visuals().error_fg_color, &t.error);
        }
        ui.weak("This file is temporary. It is deleted when you finish watching it.");
    }
}

fn episode(ui: &mut Ui, shelf: &Shelf, index: usize, act: &mut Option<Act>) {
    let v = &shelf.videos[index].0;
    let mut watched = v.watched;
    if episode_row(ui, shelf, index, episode_button(v), true, |ui| _ = checkbox(ui, &mut watched, "Watched")) {
        *act = Some(shelf.play_from(index));
    }
    if watched != v.watched {
        *act = Some(Act::Mark(v.path.clone(), watched));
    }
}

fn episode_button(v: &Video) -> String {
    match v.resume_at() {
        Some(at) => format!("Resume {}", clock(at)),
        None if v.watched => "Play again".into(),
        None => "Play".into(),
    }
}

/// Returns whether its button was pressed. `end` goes on the far right.
fn episode_row(ui: &mut Ui, shelf: &Shelf, index: usize, button: String, enabled: bool, end: impl FnOnce(&mut Ui)) -> bool {
    let (v, number) = &shelf.videos[index];
    let c = theme::colors(ui);
    theme::row(ui, egui::Margin::symmetric(14, 8), |ui| {
        ui.visuals_mut().extreme_bg_color = c.background;
        ui.horizontal(|ui| {
            let pressed = ui.add_enabled(enabled, Button::new(button).min_size(vec2(116.0, 32.0))).clicked();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                end(ui);
                ui.add_sized([80.0, 32.0], egui::Label::new(RichText::new(size(v.size as i64)).weak()));
                ui.add(ProgressBar::new(played(v)).desired_width(90.0).desired_height(6.0));
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let name = theme::bold(video_name(shelf, v, *number), 14.0);
                    let name = if v.watched { name.color(c.text) } else { name.color(c.strong) };
                    ui.add(egui::Label::new(name).truncate()).on_hover_text(v.name());
                });
            });
            pressed
        })
        .inner
    })
}

/// Files without a number, such as extras, go last.
pub(super) fn by_episode(videos: &mut [(Video, Option<u32>)]) {
    videos.sort_by(|(a, x), (b, y)| {
        x.unwrap_or(u32::MAX).cmp(&y.unwrap_or(u32::MAX)).then_with(|| natural(&a.name(), &b.name()))
    });
}

fn video_name(shelf: &Shelf, video: &Video, episode: Option<u32>) -> String {
    match (&shelf.show, episode) {
        (Some(show), Some(n)) if !show.is_film() => format!("Episode {n}"),
        (Some(show), _) if show.is_film() && shelf.videos.len() == 1 => "Film".into(),
        _ => video.name(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::Now;
    use egui_kittest::{Harness, kittest::Queryable};
    use serde_json::json;

    /// A torrent of just one file, as most episodes are. Its contents do not exist.
    fn torrent(name: &str) -> Vec<u8> {
        let mut t = format!("d4:infod6:lengthi40000e4:name{}:{name}12:piece lengthi16384e6:pieces60:", name.len()).into_bytes();
        t.extend([b'x'; 60]);
        t.extend(b"ee");
        t
    }

    fn wait(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) {
        for _ in 0..200 {
            h.step();
            if done(h.state()) {
                h.state_mut().message = None;
                return h.run_steps(3);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("timed out: {what}");
    }

    #[test]
    fn a_finished_episode_leaves_the_show_listed() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_owned();
        let settings = Settings { download_dir: dir.join("files"), port_forwarding: false, port: 26897, ..Default::default() };
        settings.save(&dir.join("settings.json")).unwrap();
        let mut h = Harness::builder().with_size([1280.0, 1000.0]).with_theme(egui::Theme::Dark).allow_missing_glyphs().build_eframe(move |cc| {
            let mut app = App::new(&cc.egui_ctx, &dir).unwrap();
            app.anilist = Arc::new(anilist::Client::at("http://127.0.0.1:9")); // nobody there
            app.tab = Tab::Watch;
            app
        });
        let names = [1, 2].map(|n| format!("[Group] Moonlit Road - 0{n} [1080p].mkv"));
        let show = json!({ "id": 7, "idMal": 70, "title": { "romaji": "Moonlit Road" }, "format": "TV", "status": "FINISHED", "episodes": 3 });
        let guess = titles::guess(&Video { path: names[0].clone().into(), ..Default::default() });
        h.state_mut().shows.set(&[guess.key().unwrap()], Show::from_json(&show), false).unwrap();

        let mut paths = Vec::new();
        for (i, name) in names.iter().enumerate() {
            let data = torrent(name);
            let info = read_torrent(&data).unwrap();
            let path = h.state_mut().begin_stream(&info.id, &info.name, data, &info.files[0]);
            wait(&mut h, "listed", |a| a.streams.len() == i + 1 && a.view.stream_files.contains_key(&info.id));
            std::fs::write(&path, "x").unwrap();
            let progress = Progress { path: path.clone(), position: 950.0, duration: 1000.0, ended: false, now: Now::Closed };
            h.state().tx.send(Event::Played(progress)).unwrap();
            h.state().tx.send(Event::StreamClosed { path: path.clone(), problem: None }).unwrap();
            wait(&mut h, "its file is deleted", |a| !path.exists() && a.library.get(&path).is_some_and(|v| v.watched));
            assert_eq!(h.state().streams.len(), i + 1, "still listed");
            h.get_by_label(&format!("Find episode {}", i + 2));
            h.get_by_label(&format!("Play episode {}", i + 2));
            assert!(h.query_all_by_label("Play again").next().is_some());
            paths.push(path);
        }
        let shelves = h.state().stream_shelves();
        assert_eq!(shelves.len(), 1, "one listing for the show");
        assert_eq!(shelves[0].0.videos.iter().map(|(_, n)| *n).collect::<Vec<_>>(), [Some(1), Some(2)]);
        assert_eq!(shelves[0].1.len(), 2);
        for label in ["Episode 1", "Episode 2"] {
            h.get_by_label(label);
        }
        h.get_by_label("← Library").click();
        h.run_steps(30);
        h.get_by_label("Moonlit Road").click();
        h.run_steps(30);
        h.get_by_label("Find episode 3");

        // One press looks for it, unless it is here already.
        let next = |a: &App, i: usize| a.after_video(&paths[i]);
        assert!(matches!(next(h.state(), 0), Some((2, Next::Here(v))) if v.path == paths[1]));
        assert!(matches!(next(h.state(), 1), Some((3, Next::Find { episode: 3, .. }))));
        let ctx = h.ctx.clone();
        h.state_mut().mpv = None;
        h.get_by_label("Play episode 3").click();
        h.run_steps(3);
        assert!(h.state().coming.is_none() && h.state().message.as_ref().is_some_and(|m| m.error), "needs mpv");
        h.state_mut().expect_next(3);
        h.run_steps(3);
        h.get_by_label("Looking for episode 3");
        h.state_mut().next_found(&ctx, 99, Ok(None));
        assert!(h.state().coming.is_some(), "an answer to something older");
        h.state_mut().next_found(&ctx, 1, Err(anyhow::anyhow!("no connection")));
        assert!(h.state().coming.is_none() && h.state().tab == Tab::Watch);
        h.state_mut().expect_next(3);
        h.state_mut().next_found(&ctx, 1, Ok(None));
        assert!(h.state().tab == Tab::Search && h.state().wanted.episode == "3", "you choose it yourself");
        h.state_mut().tab = Tab::Watch;
        h.run_steps(30);

        // A third one is the last, so there is nothing to look for after it.
        let shelf = |last: u32| Shelf { videos: vec![(Video::default(), Some(last))], ..h.state().stream_shelves().remove(0).0 };
        assert_eq!((shelf(2).after().map(|(_, n)| n), shelf(3).after().map(|(_, n)| n)), (Some(3), None));

        // The card counts through the whole show, not just what was streamed.
        let card = |n: u32, watched: bool, position: f64, episodes: Option<u32>| {
            let mut s = shelf(n);
            s.latest = None;
            s.show.as_mut().unwrap().episodes = episodes;
            s.videos[0].0 = Video { watched, position, duration: 1200.0, ..Default::default() };
            (s.progress_text().unwrap(), (s.progress() * 100.0).round())
        };
        assert_eq!(card(2, true, 0.0, Some(4)), ("Episode 2 of 4 watched".into(), 50.0));
        assert_eq!(card(3, false, 600.0, Some(4)), ("Episode 3 of 4, at 10:00".into(), 63.0));
        assert_eq!(card(3, false, 0.0, Some(4)), ("Episode 3 of 4".into(), 50.0));
        assert_eq!(card(4, true, 0.0, Some(4)), ("Finished".into(), 100.0));
        assert_eq!(card(2, true, 0.0, None), ("Episode 2 watched".into(), 0.0));
        assert_eq!(card(28, true, 0.0, Some(4)), ("Episode 28 watched".into(), 0.0));

        h.get_by_label("Delete").click();
        wait(&mut h, "deleted", |a| a.streams.is_empty());
        assert!(h.state().library.streams().next().is_none() && h.state().open.is_none());
    }

    /// Saves pictures to `target/screenshots`.
    #[test]
    #[ignore = "needs a graphics driver"]
    fn finished_stream_pictures() {
        let _turn = crate::app::tests::drawing();
        let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/screenshots");
        std::fs::create_dir_all(&out).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_owned();
        Settings { download_dir: dir.join("files"), port_forwarding: false, port: 26898, ..Default::default() }.save(&dir.join("settings.json")).unwrap();
        let mut h = Harness::builder().with_size([1280.0, 720.0]).with_theme(egui::Theme::Dark).build_eframe(move |cc| {
            let mut app = App::new(&cc.egui_ctx, &dir).unwrap();
            app.anilist = Arc::new(anilist::Client::at("http://127.0.0.1:9"));
            app.tab = Tab::Watch;
            app
        });
        let show = json!({ "id": 7, "idMal": 70, "title": { "romaji": "Moonlit Road" }, "format": "TV", "status": "FINISHED", "episodes": 12,
            "description": "Two friends follow a road that only shows itself at night.", "coverImage": { "color": "#6a4c93" } });
        h.state_mut().shows.set(&["moonlitroad|1|0".into()], Show::from_json(&show), false).unwrap();
        for n in 1..=3 {
            let data = torrent(&format!("[Group] Moonlit Road - 0{n} [1080p].mkv"));
            let info = read_torrent(&data).unwrap();
            let path = h.state_mut().begin_stream(&info.id, &info.name, data, &info.files[0]);
            h.state_mut().library.set_watched(&path, true);
            wait(&mut h, "listed", |a| a.streams.len() == n && a.view.stream_files.contains_key(&info.id));
            if n != 2 {
                h.run_steps(30);
                h.render().unwrap().save(out.join(format!("50-finished-{n}.png"))).unwrap();
            }
        }
        h.get_by_label("← Library").click();
        h.run_steps(45);
        h.render().unwrap().save(out.join("50-finished-list.png")).unwrap();

        let path = h.state().library.streams().next().unwrap().path.clone();
        h.state_mut().library.set_watched(&path, false);
        h.state_mut().library.set_progress(&path, 624.0, 1440.0, false);
        h.run_steps(30);
        h.render().unwrap().save(out.join("50-partway-list.png")).unwrap();
    }
}
