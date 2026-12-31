//! The history on the Watch page: what you finished, day by day.

use super::*;
use crate::history::Entry;
use crate::theme::cover_fit;
use eframe::egui::{Rect, vec2};

const COVER: egui::Vec2 = vec2(48.0, 68.0);
const MARGIN: egui::Margin = egui::Margin::symmetric(14, 8);
const HEIGHT: f32 = COVER.y + 16.0;

/// What was pressed, carried out once the page is drawn.
pub(super) enum Act {
    Play(PathBuf),
    Find(Show),
    /// Counted from the newest.
    Remove(usize),
    /// Asks first.
    Clear,
    /// Not pressed: covers that came into view.
    Covers(Vec<Show>),
}

impl App {
    fn past_show(&self, entry: &Entry) -> Option<&Show> {
        self.shows.get(&entry.guess.key().filter(|_| self.settings.anilist)?)
    }

    /// The latest name in the history that AniList has not been asked about.
    pub(super) fn unknown_past(&self) -> Option<(String, titles::Guess)> {
        self.history.entries().find_map(|e| {
            let key = e.guess.key().filter(|k| self.shows.needs_lookup(k))?;
            Some((key, e.guess.clone()))
        })
    }

    /// Call when a video is marked as not watched.
    pub(super) fn not_watched(&mut self, path: &Path) {
        let Some(video) = self.library.get(path) else { return };
        if let Err(e) = self.history.undo(video, history::now()) {
            self.error(format!("{e:#}"));
        }
    }

    pub(super) fn past_act(&mut self, ctx: &egui::Context, act: Act) {
        match act {
            Act::Play(path) => self.play(ctx, &[path], 0),
            Act::Find(show) => self.find_on_nyaa(ctx, &show),
            Act::Remove(index) => {
                if let Err(e) = self.history.remove(index) {
                    self.error(format!("{e:#}"));
                }
            }
            Act::Clear => self.clearing = true,
            Act::Covers(shows) => {
                for show in shows {
                    self.load_art(ctx, &show, Art::Cover);
                }
            }
        }
    }

    /// `shelves` are the videos that are on disk.
    pub(super) fn past(&self, ui: &mut Ui, shelves: &[Shelf], act: &mut dyn FnMut(Act)) {
        let count = self.history.entries().len();
        ui.horizontal(|ui| {
            section(ui, "History");
            if count > 0 {
                ui.weak(format!("{count} finished"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, "Clear history").clicked() {
                        act(Act::Clear);
                    }
                });
            }
        });
        if count == 0 {
            panel(ui, |ui| ui.label("Nothing here yet. Episodes and films are listed once you have finished them."));
            return;
        }
        ui.spacing_mut().item_spacing.y = 10.0;
        let now = history::now();
        let (mut covers, mut pressed) = (Vec::new(), None);
        let mut last = String::new();
        for (i, entry) in self.history.entries().enumerate() {
            let day = history::day(entry.at, now);
            if day != last {
                ui.add_space(8.0);
                section(ui, &day);
                last = day;
            }
            // Rows out of view only take up their space, because the list can get long.
            let place = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), HEIGHT));
            if !ui.is_rect_visible(place) {
                ui.allocate_exact_size(place.size(), Sense::hover());
                continue;
            }
            let show = self.past_show(entry);
            covers.extend(show.filter(|s| !self.art.contains_key(&(s.id, Art::Cover))).cloned());
            let on_disk = shelves.iter().flat_map(|s| &s.videos).any(|(v, _)| v.path == entry.path);
            // Counted from the oldest, so a row keeps its identity when newer ones arrive.
            ui.push_id(("past", count - i), |ui| {
                if let Some(a) = self.past_row(ui, i, entry, show, on_disk) {
                    pressed = Some(a);
                }
            });
        }
        if let Some(a) = pressed {
            act(a);
        } else if !covers.is_empty() {
            act(Act::Covers(covers));
        }
    }

    fn past_row(&self, ui: &mut Ui, index: usize, entry: &Entry, show: Option<&Show>, on_disk: bool) -> Option<Act> {
        let c = colors(ui);
        let mut act = None;
        let title = show.map(|s| s.title().to_owned()).or_else(|| entry.guess.titles.first().cloned());
        let part = match (show, entry.guess.episode, entry.guess.season) {
            (Some(s), ..) if s.is_film() => "Film".into(),
            (None, Some(n), Some(season)) => format!("Season {season}, episode {n}"),
            (_, Some(n), _) => format!("Episode {n}"),
            _ => String::new(),
        };
        theme::row(ui, MARGIN, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                let (rect, _) = ui.allocate_exact_size(COVER, Sense::hover());
                match show.and_then(|s| self.art.get(&(s.id, Art::Cover))) {
                    Some(Picture::Ready(texture)) => cover_fit(ui.painter(), texture, rect, 3),
                    _ => _ = ui.painter().rect_filled(rect, 3, c.raised),
                }
                let rest = vec2(ui.available_width(), COVER.y);
                ui.allocate_ui_with_layout(rest, Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(Button::new("Remove").min_size(vec2(80.0, 32.0))).on_hover_text("Takes it off this list only").clicked() {
                        act = Some(Act::Remove(index));
                    }
                    let size = vec2(120.0, 32.0);
                    if on_disk {
                        if ui.add(Button::new("Play again").min_size(size)).clicked() {
                            act = Some(Act::Play(entry.path.clone()));
                        }
                    } else if let Some(show) = show {
                        if ui.add(Button::new("Find on Nyaa").min_size(size)).on_hover_text("The file is no longer here").clicked() {
                            act = Some(Act::Find(show.clone()));
                        }
                    } else {
                        ui.allocate_exact_size(size, Sense::hover());
                    }
                    let time = if entry.at == 0 { String::new() } else { history::time(entry.at) };
                    ui.add_sized([60.0, 32.0], egui::Label::new(RichText::new(time).weak()));
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.add_space(if part.is_empty() { 24.0 } else { 13.0 });
                        let title = theme::bold(title.unwrap_or_else(|| entry.file()), 15.0).color(c.strong);
                        ui.add(egui::Label::new(title).truncate()).on_hover_text(entry.file());
                        if !part.is_empty() {
                            ui.add(egui::Label::new(RichText::new(part).weak()).truncate());
                        }
                    });
                });
            });
        });
        act
    }

    pub(super) fn clear_dialog(&mut self, ctx: &egui::Context) {
        if !self.clearing {
            return;
        }
        let (mut clear, mut cancel) = (false, false);
        let modal = theme::modal(ctx, "clear").show(ctx, |ui| {
            ui.set_width(420.0);
            ui.heading("Clear your watch history?");
            ui.add_space(4.0);
            ui.label("This cannot be undone. Your videos, their watched marks and your AniList list stay as they are.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                clear = ui.add(theme::primary("Clear")).clicked();
                cancel = button(ui, "Cancel").clicked();
            });
        });
        if clear && let Err(e) = self.history.clear() {
            self.error(format!("{e:#}"));
        }
        if clear || cancel || modal.should_close() {
            self.clearing = false;
        }
    }
}
