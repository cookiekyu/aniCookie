//! The Profile page: your AniList profile, with what you are watching and where to find the next episode.

use eframe::egui::{Rect, pos2, vec2};

use super::*;
use crate::profile::{DAY, Profile, Watching};
use crate::theme::{Card, cover_fit, shade};

/// Ask again after a while; the list can also be changed on the website.
const STALE: Duration = Duration::from_secs(15 * 60);
const SIDE: f32 = 190.0;
const WEEKS: u64 = 26;

#[derive(Default)]
pub(super) struct Page {
    data: Option<Profile>,
    loading: bool,
    problem: Option<String>,
    read: Option<Instant>,
}

impl Page {
    /// Your list has changed, so ask again when the page is open.
    pub(super) fn outdated(&mut self) {
        self.read = None;
    }
}

enum Act {
    Refresh,
    Website,
    /// The show, and which episode if it is not about all of them.
    Find(Show, Option<u32>),
}

impl App {
    fn load_profile(&mut self, ctx: &egui::Context) {
        let Some(token) = self.account.token().map(str::to_owned) else { return };
        self.profile.loading = true;
        self.profile.problem = None;
        self.profile.read = Some(Instant::now());
        let client = self.anilist.clone();
        self.spawn(ctx, move || {
            let result = client.profile(&token);
            Some(Event::Profile { token, result: result.map(Box::new) })
        });
    }

    pub(super) fn profile_arrived(&mut self, token: &str, result: Result<Box<Profile>>) {
        if self.account.token() != Some(token) {
            return; // signed out, or in as someone else, meanwhile
        }
        self.profile.loading = false;
        match result {
            Ok(new) => {
                if let Some(old) = &self.profile.data {
                    // A new picture has a new address.
                    for (art, changed) in [(Art::Avatar, old.avatar != new.avatar), (Art::ProfileBanner, old.banner != new.banner)] {
                        if changed {
                            self.art.remove(&(new.id, art));
                        }
                    }
                }
                self.profile.data = Some(*new);
            }
            Err(e) if e.is::<anilist::SignedOut>() => self.sign_in_ended(),
            Err(e) => self.profile.problem = Some(format!("{e:#}")),
        }
    }

    pub(super) fn profile_tab(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if self.account.token().is_none() {
            ui.add_space(28.0);
            return column(ui, |ui| {
                section(ui, "Profile");
                panel(ui, |ui| {
                    ui.label("Sign in to AniList to see your profile, your list and your favourites here.");
                    ui.add_space(8.0);
                    if ui.add(theme::primary("Sign in under Settings")).clicked() {
                        self.tab = Tab::Settings;
                        self.options.open(options::Category::Account);
                    }
                });
            });
        }
        let page = &self.profile;
        if !page.loading && page.problem.is_none() && page.read.is_none_or(|t| t.elapsed() > STALE) {
            self.load_profile(&ctx);
        }
        let mut act = None;
        let mut visible = Vec::new();
        if let Some(p) = self.profile.data.take() {
            for (art, url) in [(Art::Avatar, &p.avatar), (Art::ProfileBanner, &p.banner)] {
                self.load_picture(&ctx, (p.id, art), url, picture_name(url));
            }
            egui::ScrollArea::vertical().id_salt("profile").auto_shrink(false).show(ui, |ui| {
                self.profile_page(ui, &p, &mut visible, &mut act);
            });
            self.profile.data = Some(p);
        } else {
            ui.add_space(28.0);
            column(ui, |ui| {
                section(ui, "Profile");
                ui.horizontal(|ui| self.profile_state(ui, &mut act));
            });
        }
        for show in visible {
            self.load_art(&ctx, &show, Art::Cover);
        }
        match act {
            Some(Act::Refresh) => self.load_profile(&ctx),
            Some(Act::Website) => {
                let page = self.profile.data.as_ref().map(|p| p.page.clone()).unwrap_or_default();
                if let Err(e) = opener::open(page) {
                    self.error(format!("Could not open the browser: {e}"));
                }
            }
            Some(Act::Find(show, episode)) => self.find_episode(&ctx, &show, episode),
            None => {}
        }
    }

