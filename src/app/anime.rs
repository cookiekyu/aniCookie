//! The Anime page, where the app starts: shows that are on now, or those you search for on AniList,
//! each with a cover that leads to a search for it on Nyaa.

use std::time::{SystemTime, UNIX_EPOCH};

use super::*;
use crate::theme::Card;

/// Times of the next episodes change, so ask again after a while.
const STALE: Duration = Duration::from_secs(60 * 60);

#[derive(Default)]
pub(super) struct Anime {
    /// The search box.
    text: String,
    airing: List,
    /// What you searched for, shown instead of `airing`.
    found: Option<List>,
}

/// A list from AniList that arrives page by page.
#[derive(Default)]
struct List {
    /// Empty for the shows that are on now.
    search: String,
    shows: Vec<Show>,
    /// How many pages of AniList's list are in `shows`.
    pages: u32,
    /// Whether AniList has more.
    more: bool,
    loading: bool,
    problem: Option<String>,
    read: Option<Instant>,
}

impl Anime {
    fn list(&self) -> &List {
        self.found.as_ref().unwrap_or(&self.airing)
    }

    /// The list for `search`, unless you have moved on to another one.
    fn list_for(&mut self, search: &str) -> Option<&mut List> {
        if search.is_empty() { Some(&mut self.airing) } else { self.found.as_mut().filter(|l| l.search == search) }
    }
}

impl App {
    fn load_anime(&mut self, ctx: &egui::Context, search: String, page: u32) {
        let Some(list) = self.anime.list_for(&search) else { return };
        list.loading = true;
        list.problem = None;
        let client = self.anilist.clone();
        self.spawn(ctx, move || {
            let result = client.list(&search, page);
            Some(Event::Anime { search, page, result })
        });
    }

    pub(super) fn anime_arrived(&mut self, search: &str, page: u32, result: Result<(Vec<Show>, bool)>) {
        let Some(list) = self.anime.list_for(search) else { return };
        list.loading = false;
        match result {
            Ok((shows, more)) => {
                if page == 1 {
                    list.shows.clear();
                    list.read = Some(Instant::now());
                }
                // The order can shift between two pages, which would list a show twice.
                for show in shows {
                    if list.shows.iter().all(|s| s.id != show.id) {
                        list.shows.push(show);
                    }
                }
                (list.pages, list.more) = (page, more);
            }
            Err(e) => list.problem = Some(format!("{e:#}")),
        }
    }

    /// Shows what is in the search box, or what is on now if it is empty.
    fn search_anime(&mut self, ctx: &egui::Context) {
        let search = self.anime.text.trim().to_owned();
        if search.is_empty() {
            self.anime.found = None;
        } else if self.anime.found.as_ref().is_none_or(|l| l.search != search || l.problem.is_some()) {
            self.anime.found = Some(List { search: search.clone(), ..Default::default() });
            self.load_anime(ctx, search, 1);
        }
    }

