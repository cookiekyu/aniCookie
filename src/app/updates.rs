//! Offers new versions of the app and installs them.

use super::*;
use crate::update::{self, Update, Updater};

/// How often it looks while the app stays open.
const EVERY: Duration = Duration::from_secs(12 * 3600);

pub(super) enum Step {
    Offered,
    /// From 0 to 1.
    Loading(f32),
    /// It starts the next time.
    Installed,
}

pub(super) struct Updates {
    /// `None` in tests, which must not change the program that runs them.
    source: Option<(Updater, PathBuf)>,
    checking: bool,
    checked: Option<Instant>,
    new: Option<(Update, Step)>,
    hidden: bool,
}

pub(super) enum News {
    /// `asked` when you pressed the button.
    Checked { asked: bool, result: Result<Option<Update>> },
    Loading(f32),
    Installed(Result<()>),
}

impl Updates {
    pub(super) fn new() -> Self {
        let program = std::env::current_exe().ok().filter(|_| !cfg!(test));
        if let Some(program) = program.clone() {
            std::thread::spawn(move || update::clean_up(&program));
        }
        Self { source: program.map(|p| (Updater::new(), p)), checking: false, checked: None, new: None, hidden: false }
    }
}

impl App {
    pub(super) fn check_updates(&mut self, ctx: &egui::Context, asked: bool) {
        let u = &mut self.updates;
        let due = self.settings.updates && u.checked.is_none_or(|t| t.elapsed() > EVERY);
        let started = u.new.as_ref().is_some_and(|(_, step)| !matches!(step, Step::Offered));
        let Some((updater, _)) = u.source.clone().filter(|_| (due || asked) && !u.checking && !started) else { return };
        u.checking = true;
        u.checked = Some(Instant::now());
        self.spawn(ctx, move || Some(Event::Update(News::Checked { asked, result: updater.check(update::VERSION) })));
    }

    pub(super) fn update_news(&mut self, ctx: &egui::Context, news: News) {
        match news {
            News::Checked { asked, result } => {
                self.updates.checking = false;
                match result {
                    Ok(Some(new)) => {
                        let known = self.updates.new.as_ref().is_some_and(|(u, _)| *u == new);
                        self.updates.hidden &= known && !asked;
                        self.updates.new = Some((new, Step::Offered));
                    }
                    Ok(None) if asked => self.info(format!("You have the latest version, {}", update::VERSION)),
                    Err(e) if asked => self.error(format!("Could not look for updates: {e:#}")),
                    // Being offline is nothing to bother anyone with.
                    _ => {}
                }
            }
            News::Loading(part) => {
                if let Some((_, step)) = &mut self.updates.new {
                    *step = Step::Loading(part);
                }
            }
            News::Installed(Ok(())) => {
                if let Some((_, step)) = &mut self.updates.new {
                    *step = Step::Installed;
                }
                // Not in the middle of an episode; then there is a button for it.
                if self.watching.is_none() && self.playing.is_empty() {
                    self.restart(ctx);
                }
            }
            News::Installed(Err(e)) => {
                if let Some((_, step)) = &mut self.updates.new {
                    *step = Step::Offered;
                }
                self.error(format!("Could not update: {e:#}"));
            }
        }
    }

    fn install_update(&mut self, ctx: &egui::Context) {
        let Some((updater, program)) = self.updates.source.clone() else { return };
        let Some((new, step @ Step::Offered)) = &mut self.updates.new else { return };
        *step = Step::Loading(0.0);
        let new = new.clone();
        self.message = None;
        let (tx, wake) = (self.tx.clone(), ctx.clone());
        self.spawn(ctx, move || {
            let result = updater.install(&new, &program, |part| {
                let _ = tx.send(Event::Update(News::Loading(part)));
                wake.request_repaint();
            });
            Some(Event::Update(News::Installed(result)))
        });
    }

