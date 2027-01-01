//! Watching inside the app: mpv shows the picture, and the controls are drawn on top of it.

use super::*;
use crate::player::{Control, Kind, Live};
use crate::screen::{self, Screen};
use crate::skip::{Part, Song};
use eframe::egui::{CursorIcon, EmbeddedView, Modifiers, Rect, Stroke, ViewportCommand, pos2, vec2};
use eframe::wgpu;
use eframe::wgpu::rwh::{HasWindowHandle, RawWindowHandle};

/// How long the controls stay after you last did something, wherever the mouse is and also while paused.
const AWAKE: Duration = Duration::from_millis(2000);
/// A mouse that moves less than this, in points, is lying still.
const STILL: f32 = 2.0;
/// From here on a video counts as watched, and the next episode is offered.
const NEARLY: f64 = 0.9;
/// How far into a song the skip button stays, in seconds. After that it only shows with the controls.
const OFFER: f64 = 10.0;

pub(super) struct Cinema {
    control: Control,
    screen: Screen,
    /// The file being streamed; downloads are named by mpv.
    stream: Option<PathBuf>,
    /// When you last did something; `None` hides the controls until you do.
    moved: Option<Instant>,
    /// Where the mouse was then.
    mouse: egui::Pos2,
    /// Where the seek bar is being dragged to.
    seeking: Option<f64>,
    fullscreen: bool,
    /// How far the subtitles were moved up to make room for the controls, in percent.
    raised: f64,
    /// The video that AniSkip was asked about, and what it said.
    asked: Option<(PathBuf, Vec<Part>)>,
}

#[derive(PartialEq)]
enum Press {
    Nothing,
    Back,
    Next,
}

/// What playing inside the app needs to give to mpv.
pub(super) struct Seat {
    pub control: Control,
    pub options: Vec<String>,
}

fn view() -> egui::Id {
    egui::Id::unique("video")
}

/// Whether the lower bar needs shorter names.
fn narrow(ui: &Ui) -> bool {
    ui.ctx().content_rect().width() < 1250.0
}