    pub(super) fn anime_tab(&mut self, ui: &mut Ui) {
        ui.add_space(28.0);
        column(ui, |ui| self.follow_switch(ui));
        if self.following.open {
            return self.following_page(ui);
        }
        let ctx = ui.ctx().clone();
        let airing = &self.anime.airing;
        let old = airing.read.is_none_or(|t| t.elapsed() > STALE);
        // With AniList turned off, nothing is asked for until you press a button.
        let wanted = self.settings.anilist || airing.read.is_some();
        if self.anime.found.is_none() && old && wanted && !airing.loading && airing.problem.is_none() {
            self.load_anime(&ctx, String::new(), 1);
        }
        ui.add_space(14.0);
        column(ui, |ui| self.anime_search_bar(ui));
        ui.add_space(12.0);

        let (mut find, mut follow, mut load) = (None, None, None);
        let mut visible = Vec::new();
        let list = self.anime.list();
        // Each list keeps its own place.
        egui::ScrollArea::vertical().id_salt(("anime", &list.search)).auto_shrink(false).show(ui, |ui| {
            ui.add_space(12.0);
            column(ui, |ui| {
                ui.horizontal(|ui| {
                    if list.search.is_empty() {
                        section(ui, "Airing now");
                        ui.weak("Most popular first, from AniList");
                    } else {
                        section(ui, "Results");
                        ui.weak(format!("For “{}”, from AniList", list.search));
                    }
                });
                ui.add_space(6.0);
                self.cards(ui, list.shows.len(), |ui, i, width| {
                    let show = &list.shows[i];
                    ui.push_id(show.id, |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(width);
                            let cover = match self.art.get(&(show.id, Art::Cover)) {
                                Some(Picture::Ready(texture)) => Some(texture),
                                _ => None,
                            };
                            let card = Card {
                                title: show.title(),
                                note: &note(show),
                                cover,
                                color: theme::parse_color(&show.color),
                                progress: 0.0,
                                badge: None,
                                play: "",
                                hint: "Find on Nyaa",
                            };
                            let top = ui.cursor().min;
                            if card.show(ui, width).open {
                                find = Some(show.clone());
                            }
                            if ui.is_rect_visible(egui::Rect::from_min_max(top, ui.cursor().right_top())) {
                                visible.push(show.clone());
                            }
                            if self.follow_button(ui, show, width) {
                                follow = Some(show.clone());
                            }
                        });
                    });
                });
                let next = if list.search.is_empty() && old { 1 } else { list.pages + 1 };
                ui.horizontal(|ui| {
                    if list.loading {
                        ui.spinner();
                        ui.weak(if list.search.is_empty() { "Getting the list from AniList" } else { "Searching AniList" });
                    } else if let Some(problem) = &list.problem {
                        ui.colored_label(ui.visuals().error_fg_color, problem);
                        if button(ui, "Try again").clicked() {
                            load = Some(next);
                        }
                    } else if list.read.is_none() {
                        ui.label("AniList is turned off in Settings.");
                        if button(ui, "Show airing anime").clicked() {
                            load = Some(next);
                        }
                    } else if list.shows.is_empty() {
                        ui.label("Nothing found. Try the Japanese or English name.");
                    } else if list.more && button(ui, "Show more").clicked() {
                        load = Some(next);
                    }
                });
            });
            ui.add_space(28.0);
        });
        let search = list.search.clone();
        // Only the covers on screen, so a long list does not fetch them all at once.
        for show in visible {
            self.load_art(&ctx, &show, Art::Cover);
        }
        if let Some(page) = load {
            self.load_anime(&ctx, search, page);
        }
        if let Some(show) = follow {
            self.follow_show(&ctx, &show);
        }
        if let Some(show) = find {
            self.find_on_nyaa(&ctx, &show);
        }
    }

    fn anime_search_bar(&mut self, ui: &mut Ui) {
        let (mut go, mut clear) = (false, false);
        ui.horizontal(|ui| {
            let anime = &mut self.anime;
            let field = ui.add(theme::field(&mut anime.text).hint_text("Search anime on AniList").desired_width(420.0));
            field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Search anime"));
            go = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            clear = field.changed() && anime.text.trim().is_empty();
            go |= ui.add(theme::primary("Search").min_size([90.0, 32.0].into())).clicked();
            if anime.found.is_some() {
                clear |= button(ui, "Back to airing").clicked();
            }
        });
        if clear {
            self.anime.text.clear();
        }
        if go || clear {
            self.search_anime(ui.ctx());
        }
    }

    /// Searches Nyaa for a show and opens the Search page.
    pub(super) fn find_on_nyaa(&mut self, ctx: &egui::Context, show: &Show) {
        self.find_episode(ctx, show, None);
    }

    /// The same for one episode, or for all of them if it is `None`.
    pub(super) fn find_episode(&mut self, ctx: &egui::Context, show: &Show, episode: Option<u32>) {
        if let Some(names) = self.fill_in_search(show, episode) {
            self.search_for(ctx, names);
        }
    }

    /// Returns the names to try.
    pub(super) fn fill_in_search(&mut self, show: &Show, episode: Option<u32>) -> Option<Vec<String>> {
        // The Japanese name in Latin letters is for when nothing is found under the English one.
        let romaji = titles::search_text(&show.romaji);
        let mut names: Vec<String> = show.english.as_deref().map(titles::search_text).into_iter().chain([romaji.clone()]).collect();
        self.wanted = Default::default();
        let mut season = [Some(&show.romaji), show.english.as_ref()].into_iter().flatten().find_map(|n| titles::split_season(n).1);
        if let Some(follow) = self.follows.get(show.id) {
            // A name you typed yourself goes first.
            let typed = titles::normal(&follow.name) != titles::normal(&romaji);
            names.insert(if typed { 0 } else { names.len() }, follow.name.trim().to_owned());
            (self.wanted.group, self.wanted.quality) = (follow.group.clone(), follow.quality);
            season = follow.season;
        }
        if let Some(episode) = episode {
            self.wanted.episode = episode.to_string();
            self.wanted.season = season.map(|s| s.to_string()).unwrap_or_default();
        }
        names.retain(|n| !n.is_empty());
        names.dedup();
        self.query = names.first()?.clone();
        let category = if self.settings.english_subs { nyaa::ENGLISH_ANIME } else { nyaa::ANIME };
        self.category = CATEGORIES.iter().position(|(id, _)| *id == category).unwrap_or(0);
        self.filter = 0;
        self.results = None;
        self.tab = Tab::Search;
        Some(names)
    }
}

