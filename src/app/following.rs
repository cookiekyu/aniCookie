//! Following shows: looking for new episodes now and then, the list of them on the Anime page,
//! and the window where you choose how to follow one.

use super::*;
use crate::follow::{Follow, Found, QUALITIES, State, quality_text};
use crate::theme::cover_fit;
use eframe::egui::vec2;

const EVERY: Duration = Duration::from_secs(30 * 60);
const COVER: egui::Vec2 = vec2(72.0, 102.0);

#[derive(Default)]
pub(super) struct Following {
    /// Whether the Anime page shows the list of followed shows.
    pub open: bool,
    checking: bool,
    checked: Option<Instant>,
    problem: Option<String>,
    edit: Option<Edit>,
    /// Tells answers for the current window from those for an earlier one.
    request: u64,
}

/// The window where you choose how to follow a show.
struct Edit {
    follow: Follow,
    season: String,
    /// What Nyaa has under the name; `None` while it is being asked.
    releases: Option<std::result::Result<Vec<Release>, String>>,
    asked: String,
}

/// What came from Nyaa and AniList about the shows you follow.
pub(super) struct Checked {
    shows: Option<Vec<Show>>,
    releases: Vec<(i64, Result<Vec<Release>>)>,
}

enum Act {
    Check,
    Edit(Follow),
    Stop(i64),
    Find(Show),
    Stream(Release),
    Download(Release),
    Dismiss(String),
}

impl App {
    /// Looks for new episodes when it is time. Also runs while the window is minimised.
    pub(super) fn check_follows(&mut self, ctx: &egui::Context) {
        if self.following.checking || self.following.checked.is_some_and(|t| t.elapsed() < EVERY) {
            return;
        }
        let now = history::now();
        let follows: Vec<Follow> = self.follows.all().iter().filter(|f| !f.is_over(now)).cloned().collect();
        if follows.is_empty() {
            return;
        }
        self.following.checking = true;
        let (client, anilist) = (self.client.clone(), self.settings.anilist.then(|| self.anilist.clone()));
        self.spawn(ctx, move || {
            let ids: Vec<i64> = follows.iter().map(|f| f.show.id).collect();
            // Only for the times of the next episodes, so it may fail.
            let shows = anilist.map(|a| ids.chunks(50).filter_map(|ids| a.by_id(ids).ok()).flatten().collect());
            let releases = follows.iter().map(|f| (f.show.id, f.search(&client))).collect();
            Some(Event::Checked(Checked { shows, releases }))
        });
    }

    pub(super) fn follows_checked(&mut self, ctx: &egui::Context, checked: Checked) {
        self.following.checking = false;
        self.following.checked = Some(Instant::now());
        self.following.problem = None;
        if let Some(shows) = checked.shows {
            let result = self.follows.refresh(shows);
            self.report(result);
        }
        let mut told = Vec::new();
        let mut any = false;
        for (id, result) in checked.releases {
            let new = match result.and_then(|releases| self.follows.update(id, &releases)) {
                Ok(new) => new,
                Err(e) => {
                    self.following.problem = Some(format!("{e:#}"));
                    continue;
                }
            };
            any |= !new.is_empty();
            let title = self.follows.get(id).map_or("", |f| f.show.title());
            told.extend(new.iter().filter(|f| !f.auto).map(|f| format!("{title} episode {}", f.episode)));
        }
        self.download_pending(ctx);
        if !told.is_empty() {
            self.info(format!("New: {}", told.join(", ")));
        }
        if any && !ctx.input(|i| i.focused) {
            // Makes the button in the taskbar light up.
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
        }
    }

    /// Fetches the new episodes of shows that download by themselves, also those that failed before.
    fn download_pending(&mut self, ctx: &egui::Context) {
        for release in self.follows.pending() {
            let hash = &release.info_hash;
            if self.view.torrents.iter().chain(&self.streams).any(|t| t.id == *hash) {
                self.took(hash);
            } else if !self.fetching.contains(hash) && !self.storage.declined.contains(hash) {
                self.fetch(ctx, release, false);
            }
        }
    }