/// The app's window, if it can show a video under what the app draws.
pub(super) fn stage(frame: &eframe::Frame) -> Option<isize> {
    let state = frame.wgpu_render_state()?;
    if state.adapter.get_info().backend != wgpu::Backend::Dx12 {
        return None;
    }
    match frame.winit_window()?.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

/// A see-through button in the lower right corner of `area`, so that you still see the video behind it.
/// `row` counts up from the lowest. Returns whether it was clicked.
fn glass(ui: &Ui, area: Rect, row: u8, id: &str, name: &str, shown: f32) -> bool {
    let max = area.max - vec2(28.0, 112.0 + 52.0 * f32::from(row));
    let place = Rect::from_min_max(max - vec2(150.0, 42.0), max);
    let button = ui.interact(place, egui::Id::unique(id), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let hover = ui.ctx().animate_bool_with_time(egui::Id::unique((id, "hover")), button.hovered(), 0.14);
    let between = |rest: f32, full: f32| egui::lerp(rest..=full, hover) * shown;
    ui.painter().rect_filled(place, 6, Color32::BLACK.gamma_multiply(between(0.3, 0.8)));
    let line = Stroke::new(1.0, Color32::WHITE.gamma_multiply(between(0.35, 0.9)));
    ui.painter().rect_stroke(place, 6, line, egui::StrokeKind::Inside);
    let font = theme::bold(name, 15.0).color(Color32::PLACEHOLDER);
    let text = egui::WidgetText::from(font).into_galley(ui, None, f32::INFINITY, egui::TextStyle::Button);
    let color = Color32::WHITE.gamma_multiply(between(0.65, 1.0));
    ui.painter().galley(place.center() - text.size() / 2.0, text, color);
    button.clicked()
}

impl Cinema {
    fn path(&self, live: &Live) -> Option<PathBuf> {
        self.stream.clone().or_else(|| live.path.clone())
    }

    /// The song that is playing now.
    fn song(&self, live: &Live) -> Option<Part> {
        let path = self.path(live)?;
        let found = self.asked.iter().filter(|(of, _)| *of == path).flat_map(|(_, parts)| parts);
        // Each kind from one place only, or a song would be there twice.
        let found = found.filter(|p| live.songs.iter().all(|s| s.song != p.song));
        let now = self.position(live);
        live.songs.iter().chain(found).find(|p| (p.start..p.end - 1.0).contains(&now)).cloned()
    }

    fn skip_button(&mut self, ui: &Ui, area: Rect, live: &Live) {
        let song = self.song(live);
        let key = song.is_some() && !egui::Popup::is_any_open(ui.ctx()) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::S));
        let offered = song.as_ref().is_some_and(|s| self.position(live) < s.start + OFFER || self.awake());
        let shown = ui.ctx().animate_bool_with_time(egui::Id::unique("skip shown"), offered, 0.3);
        let Some(song) = song.filter(|_| shown > 0.0) else { return };
        let name = if song.song == Song::Opening { "Skip opening" } else { "Skip ending" };
        if glass(ui, area, 0, "skip", name, shown) || key {
            self.control.jump(song.end.min(live.duration));
        }
    }

    /// Offers the next episode near the end. Returns whether it was pressed.
    fn next_button(&self, ui: &Ui, area: Rect, live: &Live, episode: u32) -> bool {
        let key = !egui::Popup::is_any_open(ui.ctx()) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::N));
        let now = self.position(live);
        let offered = now < live.duration * NEARLY + OFFER || now > live.duration - OFFER || self.awake();
        let shown = ui.ctx().animate_bool_with_time(egui::Id::unique("next shown"), offered, 0.3);
        let row = u8::from(self.song(live).is_some()); // above the one that skips the ending
        key || shown > 0.0 && glass(ui, area, row, "next", &format!("Play episode {episode}"), shown)
    }

    /// The stream that is about to end.
    fn ending(&self) -> Option<&Path> {
        let live = self.control.live();
        self.stream.as_deref().filter(|_| live.duration > 0.0 && live.position >= live.duration * NEARLY)
    }

    fn position(&self, live: &Live) -> f64 {
        self.seeking.unwrap_or(live.position)
    }

    fn seek_by(&self, seconds: f64) {
        self.control.send(serde_json::json!(["seek", seconds, "relative+exact"]));
    }

    fn pause(&self) {
        self.control.send(serde_json::json!(["cycle", "pause"]));
    }

    /// The mouse wheel changes the volume, except over an open menu.
    fn wheel(&mut self, ui: &Ui) {
        let notches: f32 = ui.input(|i| {
            let turns = i.events.iter().filter_map(|e| match e {
                egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, .. } => Some(delta.y / 50.0),
                egui::Event::MouseWheel { delta, .. } => Some(delta.y),
                _ => None,
            });
            turns.sum()
        });
        if notches != 0.0 && !egui::Popup::is_any_open(ui.ctx()) {
            self.control.louder(f64::from(notches) * 5.0);
            self.moved = Some(Instant::now());
        }
    }

    /// Keeps the subtitles above the controls, which take up `part` of the height.
    fn raise_subtitles(&mut self, part: f32) {
        let to = f64::from(part * 100.0).round();
        if to != self.raised {
            // By a difference, to keep a position from your mpv settings.
            self.control.send(serde_json::json!(["add", "sub-pos", self.raised - to]));
            self.raised = to;
        }
    }

    fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        self.fullscreen = on;
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(on));
    }

    fn keys(&mut self, ui: &Ui) {
        if egui::Popup::is_any_open(ui.ctx()) {
            return self.moved = Some(Instant::now()); // the keys are for the menu, which must not vanish
        }
        let pressed = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        let mut any = true;
        if pressed(Key::Space) {
            self.pause();
        } else if pressed(Key::ArrowLeft) {
            self.seek_by(-5.0);
        } else if pressed(Key::ArrowRight) {
            self.seek_by(5.0);
        } else if pressed(Key::ArrowUp) {
            self.control.louder(5.0);
        } else if pressed(Key::ArrowDown) {
            self.control.louder(-5.0);
        } else if pressed(Key::J) {
            self.control.choose_next(Kind::Subtitles);
        } else if pressed(Key::A) {
            self.control.choose_next(Kind::Audio);
        } else if pressed(Key::F) {
            self.set_fullscreen(ui.ctx(), !self.fullscreen);
        } else if self.fullscreen && pressed(Key::Escape) {
            self.set_fullscreen(ui.ctx(), false);
        } else if pressed(Key::H) {
            self.moved = if self.awake() { None } else { Some(Instant::now()) };
            any = false;
        } else {
            any = false;
        }
        if any {
            self.moved = Some(Instant::now());
        }
    }

    /// Whether to show the controls.
    fn awake(&self) -> bool {
        self.moved.is_some_and(|t| t.elapsed() < AWAKE)
    }

    fn watch_mouse(&mut self, ui: &Ui) {
        let (moves, down) = ui.input(|i| {
            let moves = i.events.iter().filter_map(|e| if let egui::Event::PointerMoved(at) = e { Some(*at) } else { None });
            (moves.collect::<Vec<_>>(), i.pointer.any_down())
        });
        let moved = moves.into_iter().find(|at| at.distance(self.mouse) > STILL);
        self.mouse = moved.unwrap_or(self.mouse);
        if moved.is_some() || down {
            self.moved = Some(Instant::now());
        }
    }

    /// `next` is the episode to offer.
    fn show(&mut self, ui: &mut Ui, next: Option<u32>) -> Press {
        self.keys(ui);
        self.wheel(ui);
        let live = self.control.live();
        let all = ui.max_rect();
        ui.painter().rect_filled(all, 0, Color32::BLACK);
        EmbeddedView::new(view()).show_in(ui, all);

        let video = ui.interact(all, egui::Id::unique("video clicks"), Sense::click());
        // With a menu open, a click only closes that.
        if video.clicked() && !egui::Popup::is_any_open(ui.ctx()) {
            self.pause();
        }
        if video.double_clicked() {
            self.set_fullscreen(ui.ctx(), !self.fullscreen);
        }
        let c = colors(ui);
        let top = all.with_max_y(all.top() + 60.0);
        let bottom = all.with_min_y(all.bottom() - 92.0);
        self.watch_mouse(ui);
        let started = live.duration > 0.0;
        if started {
            self.skip_button(ui, all, &live);
            if next.is_some_and(|episode| self.next_button(ui, all, &live, episode)) {
                return Press::Next;
            }
        }
        if !started {
            let spinner = egui::Spinner::new().size(36.0).color(Color32::WHITE);
            ui.put(Rect::from_center_size(all.center(), vec2(40.0, 40.0)), spinner);
        }
        if started && !self.awake() {
            ui.ctx().set_cursor_icon(CursorIcon::None);
            self.raise_subtitles(0.0);
            return Press::Nothing;
        }
        self.raise_subtitles(bottom.height() / all.height());
        ui.ctx().request_repaint_after(AWAKE);

        let fill = c.nav.gamma_multiply(0.9);
        ui.painter().rect_filled(top, 0, fill);
        ui.painter().rect_filled(bottom, 0, fill);
        for (bar, name) in [(top, "top bar"), (bottom, "bottom bar")] {
            ui.interact(bar, egui::Id::unique(name), Sense::click()); // a near miss must not pause the video
        }
        let mut stop = false;
        let inside = egui::UiBuilder::new().max_rect(top.with_min_x(top.left() + 20.0)).layout(Layout::left_to_right(Align::Center));
        ui.scope_builder(inside, |ui| {
            if !self.fullscreen {
                window::drag(ui, top);
            }
            stop = button(ui, "Back").clicked();
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !self.fullscreen {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    window::buttons(ui);
                    ui.add_space(16.0);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(theme::bold(&live.title, 15.0).color(c.nav_active)).selectable(false).truncate());
                });
            });
        });

        let line = Rect::from_min_max(pos2(bottom.left() + 20.0, bottom.top() + 6.0), pos2(bottom.right() - 20.0, bottom.top() + 34.0));
        self.seek_bar(ui, line, &live);
        let row = Rect::from_min_max(pos2(line.left(), line.bottom()), pos2(line.right(), bottom.bottom() - 8.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(row).layout(Layout::left_to_right(Align::Center)), |ui| {
            if ui.add(Button::new(if live.paused { "Play" } else { "Pause" }).min_size(vec2(64.0, 0.0))).clicked() {
                self.pause();
            }
            if button(ui, "-10 s").clicked() {
                self.seek_by(-10.0);
            }
            if button(ui, "+10 s").clicked() {
                self.seek_by(10.0);
            }
            for (there, name, command) in [(live.before, "Previous", "playlist-prev"), (live.more, "Next", "playlist-next")] {
                if (live.before || live.more) && ui.add_enabled_ui(there, |ui| button(ui, name)).inner.clicked() {
                    self.control.send(serde_json::json!([command]));
                }
            }
            ui.add_space(8.0);
            let time = format!("{} / {}", clock(self.position(&live)), clock(live.duration));
            ui.add(egui::Label::new(RichText::new(time).color(c.nav_active)).selectable(false));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, if self.fullscreen { "Exit fullscreen" } else { "Fullscreen" }).clicked() {
                    self.set_fullscreen(ui.ctx(), !self.fullscreen);
                }
                if button(ui, "Hide").on_hover_text("Until you move the mouse. Also with H").clicked() {
                    self.moved = None;
                }
                self.track_menu(ui, &live, Kind::Audio);
                self.track_menu(ui, &live, Kind::Subtitles);
                ui.add_space(8.0);
                let mut volume = live.volume;
                let narrow = narrow(ui);
                ui.spacing_mut().slider_width = if narrow { 50.0 } else { 110.0 };
                let slider = ui.add(egui::Slider::new(&mut volume, 0.0..=100.0).show_value(false));
                let slider = slider.on_hover_text(format!("Volume {volume:.0}%. Also with the mouse wheel"));
                if !narrow {
                    let text = RichText::new(format!("Volume {volume:.0}%")).color(c.nav_active);
                    ui.add(egui::Label::new(text).selectable(false));
                }
                if slider.changed() {
                    self.control.set_volume(volume);
                }
            });
        });
        if stop { Press::Back } else { Press::Nothing }
    }

    /// Lists what this video has, to switch between.
    fn track_menu(&self, ui: &mut Ui, live: &Live, kind: Kind) {
        let (name, key, none) = match kind {
            Kind::Audio => ("Audio", "A", "This video has no sound"),
            Kind::Subtitles => ("Subtitles", "J", "This video has no subtitles to choose"),
        };
        let tracks: Vec<_> = live.tracks.iter().filter(|t| t.kind == kind).collect();
        let selected = tracks.iter().find(|t| t.selected);
        let narrow = narrow(ui);
        let text = match selected {
            Some(_) if narrow => name.to_owned(),
            Some(t) => t.language.as_ref().map_or(name.to_owned(), |l| format!("{name}: {l}")),
            None if tracks.is_empty() || narrow => name.to_owned(),
            None => format!("{name}: Off"),
        };
        let response = ui.add_enabled(!tracks.is_empty(), Button::new(text)).on_disabled_hover_text(none);
        let before = selected.map_or(0, |t| t.id as usize);
        let mut now = before;
        egui::Popup::menu(&response).show(|ui| {
            ui.weak(format!("{key} switches to the next one"));
            egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                if kind == Kind::Subtitles {
                    theme::choice(ui, &mut now, 0, "Off");
                }
                for t in tracks {
                    theme::choice(ui, &mut now, t.id as usize, &t.name);
                }
            });
        });
        if now != before {
            self.control.choose(kind, now as i64);
        }
    }

    fn seek_bar(&mut self, ui: &mut Ui, area: Rect, live: &Live) {
        let bar = ui.interact(area, egui::Id::unique("seek bar"), Sense::click_and_drag()).on_hover_cursor(CursorIcon::PointingHand);
        let position = self.position(live);
        bar.widget_info(|| egui::WidgetInfo::slider(true, position, "Position"));
        if live.duration <= 0.0 {
            return;
        }
        let at = |x: f32| f64::from(((x - area.left()) / area.width()).clamp(0.0, 1.0)) * live.duration;
        if let Some(mouse) = bar.interact_pointer_pos() {
            self.seeking = Some(at(mouse.x));
        }
        if bar.drag_stopped() || bar.clicked() {
            if let Some(to) = self.seeking.take() {
                self.control.jump(to);
            }
        } else if !bar.is_pointer_button_down_on() {
            self.seeking = None;
        }
        let c = colors(ui);
        let thick = if bar.hovered() || bar.dragged() { 6.0 } else { 4.0 };
        let line = Rect::from_center_size(area.center(), vec2(area.width(), thick));
        let x = area.left() + area.width() * (self.position(live) / live.duration).clamp(0.0, 1.0) as f32;
        ui.painter().rect_filled(line, 3, c.nav_text.gamma_multiply(0.45));
        ui.painter().rect_filled(line.with_max_x(x), 3, c.accent);
        ui.painter().circle(pos2(x, line.center().y), thick + 2.0, c.accent, Stroke::new(1.5, Color32::WHITE));
        if let Some(mouse) = bar.hover_pos() {
            bar.on_hover_text_at_pointer(clock(at(mouse.x)));
        }
    }
}

