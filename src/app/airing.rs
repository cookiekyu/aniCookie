//! The Airing page: shows that are on now, each with a button that looks for it on Nyaa.

use std::time::{SystemTime, UNIX_EPOCH};

use super::*;
use crate::theme::Card;

/// Times of the next episodes change, so ask again after a while.
const STALE: Duration = Duration::from_secs(60 * 60);

#[derive(Default)]
pub(super) struct Airing {
    pub(super) shows: Vec<Show>,
    /// How many pages of AniList's list are in `shows`.
    pages: u32,
    /// Whether AniList has more.
    more: bool,
    pub(super) loading: bool,
    problem: Option<String>,
    read: Option<Instant>,
}

impl App {
    fn load_airing(&mut self, ctx: &egui::Context, page: u32) {
        self.airing.loading = true;
        self.airing.problem = None;
        let client = self.anilist.clone();
        self.spawn(ctx, move || Some(Event::Airing { page, result: client.airing(page) }));
    }

    pub(super) fn airing_arrived(&mut self, page: u32, result: Result<(Vec<Show>, bool)>) {
        let a = &mut self.airing;
        a.loading = false;
        match result {
            Ok((shows, more)) => {
                if page == 1 {
                    a.shows.clear();
                    a.read = Some(Instant::now());
                }
                // The order can shift between two pages, which would list a show twice.
                for show in shows {
                    if a.shows.iter().all(|s| s.id != show.id) {
                        a.shows.push(show);
                    }
                }
                (a.pages, a.more) = (page, more);
            }
            Err(e) => a.problem = Some(format!("{e:#}")),
        }
    }

    pub(super) fn airing_tab(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let old = self.airing.read.is_none_or(|t| t.elapsed() > STALE);
        if old && !self.airing.loading && self.airing.problem.is_none() {
            self.load_airing(&ctx, 1);
        }
        let (mut find, mut load) = (None, None);
        let mut visible = Vec::new();
        egui::ScrollArea::vertical().id_salt("airing").auto_shrink(false).show(ui, |ui| {
            ui.add_space(28.0);
            column(ui, |ui| {
                let a = &self.airing;
                ui.horizontal(|ui| {
                    section(ui, "Airing now");
                    ui.weak("Most popular first, from AniList");
                });
                ui.add_space(6.0);
                self.cards(ui, a.shows.len(), |ui, i, width| {
                    let show = &a.shows[i];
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
                            };
                            let top = ui.cursor().min;
                            let clicked = card.show(ui, width).open;
                            if ui.is_rect_visible(egui::Rect::from_min_max(top, ui.cursor().right_top())) {
                                visible.push(i);
                            }
                            let button = ui.add_sized([width, 32.0], Button::new("Find on Nyaa"));
                            if clicked || button.clicked() {
                                find = Some(i);
                            }
                        });
                    });
                });
                ui.horizontal(|ui| {
                    if a.loading {
                        ui.spinner();
                        ui.weak("Getting the list from AniList");
                    } else if let Some(problem) = &a.problem {
                        ui.colored_label(ui.visuals().error_fg_color, problem);
                        if button(ui, "Try again").clicked() {
                            load = Some(if old { 1 } else { a.pages + 1 });
                        }
                    } else if a.more && button(ui, "Show more").clicked() {
                        load = Some(a.pages + 1);
                    }
                });
            });
            ui.add_space(28.0);
        });
        // Only the covers on screen, so a long list does not fetch them all at once.
        for i in visible {
            let show = self.airing.shows[i].clone();
            self.load_art(&ctx, &show, Art::Cover);
        }
        if let Some(page) = load {
            self.load_airing(&ctx, page);
        }
        if let Some(i) = find {
            let show = self.airing.shows[i].clone();
            self.find_on_nyaa(&ctx, &show);
        }
    }

    /// Searches Nyaa for a show and opens the Search page.
    fn find_on_nyaa(&mut self, ctx: &egui::Context, show: &Show) {
        // Most releases use the Japanese name in Latin letters.
        let mut names = vec![titles::search_text(&show.romaji)];
        names.extend(show.english.as_deref().map(titles::search_text));
        names.retain(|n| !n.is_empty());
        names.dedup();
        let Some(first) = names.first() else { return };
        self.query = first.clone();
        self.category = CATEGORIES.iter().position(|(id, _)| *id == "1_0").unwrap_or(0);
        self.filter = 0;
        self.wanted = Default::default();
        self.results = None;
        self.tab = Tab::Search;
        self.search_for(ctx, names);
    }
}

fn note(show: &Show) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    match show.next {
        Some((episode, at)) => format!("Episode {episode} {}", until(at.saturating_sub(now))),
        None => show.facts(),
    }
}

fn until(seconds: u64) -> String {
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
        let ids = |a: &App| a.airing.shows.iter().map(|s| s.id).collect::<Vec<_>>();
        app.airing_arrived(1, Ok((shows(&[1, 2]), true)));
        app.airing_arrived(2, Ok((shows(&[2, 3]), false)));
        assert_eq!(ids(&app), [1, 2, 3]);
        app.airing_arrived(1, Err(anyhow::anyhow!("offline")));
        assert_eq!((ids(&app), app.airing.problem.as_deref()), (vec![1, 2, 3], Some("offline")), "a failure keeps the list");
        app.airing_arrived(1, Ok((shows(&[4]), true)));
        assert_eq!(ids(&app), [4]);
    }

    /// Uses the real sites, and saves pictures to `target/screenshots`.
    #[test]
    #[ignore = "needs the network and a graphics driver"]
    fn live_airing_leads_to_nyaa() {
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
            panic!("timed out: {what}; {:?}", h.state().airing.problem);
        }
        h.get_by_label("Airing").click();
        wait(&mut h, "list", |a| !a.airing.shows.is_empty());
        wait(&mut h, "covers", |a| !a.art.is_empty() && a.art.values().all(|p| !matches!(p, Picture::Loading)));
        let (all, loaded) = (h.state().airing.shows.len(), h.state().art.len());
        assert!(loaded < all, "only covers on screen are fetched, but got {loaded} of {all}");
        assert!(h.state().art.values().any(|p| matches!(p, Picture::Ready(_))));
        h.render().unwrap().save(out.join("14-airing.png")).unwrap();

        h.get_by_label("Show more").scroll_to_me();
        h.run_steps(20);
        h.get_by_label("Show more").click();
        wait(&mut h, "second page", |a| a.airing.shows.len() > all);

        h.get_all_by_label("Find on Nyaa").next().unwrap().scroll_to_me();
        h.run_steps(20);
        h.get_all_by_label("Find on Nyaa").next().unwrap().click();
        h.run_steps(3);
        wait(&mut h, "results", |a| a.tab == Tab::Search && a.results.as_ref().is_some_and(|r| !r.releases.is_empty()));
        h.get_by_label("Open on nyaa.si");
        h.render().unwrap().save(out.join("15-found.png")).unwrap();
    }
}