    /// Whether it is loading or went wrong.
    fn profile_state(&self, ui: &mut Ui, act: &mut Option<Act>) {
        if self.profile.loading {
            ui.spinner();
            ui.weak("Getting your profile from AniList");
        } else if let Some(problem) = &self.profile.problem {
            ui.colored_label(ui.visuals().error_fg_color, problem);
            if button(ui, "Try again").clicked() {
                *act = Some(Act::Refresh);
            }
        }
    }

    fn picture(&self, id: i64, art: Art) -> Option<&egui::TextureHandle> {
        match self.art.get(&(id, art))? {
            Picture::Ready(texture) => Some(texture),
            _ => None,
        }
    }

    fn profile_page(&self, ui: &mut Ui, p: &Profile, visible: &mut Vec<Show>, act: &mut Option<Act>) {
        let c = colors(ui);
        ui.spacing_mut().item_spacing.y = 0.0;
        let banner = self.picture(p.id, Art::ProfileBanner);
        let height = if banner.is_some() { 220.0 } else { 130.0 };
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        if let Some(texture) = banner {
            cover_fit(ui.painter(), texture, rect, 0);
            shade(ui.painter(), rect);
        } else {
            ui.painter().rect_filled(rect, 0, c.nav.lerp_to_gamma(c.accent, 0.35));
        }
        egui::Frame::new().fill(c.panel).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            column(ui, |ui| self.profile_head(ui, p, act));
        });
        ui.add_space(28.0);
        column(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 28.0;
                ui.allocate_ui(vec2(SIDE, 0.0), |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(SIDE);
                        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                        side(ui, p);
                    });
                });
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                    self.profile_main(ui, p, visible, act);
                });
            });
        });
        ui.add_space(28.0);
    }

    fn profile_head(&self, ui: &mut Ui, p: &Profile, act: &mut Option<Act>) {
        const OVERLAP: f32 = 90.0;
        let c = colors(ui);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 28.0;
            let (space, _) = ui.allocate_exact_size(vec2(SIDE, SIDE - OVERLAP + 14.0), Sense::hover());
            let avatar = Rect::from_min_size(pos2(space.left(), space.top() - OVERLAP), egui::Vec2::splat(SIDE));
            if let Some(texture) = self.picture(p.id, Art::Avatar) {
                cover_fit(ui.painter(), texture, avatar, 4);
            } else {
                let letter = p.name.chars().next().unwrap_or_default().to_uppercase().to_string();
                ui.painter().rect_filled(avatar, 4, c.accent);
                ui.painter().text(avatar.center(), egui::Align2::CENTER_CENTER, letter, egui::FontId::proportional(72.0), c.on_accent);
            }
            ui.allocate_ui_with_layout(vec2(ui.available_width(), space.height()), Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if !p.page.is_empty() && ui.add(theme::primary("Open on AniList")).clicked() {
                    *act = Some(Act::Website);
                }
                if ui.add_enabled(!self.profile.loading, Button::new("Refresh")).clicked() {
                    *act = Some(Act::Refresh);
                }
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.add_space(20.0);
                    ui.add(egui::Label::new(theme::bold(&p.name, 24.0).color(c.strong)).truncate());
                    if self.profile.loading || self.profile.problem.is_some() {
                        ui.horizontal(|ui| self.profile_state(ui, act));
                    } else if let Some(at) = p.since {
                        ui.weak(format!("On AniList since {}", history::month(at)));
                    }
                });
            });
        });
    }

    fn profile_main(&self, ui: &mut Ui, p: &Profile, visible: &mut Vec<Show>, act: &mut Option<Act>) {
        let mean = if p.mean > 0.0 { format!("{:.1}", p.mean) } else { "–".into() };
        let numbers = [
            (thousands(p.shows), "Shows"),
            (thousands(p.episodes), "Episodes watched"),
            (format!("{:.1}", p.minutes as f64 / 1440.0), "Days watched"),
            (mean, "Mean score"),
        ];
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.columns(numbers.len(), |parts| {
                for (ui, (number, what)) in parts.iter_mut().zip(&numbers) {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    panel(ui, |ui| {
                        ui.label(theme::bold(number, 24.0).color(colors(ui).strong));
                        ui.label(*what);
                    });
                }
            });
        });
        ui.add_space(20.0);

        let now = history::now();
        ui.horizontal(|ui| {
            section(ui, "Watching");
            ui.weak(match p.watching.len() {
                1 => "1 show".into(),
                n => format!("{n} shows"),
            });
        });
        if p.watching.is_empty() {
            panel(ui, |ui| ui.label("Nothing is set to Watching on your AniList list."));
        }
        ui.push_id("watching", |ui| {
            self.cards(ui, p.watching.len(), |ui, i, width| {
                let w = &p.watching[i];
                let next = w.next(now);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    let hint = if next.is_some() { "Find next on Nyaa" } else { "Find on Nyaa" };
                    let mut find = self.profile_card(ui, &w.show, &progress(w, now), w.fraction(), hint, width, visible);
                    let text = if next.is_some() { hint } else { "Up to date" };
                    let size = vec2(width, 30.0);
                    find |= ui.add_enabled_ui(next.is_some(), |ui| ui.add_sized(size, Button::new(text)).clicked()).inner;
                    if find {
                        // A film is not numbered.
                        *act = Some(Act::Find(w.show.clone(), next.filter(|_| w.show.episodes != Some(1))));
                    }
                });
            });
        });
        ui.add_space(14.0);

        ui.horizontal(|ui| {
            section(ui, "Activity");
            ui.weak("Last 6 months");
        });
        panel(ui, |ui| activity(ui, p, now));

        if !p.favourites.is_empty() {
            ui.add_space(20.0);
            section(ui, "Favourites");
            ui.push_id("favourites", |ui| {
                self.cards(ui, p.favourites.len(), |ui, i, width| {
                    let (show, score) = &p.favourites[i];
                    let note = score.map_or_else(|| show.facts(), |s| format!("Your score {s}/10"));
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        if self.profile_card(ui, show, &note, 0.0, "Find on Nyaa", width, visible) {
                            *act = Some(Act::Find(show.clone(), None));
                        }
                    });
                });
            });
        }
    }

    /// Returns whether it was pressed.
    #[allow(clippy::too_many_arguments)]
    fn profile_card(&self, ui: &mut Ui, show: &Show, note: &str, progress: f32, hint: &str, width: f32, visible: &mut Vec<Show>) -> bool {
        let top = ui.cursor().min;
        let card = Card {
            title: show.title(),
            note,
            cover: self.picture(show.id, Art::Cover),
            color: theme::parse_color(&show.color),
            progress,
            badge: None,
            play: "",
            hint,
        };
        let open = ui.push_id(show.id, |ui| card.show(ui, width)).inner.open;
        // Only the covers on screen are fetched.
        if ui.is_rect_visible(Rect::from_min_max(top, ui.cursor().right_top())) {
            visible.push(show.clone());
        }
        open
    }
}

