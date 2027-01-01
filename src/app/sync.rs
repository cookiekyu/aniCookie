//! Keeps your AniList list up to date with what you finish here.

use super::*;
use crate::account::{self, Watched};
use crate::anilist::{SignedOut, Update};

/// After a failure, such as no connection.
const RETRY: Duration = Duration::from_secs(90);

#[derive(Default)]
pub(super) struct Sync {
    code: String,
    signing_in: bool,
    sending: bool,
    problem: Option<(String, Instant)>,
    /// The latest change, for the Settings page.
    last: Option<String>,
}

/// What is known about the show of a finished video.
enum Place {
    LookingUp,
    /// AniList does not have it, or perhaps under another season: you decide.
    Unsure,
    Known(Show),
}

impl App {
    /// Call when a video goes from not watched to watched.
    pub(super) fn finished_watching(&mut self, path: &Path) {
        let Some(video) = self.library.get(path).cloned() else { return };
        if let Err(e) = self.history.add(&video, history::now()) {
            self.error(format!("{e:#}"));
        }
        if !self.account.is_linked() {
            return;
        }
        let item = Watched { file: video.name(), group: video.group.clone() };
        if self.account.waiting.contains(&item) {
            return;
        }
        let ask = matches!(self.place(&item), Place::Unsure);
        self.account.waiting.push(item);
        self.save_account();
        if ask {
            self.info("AniList: not sure which show that was. Choose it under Settings to update your list.");
        }
    }

    fn save_account(&mut self) {
        if let Err(e) = self.account.save() {
            self.error(format!("{e:#}"));
        }
    }

    fn place(&self, item: &Watched) -> Place {
        let Some(key) = item.guess().key() else { return Place::Unsure };
        match self.shows.get_sure(&key) {
            Some(show) => Place::Known(show.clone()),
            None if self.settings.anilist && self.shows.needs_lookup(&key) => Place::LookingUp,
            None => Place::Unsure,
        }
    }

    /// How many finished videos need you to choose a show.
    pub(super) fn unsure(&self) -> usize {
        self.account.waiting.iter().filter(|w| matches!(self.place(w), Place::Unsure)).count()
    }

    /// The next finished video whose show AniList has not been asked about.
    pub(super) fn unknown_watched(&self) -> Option<(String, titles::Guess)> {
        let item = self.account.waiting.iter().find(|w| matches!(self.place(w), Place::LookingUp))?;
        let guess = item.guess();
        Some((guess.key()?, guess))
    }

    /// Sends the next finished video, one at a time.
    pub(super) fn send_watched(&mut self, ctx: &egui::Context) {
        let resting = self.sync.problem.as_ref().is_some_and(|(_, at)| at.elapsed() < RETRY);
        if self.sync.sending || resting {
            return;
        }
        let Some(token) = self.account.token().map(str::to_owned) else { return };
        let next = self.account.waiting.iter().find_map(|w| match self.place(w) {
            Place::Known(show) => Some((w.clone(), show)),
            _ => None,
        });
        let Some((item, show)) = next else { return };
        self.sync.sending = true;
        let client = self.anilist.clone();
        self.spawn(ctx, move || {
            let result = client.watched(&token, show.id, item.guess().episode);
            Some(Event::Sent { item, title: show.title().to_owned(), result })
        });
    }

    pub(super) fn sent(&mut self, item: &Watched, title: &str, result: Result<Update>) {
        self.sync.sending = false;
        let text = match result {
            Ok(Update::Unchanged) => None,
            Ok(Update::Progress { episode, of }) => {
                let of = of.map(|n| format!(" of {n}")).unwrap_or_default();
                Some(format!("AniList: {title}, episode {episode}{of}"))
            }
            Ok(Update::Completed) => Some(format!("AniList: {title} completed")),
            Ok(Update::NoSuchEpisode) => {
                let file = &item.file;
                Some(format!("AniList: left your list as it is, because {title} has no episode that fits \"{file}\""))
            }
            Err(e) => {
                if e.is::<SignedOut>() {
                    self.sign_in_ended();
                } else {
                    // Another one may work, so this one goes last.
                    self.account.waiting.retain(|w| w != item);
                    self.account.waiting.push(item.clone());
                    self.sync.problem = Some((format!("{e:#}"), Instant::now()));
                }
                return;
            }
        };
        self.sync.problem = None;
        self.profile.outdated();
        self.account.waiting.retain(|w| w != item);
        self.save_account();
        if let Some(text) = text {
            self.sync.last = Some(text.trim_start_matches("AniList: ").to_owned());
            if self.message.as_ref().is_none_or(|m| !m.error) {
                self.info(text);
            }
        }
    }