fn note(show: &Show) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    match show.next {
        Some((episode, at)) => format!("Episode {episode} {}", until(at.saturating_sub(now))),
        None => show.facts(),
    }
}

pub(super) fn until(seconds: u64) -> String {
    let (number, unit) = match seconds {
        0 => return "is out".into(),
        1..3600 => (seconds.div_ceil(60), "minute"),
        3600..86400 => (seconds / 3600, "hour"),
        _ => (seconds / 86400, "day"),
    };
    format!("in {number} {unit}{}", if number == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn says_when_the_next_episode_airs() {
        assert_eq!(until(0), "is out");
        assert_eq!(until(20), "in 1 minute");
        assert_eq!(until(7300), "in 2 hours");
        assert_eq!(until(86400), "in 1 day");
    }

    #[test]
    fn pages_are_joined_without_repeats() {
        let tmp = tempfile::tempdir().unwrap();
        let settings = Settings { download_dir: tmp.path().join("files"), port_forwarding: false, port: 26884, ..Default::default() };
        settings.save(&tmp.path().join("settings.json")).unwrap();
        let mut app = App::new(&egui::Context::default(), tmp.path()).unwrap();
        let shows = |ids: &[i64]| {
            let show = |id: &i64| {
                let mut show = Show::default();
                show.id = *id;
                show
            };
            ids.iter().map(show).collect::<Vec<_>>()
        };
        let ids = |a: &App| a.anime.list().shows.iter().map(|s| s.id).collect::<Vec<_>>();
        app.anime_arrived("", 1, Ok((shows(&[1, 2]), true)));
        app.anime_arrived("", 2, Ok((shows(&[2, 3]), false)));
        assert_eq!(ids(&app), [1, 2, 3]);
        app.anime_arrived("", 1, Err(anyhow::anyhow!("offline")));
        assert_eq!((ids(&app), app.anime.list().problem.as_deref()), (vec![1, 2, 3], Some("offline")), "a failure keeps the list");
        app.anime_arrived("", 1, Ok((shows(&[4]), true)));
        assert_eq!(ids(&app), [4]);

        // An answer to an earlier search must not replace the current one.
        app.anime.found = Some(List { search: "new".into(), ..Default::default() });
        app.anime_arrived("old", 1, Ok((shows(&[5]), false)));
        assert!(ids(&app).is_empty());
        app.anime_arrived("new", 1, Ok((shows(&[6]), false)));
        assert_eq!(ids(&app), [6]);
        app.anime.text = " ".into();
        app.search_anime(&egui::Context::default());
        assert_eq!(ids(&app), [4], "an empty search goes back to what is on now");
    }

    #[test]
    fn asks_nothing_by_itself_when_anilist_is_off() {
        let tmp = tempfile::tempdir().unwrap();
        let settings = Settings { download_dir: tmp.path().join("files"), port_forwarding: false, port: 26886, anilist: false, ..Default::default() };
        settings.save(&tmp.path().join("settings.json")).unwrap();
        let mut h = Harness::builder().build_eframe(|cc| App::new(&cc.egui_ctx, tmp.path()).unwrap());
        h.run_steps(5);
        assert!(!h.state().anime.airing.loading);
        h.get_by_label("Show airing anime");
    }

    /// Uses the real sites, and saves pictures to `target/screenshots`.
    #[test]
    #[ignore = "needs the network and a graphics driver"]
    fn live_anime_leads_to_nyaa() {
        let _turn = crate::app::tests::drawing();
        let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/screenshots");
        std::fs::create_dir_all(&out).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let settings = Settings { download_dir: tmp.path().join("files"), port_forwarding: false, port: 26883, ..Default::default() };
        settings.save(&tmp.path().join("settings.json")).unwrap();
        let mut h = Harness::builder()
            .with_size([1280.0, 800.0])
            .with_theme(egui::Theme::Dark)
            .allow_missing_glyphs() // titles can be in any script
            .build_eframe(|cc| App::new(&cc.egui_ctx, tmp.path()).unwrap());
        fn wait(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) {
            for _ in 0..300 {
                h.step();
                if done(h.state()) {
                    return h.run_steps(3);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            panic!("timed out: {what}; {:?}", h.state().anime.list().problem);
        }
        // The app opens on this page.
        wait(&mut h, "list", |a| !a.anime.airing.shows.is_empty());
        wait(&mut h, "covers", |a| !a.art.is_empty() && a.art.values().all(|p| !matches!(p, Picture::Loading)));
        let (all, loaded) = (h.state().anime.airing.shows.len(), h.state().art.len());
        assert!(loaded < all, "only covers on screen are fetched, but got {loaded} of {all}");
        assert!(h.state().art.values().any(|p| matches!(p, Picture::Ready(_))));
        h.render().unwrap().save(out.join("14-anime.png")).unwrap();

        h.get_by_label("Show more").scroll_to_me();
        h.run_steps(20);
        h.get_by_label("Show more").click();
        wait(&mut h, "second page", |a| a.anime.airing.shows.len() > all);

        h.get_by_label("Search anime").focus();
        h.run_steps(2);
        h.get_by_label("Search anime").type_text("frieren");
        h.run_steps(2);
        h.key_press(Key::Enter);
        h.run_steps(2);
        wait(&mut h, "search", |a| a.anime.found.as_ref().is_some_and(|l| !l.shows.is_empty()));
        wait(&mut h, "found covers", |a| a.art.values().all(|p| !matches!(p, Picture::Loading)));
        assert_eq!(h.state().anime.list().shows[0].romaji, "Sousou no Frieren");
        h.get_by_label("Frieren: Beyond Journey’s End").hover();
        h.run_steps(45);
        h.render().unwrap().save(out.join("18-anime-search.png")).unwrap();
        h.get_by_label("Back to airing").click();
        h.run_steps(3);
        assert!(h.state().anime.found.is_none() && h.state().anime.text.is_empty());
        h.state_mut().anime.text = "frieren".into();
        let ctx = h.ctx.clone();
        h.state_mut().search_anime(&ctx);
        wait(&mut h, "search again", |a| !a.anime.list().shows.is_empty());
        h.get_by_label("Frieren: Beyond Journey’s End").click();
        h.run_steps(3);
        wait(&mut h, "results", |a| a.tab == Tab::Search && a.results.as_ref().is_some_and(|r| !r.releases.is_empty()));
        h.get_by_label("Open on nyaa.si");
        h.render().unwrap().save(out.join("15-found.png")).unwrap();
    }
}