/// A name for the file, so that a new picture is not mistaken for the old one.
fn picture_name(url: &str) -> String {
    let name = url.rsplit('/').next().unwrap_or_default();
    format!("user-{}", name.chars().filter(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c)).collect::<String>())
}

fn progress(w: &Watching, now: u64) -> String {
    if let (None, Some((episode, at))) = (w.next(now), w.show.next) {
        return format!("Episode {episode} {}", anime::until(at.saturating_sub(now)));
    }
    match (w.progress, w.show.episodes) {
        (0, _) => "Not started".into(),
        (n, Some(all)) => format!("Episode {n} of {all}"),
        (n, None) => format!("Episode {n}"),
    }
}

fn side(ui: &mut Ui, p: &Profile) {
    let c = colors(ui);
    section(ui, "My list");
    panel(ui, |ui| {
        let paused = c.good.lerp_to_gamma(c.bad, 0.5);
        for (status, name, color) in [
            ("CURRENT", "Watching", c.link),
            ("REPEATING", "Rewatching", c.accent),
            ("COMPLETED", "Completed", c.good),
            ("PLANNING", "Planning", c.weak),
            ("PAUSED", "Paused", paused),
            ("DROPPED", "Dropped", c.bad),
        ] {
            let count = p.statuses.get(status).copied().unwrap_or(0);
            if count == 0 && status == "REPEATING" {
                continue;
            }
            line(ui, Some(color), name, count);
        }
    });
    if p.genres.is_empty() {
        return;
    }
    ui.add_space(20.0);
    section(ui, "Top genres");
    let most = p.genres.iter().map(|(_, n)| *n).max().unwrap_or(1).max(1);
    panel(ui, |ui| {
        for (genre, count) in &p.genres {
            ui.spacing_mut().item_spacing.y = 5.0;
            line(ui, None, genre, *count);
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
            ui.painter().rect_filled(rect, 2, c.background);
            let part = rect.width() * *count as f32 / most as f32;
            ui.painter().rect_filled(rect.with_max_x(rect.left() + part), 2, c.link);
            ui.add_space(3.0);
        }
    });
}