    pub(super) fn sign_in_ended(&mut self) {
        self.profile = Default::default();
        if let Err(e) = self.account.expire() {
            return self.error(format!("{e:#}"));
        }
        self.error("AniList ended your sign-in. Sign in again under Settings to keep your list up to date.");
    }

    fn sign_in(&mut self, ctx: &egui::Context) {
        let Some(token) = account::read_code(&self.sync.code) else {
            return self.error("That is not a code from AniList. Copy the whole text it shows after you allow the app.");
        };
        self.save_account(); // keeps the app ID
        self.message = None;
        self.sync.signing_in = true;
        let client = self.anilist.clone();
        self.spawn(ctx, move || {
            let result = client.account_name(&token).map(|name| (name, token));
            Some(Event::SignedIn(result))
        });
    }

    pub(super) fn signed_in(&mut self, result: Result<(String, String)>) {
        self.sync.signing_in = false;
        let result = result.and_then(|(name, token)| {
            self.account.sign_in(name.clone(), token)?;
            self.profile = Default::default();
            Ok(name)
        });
        match result {
            Ok(name) => {
                self.sync = Sync { sending: self.sync.sending, ..Default::default() };
                self.info(format!("Signed in to AniList as {name}. What you finish from now on updates your list."));
            }
            Err(e) if e.is::<SignedOut>() => self.error("AniList did not accept that code. Get a new one and paste all of it."),
            Err(e) => self.error(format!("Could not sign in to AniList: {e:#}")),
        }
    }

