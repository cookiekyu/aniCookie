//! The Watch page: cover cards for every show, and a page per show with its episodes.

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
    Delete(String),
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

    fn progress(&self) -> f32 {
        self.videos.iter().map(|(v, _)| played(v)).sum::<f32>() / self.videos.len().max(1) as f32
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

    pub(super) fn watch_tab(&mut self, ui: &mut Ui) {
        let shelves = std::mem::take(&mut self.shelf);
        let streams: Vec<(Shelf, TorrentStatus)> = self.streams.iter().map(|t| (self.stream_shelf(t), t.clone())).collect();
        let open = self.open.clone();
        let is_open = |s: &Shelf| Some(&s.id) == open.as_ref();
        let stream = streams.iter().find(|(s, _)| is_open(s));
        let page = stream.map(|(s, t)| (s, Some(t))).or_else(|| shelves.iter().find(|s| is_open(s)).map(|s| (s, None)));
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
            Some(Act::Delete(id)) => {
                self.open = None;
                self.delete_stream(&id);
            }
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

    fn shelves(&self, ui: &mut Ui, shelves: &[Shelf], streams: &[(Shelf, TorrentStatus)], act: &mut Option<Act>) {
        if !streams.is_empty() {
            ui.horizontal(|ui| {
                section(ui, "Streaming");
                ui.weak("Deleted when you finish watching");
            });
            ui.add_space(6.0);
            self.cards(ui, streams.len(), |ui, i, width| {
                let (shelf, _) = &streams[i];
                let playing = self.busy(shelf);
                let next = shelf.videos.get(shelf.next());
                let mut note = next.map(|(v, n)| video_name(shelf, v, *n)).unwrap_or_default();
                if let Some(loaded) = next.map(|(v, _)| self.loaded(v)).filter(|l| *l > 0.0 && *l < 1.0) {
                    note += &format!(", {} loaded", percent(loaded));
                }
                let clicks = self.card(ui, shelf, &note, playing.then(|| "Playing".into()), playing, width);
                if clicks.play
                    && let Some((v, _)) = next
                {
                    *act = Some(Act::Stream(v.clone()));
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
            let note = match (left, all) {
                (0, _) => "Watched".to_owned(),
                (_, 1) => shelf.videos.first().map(|(v, n)| video_name(shelf, v, *n)).unwrap_or_default(),
                _ => format!("{left} of {all} left to watch"),
            };
            let badge = (all > 1 && left > 0).then(|| left.to_string());
            let clicks = self.card(ui, shelf, &note, badge, false, width);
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

    fn card(&self, ui: &mut Ui, shelf: &Shelf, note: &str, badge: Option<String>, busy: bool, width: f32) -> CardClicks {
        let play = if busy { String::new() } else { shelf.play_text() };
        let card = Card {
            title: &shelf.title,
            note,
            cover: self.art(shelf, Art::Cover),
            color: shelf.show.as_ref().and_then(|s| parse_color(&s.color)),
            progress: shelf.progress(),
            badge,
            play: &play,
            hint: "",
        };
        ui.push_id(&shelf.id, |ui| card.show(ui, width)).inner
    }

    fn show_page(&self, ui: &mut Ui, shelf: &Shelf, stream: Option<&TorrentStatus>, act: &mut Option<Act>) {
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
                    if let Some(t) = stream.filter(|_| shelf.videos.len() > 1) {
                        section(ui, "Episodes");
                        if !t.error.is_empty() {
                            ui.colored_label(ui.visuals().error_fg_color, &t.error);
                        }
                        ui.weak("Each episode downloads when you play it, and is deleted when you finish watching it.");
                        for i in 0..shelf.videos.len() {
                            self.stream_episode(ui, shelf, i, t, act);
                        }
                    } else if let Some(t) = stream {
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

    fn main_button(&self, ui: &mut Ui, shelf: &Shelf, stream: Option<&TorrentStatus>, width: f32, act: &mut Option<Act>) {
        let size = vec2(width, 36.0);
        let Some((v, _)) = shelf.videos.get(shelf.next()) else { return };
        let Some(t) = stream else {
            if ui.add_sized(size, theme::primary(shelf.play_text())).clicked() {
                *act = Some(shelf.play_from(shelf.next()));
            }
            return;
        };
        let playing = self.busy(shelf);
        let text = if playing { "Playing".into() } else { shelf.play_text() };
        if ui.add_enabled_ui(!playing, |ui| ui.add_sized(size, theme::primary(text)).clicked()).inner {
            *act = Some(Act::Stream(v.clone()));
        }
        ui.add_space(8.0);
        if ui.add_enabled_ui(!playing, |ui| ui.add_sized(size, Button::new("Delete")).clicked()).inner {
            *act = Some(Act::Delete(t.id.clone()));
        }
    }

    fn busy(&self, shelf: &Shelf) -> bool {
        shelf.videos.iter().any(|(v, _)| self.playing.contains(&v.path))
    }

    fn stream_episode(&self, ui: &mut Ui, shelf: &Shelf, index: usize, t: &TorrentStatus, act: &mut Option<Act>) {
        let v = &shelf.videos[index].0;
        let playing = self.playing.contains(&v.path);
        let loaded = self.loaded(v);
        let note = if v.watched && !playing {
            "Watched".into()
        } else if playing && loaded < 1.0 {
            format!("{} loaded, {}", percent(loaded), rate(t.down_rate.into()))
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