impl App {
    /// Makes room for a video in the app's window. `None` if that is not possible or not wanted, or one is already playing there.
    pub(super) fn take_seat(&mut self, ctx: &egui::Context, stream: Option<PathBuf>) -> Option<Seat> {
        if self.cinema.is_some() || self.settings.own_window {
            return None;
        }
        let screen = Screen::new(self.stage?)?;
        let control = Control::new(ctx.clone(), self.taste.clone());
        let options = [
            &format!("--wid={}", screen.id()),
            "--osc=no",
            "--osd-level=0",
            "--osd-bar=no",
            "--fullscreen=no",
            "--window-maximized=no",
            "--keep-open=no",
            "--idle=no",
        ];
        let seat = Seat { control: control.clone(), options: options.map(str::to_owned).into_iter().chain(self.taste.options()).collect() };
        self.cinema = Some(Cinema { control, screen, stream, moved: Some(Instant::now()), mouse: egui::Pos2::ZERO, seeking: None, fullscreen: false, raised: 0.0, asked: None });
        Some(seat)
    }

    /// Returns whether the video takes the place of the pages.
    pub(super) fn cinema(&mut self, ui: &mut Ui) -> bool {
        self.leaving.retain(|c| !c.control.live().closed);
        let next = self.cinema.as_ref().and_then(Cinema::ending).and_then(|path| Some((path.to_owned(), self.after_video(path)?)));
        let Some(cinema) = &mut self.cinema else { return false };
        let closed = cinema.control.live().closed;
        let press = if closed { Press::Back } else { cinema.show(ui, next.as_ref().map(|(_, (episode, _))| *episode)) };
        if press != Press::Nothing {
            if press == Press::Next {
                self.after = next.map(|(path, (_, next))| (path, next));
            }
            self.leave_cinema(ui.ctx());
            return false;
        }
        if !cinema.fullscreen {
            window::edges(ui);
        }
        self.find_songs(ui.ctx());
        true
    }