    pub(super) fn account_settings(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let (mut sign_in, mut sign_out) = (false, false);
        let mut visit = None;
        settings_group(ui, "AniList account", |ui| {
            if self.account.token().is_some() {
                theme::name(ui, "Signed in as");
                ui.horizontal(|ui| {
                    ui.label(theme::bold(&self.account.name, 14.0));
                    sign_out = button(ui, "Sign out").clicked();
                });
                ui.end_row();
                theme::name(ui, "Your list");
                options::wrapped(ui, |ui| _ = ui.label("Updated when you finish an episode, and set to Completed after the last one"));
                ui.end_row();
                if let Some(last) = &self.sync.last {
                    theme::name(ui, "Last change");
                    ui.label(last);
                    ui.end_row();
                }
                return;
            }
            theme::name(ui, "Sync your list");
            options::wrapped(ui, |ui| {
                ui.label(if self.account.is_linked() {
                    "AniList ended your sign-in. Finished episodes wait here until you sign in again."
                } else {
                    "Sign in, and finishing an episode or a show updates your AniList list by itself."
                });
            });
            ui.end_row();

            let label = theme::name(ui, "1. App ID");
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    let field = theme::field(&mut self.account.app_id).desired_width(110.0).hint_text("Number");
                    ui.add(field).labelled_by(label.id);
                    if button(ui, "Create one on AniList").clicked() {
                        visit = Some(account::REGISTER_PAGE.to_owned());
                    }
                    if button(ui, "Copy redirect URL").clicked() {
                        ui.ctx().copy_text(account::REDIRECT.into());
                    }
                });
                ui.weak("Any name will do. Paste the redirect URL there, then type the ID it shows here.");
            });
            ui.end_row();

            theme::name(ui, "2. Allow it");
            ui.horizontal(|ui| {
                let page = account::sign_in_page(&self.account.app_id);
                if ui.add_enabled(page.is_some(), Button::new("Open AniList")).clicked() {
                    visit = page;
                }
                ui.weak("Opens your browser, where AniList shows a code to copy");
            });
            ui.end_row();

            let label = theme::name(ui, "3. Code");
            ui.horizontal(|ui| {
                let field = theme::field(&mut self.sync.code).password(true).desired_width(280.0);
                let field = ui.add(field).labelled_by(label.id);
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                let ready = !self.sync.signing_in && !self.sync.code.trim().is_empty();
                sign_in = ui.add_enabled(ready, theme::primary("Sign in")).clicked() || (enter && ready);
                if self.sync.signing_in {
                    ui.spinner();
                }
            });
            ui.end_row();
        });
        self.waiting_list(ui);

        if let Some(page) = visit {
            self.save_account();
            if let Err(e) = opener::open(page) {
                self.error(format!("Could not open the browser: {e}"));
            }
        }
        if sign_in {
            self.sign_in(&ctx);
        }
        if sign_out {
            self.sync.last = None;
            self.sync.problem = None;
            self.profile = Default::default();
            match self.account.sign_out() {
                Ok(()) => self.info("Signed out of AniList. Your list there stays as it is."),
                Err(e) => self.error(format!("{e:#}")),
            }
        }
    }

    /// Finished videos that are not on your list yet.
    fn waiting_list(&mut self, ui: &mut Ui) {
        if self.account.waiting.is_empty() {
            return;
        }
        let ctx = ui.ctx().clone();
        let (mut skip, mut choose) = (None, None);
        section(ui, "Waiting for AniList");
        panel(ui, |ui| {
            if let Some((problem, _)) = &self.sync.problem {
                ui.weak(format!("{problem}. Trying again shortly."));
            }
            for item in &self.account.waiting {
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, "Skip").on_hover_text("Leaves your list as it is").clicked() {
                            skip = Some(item.clone());
                        }
                        match self.place(item) {
                            Place::Unsure => {
                                let guess = item.guess();
                                if let Some(key) = guess.key()
                                    && button(ui, "Choose show").clicked()
                                {
                                    let text = guess.titles.into_iter().next().unwrap_or_default();
                                    choose = Some(Fix { keys: vec![key], text, searching: false, found: None });
                                }
                            }
                            Place::LookingUp => _ = ui.weak("Looking it up"),
                            Place::Known(show) => _ = ui.weak(show.title()),
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(&item.file).truncate()));
                    });
                });
            }
        });
        ui.add_space(18.0);
        if let Some(item) = skip {
            self.account.waiting.retain(|w| *w != item);
            self.save_account();
        }
        if let Some(fix) = choose {
            self.fix = Some(fix);
            self.fix_search(&ctx);
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::Mutex;

    pub(in crate::app) const CODE: &str = "a-code-that-is-long-enough";

    /// What the stand-in for AniList was asked to change, and the list it keeps.
    #[derive(Default)]
    pub(in crate::app) struct List {
        changes: Vec<String>,
        entry: serde_json::Value,
        pub(in crate::app) ended: bool,
        /// What it says about your profile and your list.
        pub(in crate::app) viewer: serde_json::Value,
        pub(in crate::app) watching: serde_json::Value,
    }

    /// Answers like AniList, for one show with 12 episodes.
    pub(in crate::app) fn stand_in() -> (String, Arc<Mutex<List>>) {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", server.local_addr().unwrap());
        let list = Arc::new(Mutex::new(List::default()));
        let shared = list.clone();
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let mut reader = BufReader::new(stream.unwrap());
                let (mut length, mut allowed) = (0, false);
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    let lower = line.to_lowercase();
                    if let Some(n) = lower.strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                    allowed |= lower.trim() == format!("authorization: bearer {CODE}");
                    if line.trim().is_empty() {
                        break;
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
                let query = body["query"].as_str().unwrap();
                let mut list = shared.lock().unwrap();
                let (status, answer) = if !allowed || list.ended {
                    ("400 Bad Request", serde_json::json!({ "data": null, "errors": [{ "message": "Invalid token", "status": 400 }] }))
                } else if query.contains("statistics") {
                    ("200 OK", serde_json::json!({ "data": { "Viewer": list.viewer } }))
                } else if query.contains("MediaListCollection") {
                    ("200 OK", serde_json::json!({ "data": { "MediaListCollection": { "lists": [{ "entries": list.watching }] } } }))
                } else if query.contains("Viewer") {
                    ("200 OK", serde_json::json!({ "data": { "Viewer": { "name": "Tester" } } }))
                } else if query.starts_with("mutation") {
                    let value = |key: &str| {
                        let rest = &query[query.find(key).unwrap() + key.len()..];
                        rest[..rest.find([',', ')']).unwrap()].to_owned()
                    };
                    let progress: u32 = value("progress:").parse().unwrap();
                    list.changes.push(format!("{} {} {progress}", body["variables"]["id"], value("status:")));
                    list.entry = serde_json::json!({ "status": value("status:"), "progress": progress, "repeat": 0 });
                    ("200 OK", serde_json::json!({ "data": { "SaveMediaListEntry": { "progress": progress } } }))
                } else {
                    let media = serde_json::json!({ "episodes": 12, "format": "TV", "mediaListEntry": list.entry });
                    ("200 OK", serde_json::json!({ "data": { "Media": media } }))
                };
                let answer = answer.to_string();
                let head = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", answer.len());
                reader.get_mut().write_all((head + &answer).as_bytes()).unwrap();
            }
        });
        (address, list)
    }

    pub(in crate::app) fn app(ctx: &egui::Context, dir: &Path, port: u16, api: &str) -> App {
        // Without lookups, so nothing asks the real AniList.
        let settings = Settings { download_dir: dir.join("files"), port_forwarding: false, anilist: false, port, ..Default::default() };
        settings.save(&dir.join("settings.json")).unwrap();
        let mut app = App::new(ctx, dir).unwrap();
        app.anilist = Arc::new(anilist::Client::at(api));
        let mut show = Show::default();
        (show.id, show.romaji) = (7, "Show".into());
        app.shows.set(&["show|1|0".into(), "show|2|0".into()], Some(show), false).unwrap();
        app
    }

    fn finish(app: &mut App, name: &str) {
        let path = app.settings.download_dir.join(name);
        app.library.add(vec![Finished { path: path.clone(), group: "Show".into(), size: 1 }]);
        app.tx.send(Event::Played(Progress { path, position: 950.0, duration: 1000.0, ended: false, now: player::Now::Playing })).unwrap();
    }

    fn wait(app: &mut App, ctx: &egui::Context, what: &str, done: impl Fn(&App) -> bool) {
        for _ in 0..200 {
            app.handle_events(ctx);
            app.send_watched(ctx);
            if done(app) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("timed out: {what}, {:?}", app.message.as_ref().map(|m| &m.text));
    }

    #[test]
    fn finished_episodes_reach_the_list() {
        let (api, list) = stand_in();
        let changes = || list.lock().unwrap().changes.clone();
        let tmp = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        let mut a = app(&ctx, tmp.path(), 26891, &api);

        // Nothing is kept or sent before signing in.
        finish(&mut a, "Show - 01.mkv");
        a.handle_events(&ctx);
        assert!(a.account.waiting.is_empty());
        a.sync.code = "the-wrong-code-entirely".into();
        a.sign_in(&ctx);
        wait(&mut a, &ctx, "refused", |a| !a.sync.signing_in);
        assert!(!a.account.is_linked() && a.message.as_ref().unwrap().error);
        a.sync.code = CODE.into();
        a.sign_in(&ctx);
        wait(&mut a, &ctx, "signed in", |a| a.account.is_linked());

        finish(&mut a, "Show - 02.mkv");
        wait(&mut a, &ctx, "episode 2", |a| a.sync.last.is_some());
        assert_eq!(a.message.as_ref().unwrap().text, "AniList: Show, episode 2 of 12");
        assert_eq!(changes(), ["7 CURRENT 2"]);

        // Another season is not assumed to be this show, and waits for you.
        finish(&mut a, "Show S2 - 03.mkv");
        a.handle_events(&ctx);
        a.send_watched(&ctx);
        assert_eq!((a.unsure(), a.sync.sending), (1, false));

        // The sign-in ends: the last episode waits, also while the app is closed.
        list.lock().unwrap().ended = true;
        finish(&mut a, "Show - 12.mkv");
        wait(&mut a, &ctx, "ended", |a| a.account.token().is_none());
        assert_eq!((a.account.waiting.len(), changes().len()), (2, 1));
        drop(a);
        list.lock().unwrap().ended = false;
        let mut a = app(&ctx, tmp.path(), 26892, &api);
        a.sync.code = CODE.into();
        a.sign_in(&ctx);
        wait(&mut a, &ctx, "completed", |a| a.account.waiting.len() == 1);
        assert_eq!(changes(), ["7 CURRENT 2", "7 COMPLETED 12"]);

        // Choosing the show by hand settles the other season; the list is already further.
        let show = a.shows.get("show|2|0").cloned();
        a.set_show(&["show|2|0".into()], show, true);
        wait(&mut a, &ctx, "chosen", |a| a.account.waiting.is_empty());
        assert_eq!(changes().len(), 2);
    }

    pub(in crate::app) fn until(h: &mut Harness<'_, App>, done: impl Fn(&App) -> bool) {
        for _ in 0..200 {
            h.step();
            if done(h.state()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("timed out");
    }

    /// Saves pictures of the account section to `target/screenshots`.
    #[test]
    #[ignore = "needs a graphics driver"]
    fn account_pictures() {
        let _turn = crate::app::tests::drawing();
        let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/screenshots");
        std::fs::create_dir_all(&out).unwrap();
        let (api, _list) = stand_in();
        let tmp = tempfile::tempdir().unwrap();
        let mut h = Harness::builder()
            .with_size([1280.0, 800.0])
            .with_theme(egui::Theme::Dark)
            .build_eframe(|cc| app(&cc.egui_ctx, tmp.path(), 26893, &api));
        h.state_mut().tab = Tab::Settings;
        h.state_mut().account.app_id = "12345".into();
        h.run_steps(3);
        h.get_by_label("Open AniList");
        h.render().unwrap().save(out.join("20-anilist-sign-in.png")).unwrap();

        h.state_mut().sync.code = CODE.into();
        h.run_steps(2);
        h.get_by_label("Sign in").click();
        until(&mut h, |a| a.account.is_linked());
        finish(h.state_mut(), "Show - 05.mkv");
        until(&mut h, |a| a.sync.last.is_some());
        finish(h.state_mut(), "Show S2 - 03.mkv");
        h.run_steps(5);
        h.get_by_label("Settings (1)");
        h.get_by_label("Choose show");
        h.render().unwrap().save(out.join("21-anilist-signed-in.png")).unwrap();
        h.get_by_label("Skip").click();
        h.run_steps(5);
        assert!(h.state().account.waiting.is_empty());
    }
}