    /// Closes the window as usual, so progress is saved. `main` then starts the new version.
    fn restart(&mut self, ctx: &egui::Context) {
        if let Some((_, program)) = &self.updates.source {
            let _ = update::RESTART.set(program.clone());
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    pub(super) fn update_bar(&mut self, ui: &mut Ui) {
        let Some((new, step)) = self.updates.new.as_ref().filter(|_| !self.updates.hidden) else { return };
        let text = match step {
            Step::Offered => format!("AniCookie {} is available. You have {}.", new.version, update::VERSION),
            Step::Loading(part) => format!("Downloading AniCookie {}: {:.0}%", new.version, part * 100.0),
            Step::Installed => format!("AniCookie {} is installed. It starts when you open the app again.", new.version),
        };
        let page = new.page();
        let (mut go, mut look, mut later) = (false, false, false);
        let frame = egui::Frame::new().fill(colors(ui).raised).inner_margin(egui::Margin::symmetric(28, 8));
        egui::Panel::bottom("update").frame(frame).show(ui, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !matches!(step, Step::Loading(_)) {
                    later = button(ui, "Later").clicked();
                    look = button(ui, "What's new").clicked();
                    let name = if matches!(step, Step::Offered) { "Update and restart" } else { "Restart now" };
                    go = ui.add(theme::primary(name)).clicked();
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(text).truncate()));
            });
        });
        let installed = matches!(step, Step::Installed);
        if go && installed {
            self.restart(ui.ctx());
        } else if go {
            self.install_update(ui.ctx());
        } else if later {
            self.updates.hidden = true;
        } else if look && let Err(e) = opener::open(page) {
            self.error(format!("Could not open the page: {e}"));
        }
    }

    pub(super) fn update_setting(&mut self, ui: &mut Ui) {
        theme::name(ui, &format!("Version {}", update::VERSION));
        ui.horizontal(|ui| {
            checkbox(ui, &mut self.draft.updates, "Look for new versions by itself");
            let text = if self.updates.checking { "Checking…" } else { "Check now" };
            if ui.add_enabled_ui(!self.updates.checking, |ui| button(ui, text)).inner.clicked() {
                self.check_updates(ui.ctx(), true);
            }
            ui.weak("Asks github.com. Nothing is installed until you say so");
        });
        ui.end_row();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::tests::stand_in;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn offers_and_installs() {
        let tmp = tempfile::tempdir().unwrap();
        let settings = Settings { download_dir: tmp.path().join("files"), port_forwarding: false, anilist: false, port: 26895, ..Default::default() };
        settings.save(&tmp.path().join("settings.json")).unwrap();
        let mut h = Harness::builder().with_size([1280.0, 800.0]).allow_missing_glyphs().build_eframe(|cc| App::new(&cc.egui_ctx, tmp.path()).unwrap());
        fn wait(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) {
            for _ in 0..200 {
                h.step();
                if done(h.state()) {
                    return h.run_steps(2);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!("timed out: {what}");
        }
        let step = |a: &App, right: fn(&Step) -> bool| a.updates.new.as_ref().is_some_and(|(_, s)| right(s));
        let program = tmp.path().join("anicookie.exe");
        std::fs::write(&program, "old").unwrap();
        assert!(h.state().updates.source.is_none(), "tests ask nobody");

        // Up to date: only says so when asked.
        h.state_mut().updates.source = Some((stand_in(update::VERSION, b"MZ", None), program.clone()));
        let ctx = h.ctx.clone();
        wait(&mut h, "checked by itself", |a| a.updates.checked.is_some() && !a.updates.checking);
        assert!(h.state().message.is_none() && h.state().updates.new.is_none());
        h.state_mut().check_updates(&ctx, true);
        wait(&mut h, "checked when asked", |a| a.message.as_ref().is_some_and(|m| m.text.contains("latest version")));

        // A damaged download is reported and can be tried again.
        h.state_mut().updates.source = Some((stand_in("9.0.0", b"MZ new", Some(&"0".repeat(64))), program.clone()));
        h.state_mut().check_updates(&ctx, true);
        wait(&mut h, "offered", |a| step(a, |s| matches!(s, Step::Offered)));
        h.get_by_label("Update and restart").click();
        wait(&mut h, "damaged", |a| a.message.as_ref().is_some_and(|m| m.error && m.text.contains("damaged")));
        assert_eq!(std::fs::read(&program).unwrap(), b"old");

        // Later hides it, until you ask again.
        h.get_by_label("Later").click();
        h.run_steps(2);
        assert!(h.query_by_label("Update and restart").is_none());
        h.state_mut().updates.source = Some((stand_in("9.0.0", b"MZ new", None), program.clone()));
        h.state_mut().check_updates(&ctx, true);
        wait(&mut h, "offered again", |a| !a.updates.checking);

        // While something plays it installs, but leaves the restart to you.
        h.state_mut().playing.insert("episode.mkv".into());
        h.get_by_label("Update and restart").click();
        wait(&mut h, "installed", |a| step(a, |s| matches!(s, Step::Installed)));
        assert_eq!(std::fs::read(&program).unwrap(), b"MZ new");
        assert!(update::RESTART.get().is_none());
        h.get_by_label("Restart now").click();
        h.run_steps(2);
        assert_eq!(update::RESTART.get(), Some(&program));
    }
}