    /// Call when a torrent was added, whichever page it came from.
    pub(super) fn took(&mut self, info_hash: &str) {
        let result = self.follows.mark(info_hash, State::Taken);
        self.report(result);
    }

    fn report(&mut self, result: Result<()>) {
        if let Err(e) = result {
            self.error(format!("{e:#}"));
        }
    }

    /// Between all anime and the shows you follow.
    pub(super) fn follow_switch(&mut self, ui: &mut Ui) {
        let waiting = self.follows.waiting();
        let followed = if waiting == 0 { "Following".into() } else { format!("Following ({waiting} new)") };
        ui.horizontal(|ui| {
            for (name, open) in [("Browse", false), (followed.as_str(), true)] {
                let button = if self.following.open == open { theme::primary(name) } else { Button::new(name) };
                if ui.add(button.min_size(vec2(96.0, 32.0))).clicked() {
                    self.following.open = open;
                }
            }
        });
    }

    pub(super) fn following_page(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        for show in self.follows.all().iter().map(|f| f.show.clone()).collect::<Vec<_>>() {
            self.load_art(&ctx, &show, Art::Cover);
        }
        let mut act = None;
        egui::ScrollArea::vertical().id_salt("following").auto_shrink(false).show(ui, |ui| {
            ui.add_space(12.0);
            column(ui, |ui| self.follow_list(ui, &mut act));
            ui.add_space(28.0);
        });
        match act {
            Some(Act::Check) => {
                self.following.checked = None;
                self.check_follows(&ctx);
            }
            Some(Act::Edit(follow)) => self.edit_follow(&ctx, follow),
            Some(Act::Stop(id)) => {
                let result = self.follows.remove(id);
                self.report(result);
            }
            Some(Act::Find(show)) => self.find_on_nyaa(&ctx, &show),
            Some(Act::Stream(release)) => self.fetch_stream(&ctx, release),
            Some(Act::Download(release)) => self.fetch(&ctx, release, false),
            Some(Act::Dismiss(hash)) => {
                let result = self.follows.mark(&hash, State::Dismissed);
                self.report(result);
            }
            None => {}
        }
    }