    /// Asks AniSkip about the video that is playing, once, unless its chapters tell enough.
    fn find_songs(&mut self, ctx: &egui::Context) {
        let Some(cinema) = &self.cinema else { return };
        let live = cinema.control.live();
        let known = |song| live.songs.iter().any(|s| s.song == song);
        if !self.settings.aniskip || !self.settings.anilist || live.duration <= 0.0 || (known(Song::Opening) && known(Song::Ending)) {
            return;
        }
        let Some(path) = cinema.path(&live).filter(|p| cinema.asked.as_ref().is_none_or(|(of, _)| of != p)) else { return };
        let Some(guess) = self.library.get(&path).map(titles::guess) else { return };
        // Both arrive a little later for a new show.
        let Some(show) = guess.key().and_then(|k| self.shows.get_sure(&k)) else { return };
        let Some(number) = show.mal else { return };
        let episode = if show.is_film() { Some(1) } else { guess.episode };
        // Some count on from the season before; those numbers would lead to another episode.
        let episode = episode.filter(|e| number > 0 && show.episodes.is_none_or(|all| *e <= all));
        if let Some(cinema) = &mut self.cinema {
            cinema.asked = Some((path.clone(), Vec::new()));
        }
        if let Some(episode) = episode {
            // Without an answer there is just no button.
            self.spawn(ctx, move || Some(Event::Songs { path, parts: skip::look_up(number, episode, live.duration).unwrap_or_default() }));
        }
    }

