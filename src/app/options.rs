//! The Settings page: its categories, the list of them, and the search.

use super::*;
use crate::palettes::PALETTES;
use eframe::egui::{Modifiers, Rect, vec2};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum Category {
    #[default]
    Account,
    Appearance,
    Searching,
    Downloads,
    Storage,
    Watching,
    Updates,
}

impl Category {
    const ALL: [Self; 7] = [Self::Account, Self::Appearance, Self::Searching, Self::Downloads, Self::Storage, Self::Watching, Self::Updates];

    fn name(self) -> &'static str {
        match self {
            Self::Account => "Account",
            Self::Appearance => "Appearance",
            Self::Searching => "Searching",
            Self::Downloads => "Downloads",
            Self::Storage => "Storage",
            Self::Watching => "Watching",
            Self::Updates => "Updates",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Group {
    Account,
    Theme,
    Window,
    Searching,
    Downloads,
    Connection,
    Storage,
    Watching,
    Updates,
}

/// In the order of the page, with the words to find each one by, besides the name of its category.
const GROUPS: [(Group, Category, &str); 9] = [
    (Group::Account, Category::Account, "anilist account sync your list sign in sign out log in app id allow it code waiting"),
    (Group::Theme, Category::Appearance, "theme colours colors dark light mode"),
    (Group::Window, Category::Appearance, "window resolution size"),
    (Group::Searching, Category::Searching, "search subtitles only english language subs category nyaa"),
    (Group::Downloads, Category::Downloads, "download folder download limit upload limit speed downloads at once seeding stop at ratio"),
    (Group::Connection, Category::Downloads, "connection incoming port router open upnp forwarding network"),
    (Group::Storage, Category::Storage, "drive disk space unfinished streams downloaded videos old streams delete clear watched free"),
    (
        Group::Watching,
        Category::Watching,
        "video player mpv always use the windows default player separate window discord profile status \
         names and posters anilist covers skip button openings endings intro aniskip",
    ),
    (Group::Updates, Category::Updates, "version new versions check now github"),
];

fn matches(group: Group, category: Category, words: &str, text: &str) -> bool {
    let mut all = format!("{} {words}", category.name()).to_lowercase();
    if group == Group::Theme {
        // Who types AniList means the website, not the theme that looks like it.
        PALETTES.iter().filter(|p| p.id != "auto").for_each(|p| all += &format!(" {}", p.name.to_lowercase()));
    }
    text.to_lowercase().split_whitespace().all(|w| all.contains(w))
}

#[derive(Default)]
pub(super) struct Options {
    category: Category,
    /// What to look for in every category; empty shows just the open one.
    search: String,
}

impl Options {
    pub(super) fn open(&mut self, category: Category) {
        self.category = category;
        self.search.clear();
    }

    fn shown(&self) -> Vec<(Group, Category)> {
        let text = self.search.trim();
        let wanted = |(g, c, words): &(Group, Category, &str)| if text.is_empty() { *c == self.category } else { matches(*g, *c, words, text) };
        GROUPS.iter().filter(|g| wanted(g)).map(|(g, c, _)| (*g, *c)).collect()
    }
}

/// A row of `settings_group` that goes on below when the window is narrow. In a grid, egui's own one does not know its
/// width in the first frame, and would jump.
pub(super) fn wrapped(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let from = ui.cursor().min + GRID_SPACING / 2.0; // a grid's cursor is in the middle of the gap
    let place = Rect::from_min_size(from, vec2(ui.max_rect().right() - from.x, ui.spacing().interact_size.y));
    let layout = Layout::left_to_right(Align::Center).with_main_wrap(true);
    ui.scope_builder(egui::UiBuilder::new().max_rect(place).layout(layout), add);
}

impl App {
    pub(super) fn settings_tab(&mut self, ui: &mut Ui) {
        const GAP: f32 = 28.0;
        const BAR: f32 = 32.0;
        let all = ui.available_rect_before_wrap();
        let all = all.with_max_y(all.bottom() - GAP); // or the buttons touch the edge of the window
        let side = Rect::from_min_size(all.min, vec2(if all.width() < 1000.0 { 170.0 } else { 210.0 }, all.height()));
        let page = all.with_min_x(side.right() + GAP);
        let shown = self.options.shown();
        ui.scope_builder(egui::UiBuilder::new().max_rect(side), |ui| self.settings_list(ui, &shown));

        ui.scope_builder(egui::UiBuilder::new().max_rect(page.with_max_y(page.bottom() - BAR - 16.0)), |ui| {
            let salt = (self.options.category, self.options.search.clone());
            egui::ScrollArea::vertical().id_salt(salt).auto_shrink(false).show(ui, |ui| {
                if shown.is_empty() {
                    ui.label(format!("No setting found for \u{201c}{}\u{201d}.", self.options.search.trim()));
                }
                for (group, _) in &shown {
                    ui.push_id(format!("{group:?}"), |ui| self.settings_of(ui, *group));
                }
            });
        });
        ui.scope_builder(egui::UiBuilder::new().max_rect(page.with_min_y(page.bottom() - BAR)), |ui| self.save_bar(ui));
    }

    /// The search and the categories. While searching, it marks those that something was found in.
    fn settings_list(&mut self, ui: &mut Ui, shown: &[(Group, Category)]) {
        let find = ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F));
        let options = &mut self.options;
        let field = ui.add(theme::field(&mut options.search).hint_text("Search settings").desired_width(f32::INFINITY));
        field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Search settings"));
        if find {
            field.request_focus();
        }
        if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            options.search.clear();
        }
        ui.add_space(8.0);
        ui.spacing_mut().item_spacing.y = 2.0;
        let unsure = self.unsure();
        for category in Category::ALL {
            let name = match category {
                Category::Account if unsure > 0 => format!("{} ({unsure})", category.name()),
                _ => category.name().to_owned(),
            };
            if theme::side_link(ui, &name, shown.iter().any(|(_, c)| *c == category)).clicked() {
                self.options.open(category);
            }
        }
    }

    fn settings_of(&mut self, ui: &mut Ui, group: Group) {
        match group {
            Group::Account => self.account_settings(ui),
            Group::Theme => {
                section(ui, "Theme");
                if let Some(p) = panel(ui, |ui| theme::picker(ui, &self.settings.theme)) {
                    self.set_theme(ui.ctx(), p.id);
                }
                ui.add_space(18.0);
            }
            Group::Window => settings_group(ui, "Window", |ui| self.resolution_setting(ui)),
            Group::Searching => settings_group(ui, "Searching", |ui| self.search_settings(ui)),
            Group::Downloads => settings_group(ui, "Downloads", |ui| self.download_settings(ui)),
            Group::Connection => settings_group(ui, "Connection", |ui| self.connection_settings(ui)),
            Group::Storage => {
                section(ui, "Storage");
                panel(ui, |ui| self.storage_settings(ui));
                ui.add_space(18.0);
            }
            Group::Watching => settings_group(ui, "Watching", |ui| self.watching_settings(ui)),
            Group::Updates => settings_group(ui, "Updates", |ui| self.update_setting(ui)),
        }
    }

    /// Applies at once and is saved by itself, unlike the settings with a Save button.
    pub(super) fn set_theme(&mut self, ctx: &egui::Context, id: &str) {
        theme::choose(ctx, id);
        self.settings.theme = id.into();
        self.draft.theme = id.into();
        if let Err(e) = self.settings.save(&self.settings_path) {
            self.error(format!("{e:#}"));
        }
    }

    fn search_settings(&mut self, ui: &mut Ui) {
        theme::name(ui, "Subtitles");
        wrapped(ui, |ui| {
            checkbox(ui, &mut self.draft.english_subs, "Only English subtitles");
            ui.weak("When you click a show to find it on Nyaa. You can pick another category there");
        });
        ui.end_row();
    }

    fn download_settings(&mut self, ui: &mut Ui) {
        let d = &mut self.draft;
        theme::name(ui, "Download folder");
        wrapped(ui, |ui| {
            ui.label(d.download_dir.display().to_string());
            if button(ui, "Change…").clicked() {
                let (tx, ctx, start) = (self.tx.clone(), ui.ctx().clone(), d.download_dir.clone());
                std::thread::spawn(move || {
                    if let Some(path) = rfd::FileDialog::new().set_directory(start).pick_folder() {
                        let _ = tx.send(Event::PickedFolder(path));
                        ctx.request_repaint();
                    }
                });
            }
        });
        ui.end_row();

        for (name, value) in [("Download limit", &mut d.download_limit), ("Upload limit", &mut d.upload_limit)] {
            let label = theme::name(ui, name);
            wrapped(ui, |ui| {
                ui.add(theme::Soft(egui::DragValue::new(value).range(0..=2_000_000).speed(10).suffix(" KiB/s"))).labelled_by(label.id);
                ui.weak("0 means no limit");
            });
            ui.end_row();
        }

        let label = theme::name(ui, "Downloads at once");
        ui.add(theme::Soft(egui::DragValue::new(&mut d.active_downloads).range(1..=50))).labelled_by(label.id);
        ui.end_row();

        theme::name(ui, "Seeding");
        wrapped(ui, |ui| {
            let label = checkbox(ui, &mut d.stop_seeding, "Stop at ratio");
            ui.add_enabled(d.stop_seeding, theme::Soft(egui::DragValue::new(&mut d.stop_ratio).range(0.0..=100.0).speed(0.05).fixed_decimals(2))).labelled_by(label.id);
            ui.weak("1.00 means you have uploaded as much as you downloaded");
        });
        ui.end_row();
    }

    fn watching_settings(&mut self, ui: &mut Ui) {
        let d = &mut self.draft;
        theme::name(ui, "Video player");
        wrapped(ui, |ui| {
            checkbox(ui, &mut d.default_player, "Always use the Windows default player");
            ui.weak(if self.mpv.is_some() { "Otherwise mpv, which remembers your position" } else { "mpv was not found" });
        });
        ui.end_row();
        ui.label("");
        ui.horizontal(|ui| {
            ui.add_enabled_ui(self.mpv.is_some() && !d.default_player, |ui| {
                checkbox(ui, &mut d.own_window, "Play in a separate mpv window, not inside the app")
            });
        });
        ui.end_row();

        theme::name(ui, "Discord");
        wrapped(ui, |ui| {
            let available = self.discord.is_available();
            ui.add_enabled_ui(available, |ui| checkbox(ui, &mut d.discord, "Show what I'm watching on my profile"));
            ui.weak(if available { "Others see the show, the episode and the time. Needs mpv" } else { "Not set up in this version" });
        });
        ui.end_row();

        theme::name(ui, "Names and posters");
        wrapped(ui, |ui| {
            checkbox(ui, &mut d.anilist, "Get them from AniList");
            ui.weak("Sends the show names found in your file names to anilist.co");
        });
        ui.end_row();

        theme::name(ui, "Skip button");
        wrapped(ui, |ui| {
            ui.add_enabled_ui(d.anilist, |ui| checkbox(ui, &mut d.aniskip, "Find openings and endings with AniSkip"));
            ui.weak("Sends the show and episode to aniskip.com if the video has no chapters for them");
        });
        ui.end_row();
    }

    fn connection_settings(&mut self, ui: &mut Ui) {
        let d = &mut self.draft;
        let label = theme::name(ui, "Incoming port");
        wrapped(ui, |ui| {
            ui.add(theme::Soft(egui::DragValue::new(&mut d.port).range(1024..=65535))).labelled_by(label.id);
            checkbox(ui, &mut d.port_forwarding, "Ask the router to open it (UPnP)");
        });
        ui.end_row();
    }

    /// Stays in view, for the changes in every category.
    fn save_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let changed = self.draft != self.settings;
            if ui.add_enabled(changed, theme::primary("Save")).clicked() {
                match self.draft.save(&self.settings_path) {
                    Ok(()) => {
                        self.settings = self.draft.clone();
                        self.engine.send(Command::Configure(self.settings.engine_config()));
                        self.info("Settings saved. The download folder applies to new downloads.");
                    }
                    Err(e) => self.error(format!("{e:#}")),
                }
            }
            if ui.add_enabled(changed, Button::new("Undo changes")).clicked() {
                self.draft = self.settings.clone();
            }
            if changed {
                ui.weak("You have changes that are not saved yet");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    fn open(dir: &Path, port: u16, size: [f32; 2]) -> Harness<'static, App> {
        let settings = Settings { download_dir: dir.join("files"), port_forwarding: false, anilist: false, port, ..Default::default() };
        settings.save(&dir.join("settings.json")).unwrap();
        let dir = dir.to_owned();
        Harness::builder().with_size(size).with_theme(egui::Theme::Dark).allow_missing_glyphs().build_eframe(move |cc| {
            let mut app = App::new(&cc.egui_ctx, &dir).unwrap();
            app.tab = Tab::Settings;
            app
        })
    }

    #[test]
    fn every_setting_can_be_found() {
        let tmp = tempfile::tempdir().unwrap();
        let mut h = open(tmp.path(), 26912, [1280.0, 1000.0]);
        for (text, label) in [
            ("sign in", "Sync your list"),
            ("dracula", "Dracula"),
            ("RESOLUTION", "Resolution"),
            ("english sub", "Only English subtitles"),
            ("folder", "Download folder"),
            ("speed", "Upload limit"),
            ("at once", "Downloads at once"),
            ("ratio", "Seeding"),
            ("port", "Incoming port"),
            ("old streams", "Old streams"),
            ("mpv", "Video player"),
            ("discord", "Discord"),
            ("posters", "Names and posters"),
            ("skip", "Skip button"),
            ("version", "Look for new versions by itself"),
        ] {
            h.state_mut().options.search = text.into();
            h.run_steps(2);
            assert!(h.query_by_label(label).is_some(), "{text} should lead to {label}");
        }
        h.state_mut().options.search = "anilist".into();
        h.run_steps(2);
        assert!(h.query_by_label("Sync your list").is_some() && h.query_by_label("Discord").is_some(), "from two categories");
        h.state_mut().options.search = "nonsense".into();
        h.run_steps(2);
        h.get_by_label("No setting found for \u{201c}nonsense\u{201d}.");
    }

    #[test]
    fn changes_outlast_the_category() {
        let tmp = tempfile::tempdir().unwrap();
        let mut h = open(tmp.path(), 26913, [1280.0, 720.0]);
        h.run_steps(2);
        h.get_by_label("Sync your list");
        h.get_by_label("Searching").click();
        h.run_steps(2);
        assert!(h.query_by_label("Sync your list").is_none(), "one category at a time");
        let at = h.get_by_label("Only English subtitles").rect();
        h.run_steps(10);
        assert_eq!(h.get_by_label("Only English subtitles").rect(), at, "in its place at once");
        h.get_by_label("Only English subtitles").click();
        h.run_steps(2);

        // By keyboard, and typing searches at once.
        h.key_press_modifiers(Modifiers::COMMAND, Key::F);
        h.run_steps(2);
        h.event(egui::Event::Text("router".into()));
        h.run_steps(2);
        h.get_by_label("Incoming port");
        h.key_press(Key::Escape);
        h.run_steps(2);
        assert!(h.state().options.search.is_empty());
        h.get_by_label("Updates").click();
        h.run_steps(2);
        h.get_by_label("You have changes that are not saved yet");
        h.get_by_label("Save").click();
        h.run_steps(2);
        assert!(!Settings::load(&tmp.path().join("settings.json")).0.english_subs);
    }

    /// Saves pictures to `target/screenshots`.
    #[test]
    #[ignore = "needs a graphics driver"]
    fn settings_pictures() {
        let _turn = crate::app::tests::drawing();
        let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/screenshots");
        std::fs::create_dir_all(&out).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let mut h = open(tmp.path(), 26914, [1280.0, 720.0]);
        for (name, size) in [("", window::MIN_SIZE), ("-wide", vec2(1280.0, 720.0))] {
            h.set_size(size);
            for category in Category::ALL {
                h.state_mut().options.open(category);
                h.run_steps(45);
                h.render().unwrap().save(out.join(format!("60-{}{name}.png", category.name()))).unwrap();
            }
            h.state_mut().options.search = "anilist".into();
            h.run_steps(45);
            h.render().unwrap().save(out.join(format!("60-search{name}.png"))).unwrap();
        }
    }
}