    fn follow_list(&self, ui: &mut Ui, act: &mut Option<Act>) {
        ui.horizontal(|ui| {
            section(ui, "Following");
            if self.follows.all().is_empty() {
                return;
            }
            let state = &self.following;
            if state.checking {
                ui.spinner();
                ui.weak("Looking for new episodes on Nyaa");
            } else if let Some(problem) = &state.problem {
                ui.colored_label(ui.visuals().error_fg_color, format!("{problem}. Trying again later."));
            } else if let Some(at) = state.checked {
                ui.weak(format!("Checked {}. Looks again every half hour while the app is open.", ago(at.elapsed().as_secs())));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add_enabled(!state.checking, Button::new("Check now")).clicked() {
                    *act = Some(Act::Check);
                }
            });
        });
        ui.add_space(6.0);
        if self.follows.all().is_empty() {
            panel(ui, |ui| ui.label("You are not following anything yet. Press Follow under a show on the Browse page."));
            return;
        }
        ui.spacing_mut().item_spacing.y = 10.0;
        // Shows with something new come first.
        let mut follows: Vec<&Follow> = self.follows.all().iter().collect();
        follows.sort_by_key(|f| (f.waiting().next().is_none(), f.next.map_or(u64::MAX, |(_, at)| at)));
        for f in follows {
            ui.push_id(f.show.id, |ui| self.follow_row(ui, f, act));
        }
    }

    fn follow_row(&self, ui: &mut Ui, f: &Follow, act: &mut Option<Act>) {
        let c = colors(ui);
        theme::row(ui, egui::Margin::symmetric(14, 12), |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                let (rect, _) = ui.allocate_exact_size(COVER, Sense::hover());
                match self.art.get(&(f.show.id, Art::Cover)) {
                    Some(Picture::Ready(texture)) => cover_fit(ui.painter(), texture, rect, 3),
                    _ => _ = ui.painter().rect_filled(rect, 3, c.raised),
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 5.0;
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if button(ui, "Unfollow").clicked() {
                            *act = Some(Act::Stop(f.show.id));
                        }
                        if button(ui, "Change").clicked() {
                            *act = Some(Act::Edit(f.clone()));
                        }
                        if button(ui, "Find on Nyaa").clicked() {
                            *act = Some(Act::Find(f.show.clone()));
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add(egui::Label::new(theme::bold(f.show.title(), 16.0).color(c.strong)).truncate());
                        });
                    });
                    ui.weak(outlook(f, history::now()));
                    let how = if f.download { "downloads new episodes" } else { "tells you about new episodes" };
                    ui.weak(format!("{}, {how}", f.choices()));
                    for found in f.found.iter().rev().filter(|n| n.state == State::New) {
                        self.found_row(ui, found, act);
                    }
                });
            });
        });
    }

    fn found_row(&self, ui: &mut Ui, found: &Found, act: &mut Option<Act>) {
        let r = &found.release;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.allocate_ui_with_layout(vec2(90.0, 32.0), Layout::left_to_right(Align::Center), |ui| {
                ui.set_min_width(90.0);
                ui.label(theme::bold(format!("Episode {}", found.episode), 14.0).color(colors(ui).good));
            });
            if self.fetching.contains(&r.info_hash) {
                ui.spinner();
            } else if found.auto {
                ui.weak("Could not be added yet. Trying again at the next check.");
            } else {
                if ui.add(theme::primary("Stream")).on_hover_text("Watch now without keeping the files").clicked() {
                    *act = Some(Act::Stream(r.clone()));
                }
                if button(ui, "Download").clicked() {
                    *act = Some(Act::Download(r.clone()));
                }
                if button(ui, "Dismiss").clicked() {
                    *act = Some(Act::Dismiss(r.info_hash.clone()));
                }
            }
            let text = format!("{}, {}", ago(history::now().saturating_sub(r.time())), r.size_text);
            ui.weak(text);
            ui.add(egui::Label::new(&r.title).truncate()).on_hover_text(&r.title);
        });
    }

    /// The button under a show on the Browse page.
    pub(super) fn follow_button(&self, ui: &mut Ui, show: &Show, width: f32) -> bool {
        let followed = self.follows.get(show.id).is_some();
        if !followed && matches!(show.status.as_str(), "FINISHED" | "CANCELLED") {
            return false; // nothing new will come
        }
        let text = if followed { RichText::new("✔ Followed").color(colors(ui).good) } else { RichText::new("Follow") };
        ui.add_sized([width, 30.0], Button::new(text)).clicked()
    }

    pub(super) fn follow_show(&mut self, ctx: &egui::Context, show: &Show) {
        let follow = self.follows.get(show.id).cloned().unwrap_or_else(|| Follow::new(show, history::now()));
        self.edit_follow(ctx, follow);
    }

    fn edit_follow(&mut self, ctx: &egui::Context, follow: Follow) {
        let season = follow.season.map(|s| s.to_string()).unwrap_or_default();
        self.following.edit = Some(Edit { follow, season, releases: None, asked: String::new() });
        self.look_up_releases(ctx);
    }

    fn look_up_releases(&mut self, ctx: &egui::Context) {
        let Some(edit) = &mut self.following.edit else { return };
        self.following.request += 1;
        edit.releases = None;
        edit.asked = edit.follow.name.clone();
        let (request, follow, client) = (self.following.request, edit.follow.clone(), self.client.clone());
        self.spawn(ctx, move || Some(Event::ReleasesOf { request, result: follow.search(&client) }));
    }

    pub(super) fn releases_arrived(&mut self, request: u64, result: Result<Vec<Release>>) {
        if let Some(edit) = self.following.edit.as_mut().filter(|_| request == self.following.request) {
            edit.releases = Some(result.map_err(|e| format!("{e:#}")));
        }
    }

    pub(super) fn follow_dialog(&mut self, ctx: &egui::Context) {
        let followed = self.following.edit.as_ref().and_then(|e| self.follows.get(e.follow.show.id)).cloned();
        let Some(edit) = &mut self.following.edit else { return };
        let (mut save, mut close, mut look) = (false, false, false);
        let modal = theme::modal(ctx, "follow").show(ctx, |ui| {
            ui.set_width(600.0);
            ui.visuals_mut().extreme_bg_color = colors(ui).background;
            ui.heading(format!("Follow {}", edit.follow.show.title()));
            ui.add_space(8.0);
            egui::Grid::new("follow choices").num_columns(2).min_col_width(100.0).spacing([20.0, 12.0]).show(ui, |ui| {
                look = edit.choices(ui);
            });
            ui.add_space(12.0);
            edit.preview(ui);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let named = !edit.follow.name.trim().is_empty();
                let text = if followed.is_some() { "Save" } else { "Start following" };
                save = ui.add_enabled(named, theme::primary(text)).clicked();
                close = button(ui, "Cancel").clicked();
            });
        });
        if save {
            let Some(edit) = self.following.edit.take() else { return };
            let follow = edit.result(followed.as_ref(), history::now());
            let unsure = follow.after.is_none();
            let title = follow.show.title().to_owned();
            let result = self.follows.set(follow);
            self.info(format!("Following {title}. Keep the app open to hear about new episodes."));
            self.report(result);
            if unsure {
                self.following.checked = None; // find out soon what is out already
            }
        } else if close || modal.should_close() {
            self.following.edit = None;
        } else if look {
            self.look_up_releases(ctx);
        }
    }
}