    pub(super) fn songs_found(&mut self, path: PathBuf, parts: Vec<Part>) {
        if let Some(asked) = self.cinema.as_mut().and_then(|c| c.asked.as_mut()).filter(|(of, _)| *of == path) {
            asked.1 = parts;
        }
    }

    /// Keeps what you chose for the next video.
    fn keep_taste(&mut self, control: &Control) {
        let taste = control.taste();
        if taste != self.taste {
            if let Err(e) = taste.save(&self.taste_path) {
                self.error(format!("{e:#}"));
            }
            self.taste = taste;
        }
    }

    fn leave_cinema(&mut self, ctx: &egui::Context) {
        let Some(mut cinema) = self.cinema.take() else { return };
        if cinema.fullscreen {
            cinema.set_fullscreen(ctx, false);
        }
        cinema.screen.put(None);
        self.keep_taste(&cinema.control);
        cinema.control.send(serde_json::json!(["quit"]));
        // Its window has to stay until mpv is done with it.
        self.leaving.push(cinema);
        ctx.request_repaint();
    }

    /// Puts the video where the page left room for it.
    pub(super) fn place_video(&mut self, ctx: &egui::Context, output: &egui::PlatformOutput) {
        let Some(cinema) = &mut self.cinema else { return };
        let scale = ctx.pixels_per_point();
        let place = output.embedded_views.iter().find(|v| v.id == view()).map(|v| {
            let r = v.visible * scale;
            [r.left(), r.top(), r.width(), r.height()].map(|n| n.round() as i32)
        });
        cinema.screen.put(place);
    }

    /// The app is closing: keeps the position, and does not leave mpv behind.
    pub(super) fn close_cinema(&mut self) {
        let Some(cinema) = self.cinema.take() else { return };
        self.keep_taste(&cinema.control);
        let live = cinema.control.live();
        let path = cinema.stream.clone().or(live.path);
        if let Some(path) = path.filter(|_| live.duration > 0.0 && !live.closed) {
            self.library.set_progress(&path, live.position, live.duration, false);
            self.library_changed();
        }
        cinema.control.send(serde_json::json!(["quit"]));
        screen::wait(Duration::from_secs(3), || cinema.control.live().closed);
    }
}