fn line(ui: &mut Ui, dot: Option<Color32>, name: &str, count: u64) {
    ui.horizontal(|ui| {
        if let Some(color) = dot {
            let (rect, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
            ui.painter().circle_filled(rect.center(), 4.0, color);
        }
        ui.label(name);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(theme::bold(thousands(count), 14.0).color(colors(ui).strong));
        });
    });
}

/// A small square for each day, a week in each column, with today at the end.
fn activity(ui: &mut Ui, p: &Profile, now: u64) {
    const SPACE: f32 = 4.0;
    const HEIGHT: f32 = 11.0;
    let c = colors(ui);
    let today = now / DAY;
    let first = today + 1 - WEEKS * 7;
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 7.0 * (HEIGHT + SPACE) - SPACE), Sense::hover());
    let step = vec2((rect.width() + SPACE) / WEEKS as f32, HEIGHT + SPACE);
    let pointer = response.hover_pos();
    let mut pointed = None;
    for day in first..=today {
        let i = day - first;
        let at = rect.min + vec2((i / 7) as f32 * step.x, (i % 7) as f32 * step.y);
        let square = Rect::from_min_size(at, step - vec2(SPACE, SPACE));
        let amount = p.activity.get(&day).copied().unwrap_or(0);
        let color = match amount {
            0 => c.raised,
            1 => c.raised.lerp_to_gamma(c.accent, 0.5),
            2..=4 => c.accent,
            _ => c.link,
        };
        ui.painter().rect_filled(square, 2, color);
        if pointer.is_some_and(|at| square.contains(at)) {
            pointed = Some((day, amount));
        }
    }
    if let Some((day, amount)) = pointed {
        let what = match amount {
            0 => "nothing".into(),
            1 => "1 update".into(),
            n => format!("{n} updates"),
        };
        response.on_hover_text_at_pointer(format!("{}: {what}", history::day(day * DAY + DAY / 2, now)));
    }
}

fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::sync::tests::{CODE, app, stand_in, until};
    use egui_kittest::{Harness, kittest::Queryable};
    use serde_json::{Value, json};

    const COVERS: &str = "https://s4.anilist.co/file/anilistcdn/media/anime/cover/medium/";

    fn show(id: i64, name: &str, episodes: u32, cover: &str) -> Value {
        json!({ "id": id, "title": { "romaji": name }, "format": "TV", "seasonYear": 2020, "episodes": episodes,
            "coverImage": { "large": if cover.is_empty() { String::new() } else { format!("{COVERS}{cover}") } } })
    }

    fn viewer(banner: &str, favourites: Vec<Value>) -> Value {
        let today = history::now() / DAY;
        let days: Vec<Value> = (0..180).filter(|d| d % 5 < 3).map(|d| json!({ "date": (today - d) * DAY, "amount": d * 7 % 11 })).collect();
        json!({ "id": 5, "name": "YourName", "siteUrl": "https://anilist.co/user/YourName", "createdAt": 1_615_700_000,
            "bannerImage": banner, "avatar": { "large": "" },
            "statistics": { "anime": { "count": 74, "episodesWatched": 1042, "minutesWatched": 25_056, "meanScore": 78.4,
                "statuses": [{ "status": "CURRENT", "count": 5 }, { "status": "COMPLETED", "count": 64 }, { "status": "PLANNING", "count": 22 },
                    { "status": "PAUSED", "count": 3 }, { "status": "DROPPED", "count": 2 }],
                "genres": [{ "genre": "Action", "count": 48 }, { "genre": "Fantasy", "count": 37 }, { "genre": "Drama", "count": 31 },
                    { "genre": "Comedy", "count": 26 }, { "genre": "Adventure", "count": 22 }] } },
            "stats": { "activityHistory": days },
            "favourites": { "anime": { "nodes": favourites } } })
    }

    #[test]
    fn numbers_and_file_names() {
        assert_eq!([0, 999, 1042, 1_234_567].map(thousands), ["0", "999", "1,042", "1,234,567"]);
        assert_eq!(picture_name("https://s4.anilist.co/user/avatar/b5-aB?/../x:y.png"), "user-xy.png");
    }

    #[test]
    fn shows_the_profile_of_whoever_is_signed_in() {
        let (api, list) = stand_in();
        list.lock().unwrap().viewer = viewer("", vec![show(3, "Best", 12, "")]);
        list.lock().unwrap().watching = json!([
            { "progress": 4, "media": show(1, "First 2nd Season", 12, "") }, { "progress": 12, "media": show(2, "Second", 12, "") }]);
        let tmp = tempfile::tempdir().unwrap();
        let mut h = Harness::builder().with_size([1280.0, 1600.0]).build_eframe(|cc| app(&cc.egui_ctx, tmp.path(), 26894, &api));
        h.state_mut().tab = Tab::Profile;
        h.run_steps(3);
        h.get_by_label("Sign in under Settings");
        assert!(!h.state().profile.loading, "nothing to ask for yet");

        h.state_mut().account.sign_in("YourName".into(), CODE.into()).unwrap();
        until(&mut h, |a| a.profile.data.is_some());
        h.run_steps(3);
        for text in ["YourName", "On AniList since March 2021", "1,042", "17.4", "78.4", "2 shows", "Find next on Nyaa", "Up to date", "Best"] {
            h.get_by_label(text);
        }

        // Cards paint their notes, so those cannot be found by name.
        let mut w = h.state().profile.data.as_ref().unwrap().watching[0].clone();
        assert_eq!(progress(&w, 0), "Episode 4 of 12");
        w.show.next = Some((5, 2 * DAY));
        assert_eq!(progress(&w, 0), "Episode 5 in 2 days");

        // An answer for another account must not show up.
        let other = Profile { name: "Other".into(), ..Default::default() };
        h.state_mut().profile_arrived("another-code", Ok(Box::new(other)));
        assert_eq!(h.state().profile.data.as_ref().unwrap().name, "YourName");

        // A failure keeps what was there, and does not ask over and over.
        h.state_mut().profile_arrived(CODE, Err(anyhow::anyhow!("offline")));
        h.run_steps(3);
        h.get_by_label("offline");
        h.get_by_label("YourName");
        assert!(!h.state().profile.loading);

        // The sign-in ends: the profile goes too.
        list.lock().unwrap().ended = true;
        h.get_by_label("Try again").click();
        until(&mut h, |a| a.account.token().is_none());
        assert!(h.state().profile.data.is_none() && !h.state().profile.loading);
        h.run_steps(2);
        h.get_by_label("Sign in under Settings");
    }

    #[test]
    fn asks_for_the_right_episode() {
        let tmp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut a = app(&ctx, tmp.path(), 26895, "http://127.0.0.1:9");
        let of = |name: &str| Show::from_json(&show(1, name, 12, "")).unwrap();
        a.fill_in_search(&of("First 2nd Season"), Some(5)).unwrap();
        assert_eq!((a.query.as_str(), a.wanted.season.as_str(), a.wanted.episode.as_str()), ("First", "2", "5"));
        assert_eq!(CATEGORIES[a.category].1, "Anime - English-translated", "unless you turn that off");
        a.settings.english_subs = false;
        a.fill_in_search(&of("First 2nd Season"), None).unwrap();
        assert_eq!(CATEGORIES[a.category].1, "Anime");
        assert!(a.wanted.read().is_any(), "only narrowed down for one episode");
    }

    #[test]
    fn searches_by_the_english_title_first() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = app(&egui::Context::default(), tmp.path(), 26897, "http://127.0.0.1:9");
        let mut both = Show::from_json(&show(1, "Sousou no Frieren", 12, "")).unwrap();
        assert_eq!(a.fill_in_search(&both, None).unwrap(), ["Sousou no Frieren"], "it has no English title");
        both.english = Some("Frieren: Beyond Journey’s End".into());
        assert_eq!(a.fill_in_search(&both, None).unwrap(), ["Frieren Beyond Journey's End", "Sousou no Frieren"]);
        assert_eq!(a.query, "Frieren Beyond Journey's End");

        let mut follow = crate::follow::Follow::new(&both, 0);
        a.follows.set(follow.clone()).unwrap();
        assert_eq!(a.fill_in_search(&both, None).unwrap(), ["Frieren Beyond Journey's End", "Sousou no Frieren"]);
        follow.name = "My Name".into();
        a.follows.set(follow).unwrap();
        assert_eq!(a.fill_in_search(&both, None).unwrap()[0], "My Name", "typed by hand");
    }

    /// Saves pictures to `target/screenshots`, with made-up numbers and covers from AniList.
    #[test]
    #[ignore = "needs the network and a graphics driver"]
    fn profile_pictures() {
        let _turn = crate::app::tests::drawing();
        let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/screenshots");
        std::fs::create_dir_all(&out).unwrap();
        let (api, list) = stand_in();
        let watching = [
            (113415, "Jujutsu Kaisen", 17, 24, "bx113415-LHBAeoZDIsnF.jpg"),
            (11061, "Hunter x Hunter (2011)", 92, 148, "bx11061-y5gsT1hoHuHw.png"),
            (21087, "One-Punch Man", 5, 12, "bx21087-B5DHjqZ3kW4b.jpg"),
            (5114, "Fullmetal Alchemist: Brotherhood", 31, 64, "bx5114-nSWCgQlmOMtj.jpg"),
            (21459, "My Hero Academia", 13, 13, "bx21459-nYh85uj2Fuwr.jpg"),
        ];
        let favourites = [
            (16498, "Attack on Titan", 10.0, "bx16498-buvcRTBx4NSm.jpg"),
            (1535, "Death Note", 9.0, "bx1535-kUgkcrfOrkUM.jpg"),
            (101922, "Demon Slayer", 9.5, "bx101922-WBsBl0ClmgYL.jpg"),
        ];
        let favourites = favourites.map(|(id, name, score, cover)| {
            let mut show = show(id, name, 12, cover);
            show["mediaListEntry"] = json!({ "score": score });
            show
        });
        {
            let mut list = list.lock().unwrap();
            list.viewer = viewer("https://s4.anilist.co/file/anilistcdn/media/anime/banner/101922-33MtJGsUSxga.jpg", favourites.into());
            list.watching = watching.map(|(id, name, at, all, cover)| json!({ "progress": at, "media": show(id, name, all, cover) })).into_iter().collect();
        }
        let tmp = tempfile::tempdir().unwrap();
        let mut h = Harness::builder()
            .with_size([1280.0, 1500.0])
            .with_theme(egui::Theme::Dark)
            .build_eframe(|cc| app(&cc.egui_ctx, tmp.path(), 26896, &api));
        h.state_mut().account.sign_in("YourName".into(), CODE.into()).unwrap();
        h.get_by_label("Profile").click();
        until(&mut h, |a| a.art.len() >= 9 && a.art.values().all(|p| !matches!(p, Picture::Loading)));
        assert!(h.state().art.values().all(|p| matches!(p, Picture::Ready(_))));
        h.run_steps(40);
        h.render().unwrap().save(out.join("22-profile.png")).unwrap();
        h.set_size([900.0, 700.0].into());
        h.run_steps(10);
        h.render().unwrap().save(out.join("23-profile-small.png")).unwrap();
    }
}