impl Edit {
    /// Returns whether to ask Nyaa again.
    fn choices(&mut self, ui: &mut Ui) -> bool {
        let f = &mut self.follow;
        theme::name(ui, "New episodes");
        ui.horizontal(|ui| {
            for (name, download) in [("Tell me", false), ("Download them", true)] {
                let button = if f.download == download { theme::primary(name) } else { Button::new(name) };
                if ui.add(button.min_size(vec2(120.0, 32.0))).clicked() {
                    f.download = download;
                }
            }
        });
        ui.end_row();

        let label = theme::name(ui, "Group");
        ui.vertical(|ui| {
            ui.add(theme::field(&mut f.group).hint_text("Any").desired_width(240.0)).labelled_by(label.id);
            if let Some(Ok(releases)) = &self.releases {
                let groups = f.groups(releases);
                if !groups.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.weak("Found:");
                        for g in groups.iter().take(8) {
                            if button(ui, g).clicked() {
                                f.group = g.clone();
                            }
                        }
                    });
                }
            }
        });
        ui.end_row();

        let label = theme::name(ui, "Quality");
        let mut at = QUALITIES.iter().position(|q| *q == f.quality).unwrap_or(0);
        theme::soft(ui, egui::Id::unique("quality menu"), |ui, _| {
            let menu = egui::ComboBox::from_id_salt("quality").width(130.0).selected_text(quality_text(f.quality));
            menu.show_ui(ui, |ui| {
                for (i, q) in QUALITIES.iter().enumerate() {
                    theme::choice(ui, &mut at, i, &quality_text(*q));
                }
            })
            .response
        })
        .labelled_by(label.id);
        f.quality = QUALITIES[at];
        ui.end_row();

        let label = theme::name(ui, "Name on Nyaa");
        let mut look = false;
        ui.horizontal(|ui| {
            let field = ui.add(theme::field(&mut f.name).desired_width(320.0)).labelled_by(label.id);
            look = field.lost_focus() && f.name != self.asked && !f.name.trim().is_empty();
        });
        ui.end_row();

        let label = theme::name(ui, "Season");
        ui.horizontal(|ui| {
            ui.add(theme::field(&mut self.season).hint_text("Any").desired_width(60.0).char_limit(2)).labelled_by(label.id);
            ui.weak("As release names count it");
        });
        self.season.retain(|c| c.is_ascii_digit());
        f.season = self.season.parse().ok();
        ui.end_row();
        look
    }

    /// Shows what these choices find now, so a mistake is noticed before an episode is missed.
    fn preview(&self, ui: &mut Ui) {
        match &self.releases {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak("Looking at what is on Nyaa now");
                });
            }
            Some(Err(problem)) => _ = ui.colored_label(ui.visuals().error_fg_color, problem),
            // Counted from today, also when you started following long ago.
            Some(Ok(releases)) => match (Follow { since: history::now(), ..self.follow.clone() }).latest(releases) {
                Some((episode, r)) => {
                    ui.label(format!("Newest that fits: episode {episode}, {}. You get what comes after it.", ago(history::now().saturating_sub(r.time()))));
                    ui.add(egui::Label::new(RichText::new(&r.title).weak()).truncate()).on_hover_text(&r.title);
                }
                None => {
                    ui.label("Nothing that fits in the last weeks.");
                    ui.weak("That is normal before the first episode. Otherwise try any group, or the name that releases use.");
                }
            },
        }
    }

    fn result(self, old: Option<&Follow>, now: u64) -> Follow {
        let mut f = self.follow;
        f.name = f.name.trim().to_owned();
        f.group = f.group.trim().to_owned();
        let same = |o: &Follow| (&o.name, o.season, &o.group, o.quality) == (&f.name, f.season, &f.group, f.quality);
        if let Some(old) = old {
            // A check may have finished while the window was open.
            (f.found, f.next, f.show) = (old.found.clone(), old.next, old.show.clone());
            if same(old) {
                (f.since, f.after) = (old.since, old.after);
                return f;
            }
        }
        (f.since, f.after) = (now, None);
        if let Some(Ok(releases)) = &self.releases
            && self.asked.trim() == f.name
        {
            f.start(releases);
        }
        f
    }
}

/// What to expect next, for example `Episode 5 in 2 days`.
fn outlook(f: &Follow, now: u64) -> String {
    let taken = f.found.iter().filter(|n| n.state == State::Taken).map(|n| n.episode).max();
    let mut text = match f.next {
        Some((episode, at)) if at > now => format!("Episode {episode} airs {}", anime::until(at - now)),
        Some((episode, _)) if !f.found.iter().any(|n| n.episode == episode) => format!("Episode {episode} has aired, waiting for a release"),
        _ if f.show.status == "FINISHED" => "Finished airing".into(),
        _ => "Waiting for the next episode".into(),
    };
    if let Some(n) = taken {
        text += &format!(". You got episode {n}");
    }
    text
}

fn ago(seconds: u64) -> String {
    let (number, unit) = match seconds {
        ..60 => return "just now".into(),
        60..3600 => (seconds / 60, "minute"),
        3600..86400 => (seconds / 3600, "hour"),
        _ => (seconds / 86400, "day"),
    };
    format!("{number} {unit}{} ago", if number == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::follow::tests::release;
    use egui_kittest::{Harness, kittest::Queryable};

    fn app(dir: &Path, port: u16) -> Settings {
        let s = Settings { download_dir: dir.join("files"), port_forwarding: false, port, anilist: false, ..Default::default() };
        s.save(&dir.join("settings.json")).unwrap();
        s
    }

    fn show(id: i64, name: &str) -> Show {
        let mut show = Show::default();
        (show.id, show.romaji, show.status) = (id, name.into(), "RELEASING".into());
        show
    }

    #[test]
    fn says_how_long_ago() {
        assert_eq!((ago(5), ago(60), ago(7300), ago(200_000)), ("just now".into(), "1 minute ago".into(), "2 hours ago".into(), "2 days ago".into()));
    }

    #[test]
    fn new_episodes_are_told_or_downloaded() {
        let tmp = tempfile::tempdir().unwrap();
        app(tmp.path(), 26890);
        let mut h = Harness::builder().with_size([1280.0, 800.0]).build_eframe(|cc| App::new(&cc.egui_ctx, tmp.path()).unwrap());
        h.run_steps(2);
        let ctx = h.ctx.clone();
        let a = h.state_mut();
        a.following.checked = Some(Instant::now()); // or it would ask the real site
        for (id, name, download) in [(1, "Told Show", false), (2, "Fetched Show", true)] {
            a.follows.set(Follow { download, after: Some(1), since: 1_767_225_600, ..Follow::new(&show(id, name), 0) }).unwrap();
        }
        let told = release("[A] Told Show - 02 (1080p)", "2026-01-03 10:00");
        // Not an address of Nyaa, so fetching it fails without using the network.
        let fetched = release("[A] Fetched Show - 02 (1080p)", "2026-01-03 10:00");
        let answer = || Checked { shows: None, releases: vec![(1, Ok(vec![told.clone()])), (2, Ok(vec![fetched.clone()]))] };
        a.follows_checked(&ctx, answer());
        assert_eq!(a.message.as_ref().unwrap().text, "New: Told Show episode 2");
        assert!(a.fetching.contains(&fetched.info_hash) && !a.fetching.contains(&told.info_hash));
        for _ in 0..50 {
            h.step();
            if h.state().fetching.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(h.state().follows.pending().len(), 1, "stays until it works");

        h.state_mut().message = None; // it has a button to dismiss it too
        h.get_by_label("Following (1 new)").click();
        h.run_steps(5);
        h.get_by_label("Could not be added yet. Trying again at the next check.");
        h.get_by_label("Dismiss").click();
        h.run_steps(5);
        assert_eq!(h.state().follows.waiting(), 0);
        h.state_mut().follows_checked(&ctx, answer());
        assert_eq!(h.state().follows.waiting(), 0, "told once");
        assert!(h.state().fetching.contains(&fetched.info_hash), "tried again");
        h.state_mut().took(&fetched.info_hash);
        h.state_mut().follows_checked(&ctx, Checked { shows: None, releases: vec![(1, Err(anyhow::anyhow!("offline")))] });
        assert_eq!(h.state().following.problem.as_deref(), Some("offline"));
        assert!(h.state().follows.pending().is_empty());
        h.run_steps(3);
        h.get_all_by_label("Unfollow").next().unwrap().click();
        h.run_steps(5);
        assert_eq!(h.state().follows.all().len(), 1);
    }

    #[test]
    fn changing_the_choices_starts_afresh_but_changing_the_action_does_not() {
        let old = Follow { group: "A".into(), after: Some(4), since: 1_767_225_600, ..Follow::new(&show(1, "Some Show"), 0) };
        let now = old.since + 10 * 86400;
        let releases = vec![release("[B] Some Show - 06 (1080p)", "2026-01-08 10:00")];
        let edit = |follow| Edit { follow, season: String::new(), releases: Some(Ok(releases.clone())), asked: "Some Show".into() };
        let same = edit(Follow { download: true, ..old.clone() }).result(Some(&old), now);
        assert_eq!((same.since, same.after, same.download), (old.since, Some(4), true));
        let other = edit(Follow { group: " B ".into(), ..old.clone() }).result(Some(&old), now);
        assert_eq!((other.since, other.after, other.group.as_str()), (now, Some(6), "B"));
        let unknown = Edit { releases: None, ..edit(old.clone()) }.result(None, now);
        assert_eq!(unknown.after, None);
    }

    /// Uses the real sites, and saves pictures to `target/screenshots`.
    #[test]
    #[ignore = "needs the network and a graphics driver"]
    fn live_follow_a_show() {
        let _turn = crate::app::tests::drawing();
        let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/screenshots");
        std::fs::create_dir_all(&out).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        Settings { anilist: true, ..app(tmp.path(), 26891) }.save(&tmp.path().join("settings.json")).unwrap();
        let mut h = Harness::builder()
            .with_size([1280.0, 800.0])
            .with_theme(egui::Theme::Dark)
            .allow_missing_glyphs() // titles can be in any script
            .build_eframe(|cc| App::new(&cc.egui_ctx, tmp.path()).unwrap());
        fn wait(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) {
            for _ in 0..600 {
                h.step();
                if done(h.state()) {
                    return h.run_steps(3);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            panic!("timed out: {what}; {:?}", h.state().following.problem);
        }
        wait(&mut h, "list", |a| !a.art.is_empty() && a.art.values().all(|p| !matches!(p, Picture::Loading)));
        h.render().unwrap().save(out.join("33-follow-buttons.png")).unwrap();
        h.get_all_by_label("Follow").next().unwrap().click();
        h.run_steps(5);
        wait(&mut h, "releases", |a| a.following.edit.as_ref().is_some_and(|e| matches!(e.releases, Some(Ok(_)))));
        h.run_steps(30);
        h.render().unwrap().save(out.join("34-follow-window.png")).unwrap();
        h.get_by_label("Start following").click();
        h.run_steps(5);
        assert_eq!(h.state().follows.all().len(), 1);
        wait(&mut h, "first check", |a| a.following.checked.is_some() && !a.following.checking);
        assert_eq!(h.state().follows.waiting(), 0, "nothing is new yet");

        // As if you had started before the newest episodes came out.
        let all = h.state().client.search("SubsPlease 1080p", "1_2", "0").unwrap();
        let mut picked = 0;
        for r in &all {
            let name = titles::parse(&r.title);
            let (Some(title), Some(_)) = (name.titles.first(), crate::wanted::single(&r.title)) else { continue };
            let known = h.state().follows.all().iter().any(|f| f.show.romaji == *title);
            let Some(show) = (picked < 2 && !known).then(|| h.state().anilist.find(&name).ok().flatten()).flatten() else { continue };
            let since = r.time() - 60;
            let follow = Follow { group: "SubsPlease".into(), since, ..Follow::new(&show, since) };
            h.state_mut().follows.set(follow).unwrap();
            picked += 1;
        }
        assert_eq!(picked, 2);
        h.get_by_label("Following").click();
        h.run_steps(5);
        h.get_by_label("Check now").click();
        h.run_steps(2);
        wait(&mut h, "check", |a| !a.following.checking);
        println!("{:#?}", h.state().follows.all().iter().map(|f| (&f.name, f.after, &f.found)).collect::<Vec<_>>());
        assert!(h.state().follows.waiting() >= 2);
        wait(&mut h, "covers", |a| a.art.values().all(|p| !matches!(p, Picture::Loading)));
        h.run_steps(30);
        h.render().unwrap().save(out.join("35-following.png")).unwrap();
        // Its choices go along to the Search page.
        h.get_all_by_label("Find on Nyaa").next().unwrap().click();
        h.run_steps(3);
        wait(&mut h, "search", |a| a.tab == Tab::Search && !a.searching && a.results.is_some());
        let found = &h.state().results.as_ref().unwrap().releases;
        assert!(!found.is_empty() && found.iter().all(|r| r.title.starts_with("[SubsPlease]") && r.title.contains("1080p")), "{found:#?}");
        h.run_steps(20);
        h.render().unwrap().save(out.join("36-search-group.png")).unwrap();
        let before = h.state().follows.waiting();
        // Added without starting, so nothing is really downloaded.
        let release = h.state().follows.all().iter().find_map(|f| f.waiting().next()).unwrap().release.clone();
        let ctx = h.ctx.clone();
        h.state_mut().fetch(&ctx, release, true);
        wait(&mut h, "download", |a| a.follows.waiting() == before - 1 && a.view.torrents.len() == 1);
    }
}
