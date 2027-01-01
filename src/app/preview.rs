//! Records the moving pictures for the README, from the app itself.
//! `cargo test preview -- --ignored` makes them again in `target/preview`. It needs ffmpeg.
//! `docs/previews/player.py` records the player.

use std::io::Write;
use std::process::{Child, Command, Stdio};

use egui::{Event, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::{Harness, kittest::Queryable};

use super::*;

const SIZE: egui::Vec2 = vec2(1280.0, 800.0);

/// The app with a mouse, and a film of what it shows.
struct Film<'a> {
    h: Harness<'a, App>,
    ffmpeg: Child,
    to: PathBuf,
    mouse: Pos2,
    steps: usize,
}

impl<'a> Film<'a> {
    fn start(dir: &'a Path, port: u16, name: &str) -> Self {
        let settings = Settings { download_dir: dir.join("files"), port_forwarding: false, port, ..Default::default() };
        settings.save(&dir.join("settings.json")).unwrap();
        let h = Harness::builder()
            .with_size(SIZE)
            .with_theme(egui::Theme::Dark)
            .allow_missing_glyphs() // titles can be in any script
            .with_step_dt(1.0 / 60.0)
            .build_eframe(move |cc| App::new(&cc.egui_ctx, dir).unwrap());
        let to = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/preview").join(name);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        let ffmpeg = Command::new("ffmpeg")
            .args(["-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", "1280x800", "-r", "20", "-i", "-"])
            .args(["-c:v", "libx264rgb", "-preset", "ultrafast", "-crf", "0"])
            .arg(to.with_extension("mkv"))
            .stdin(Stdio::piped())
            .spawn()
            .expect("ffmpeg is needed");
        Self { h, ffmpeg, to, mouse: pos2(760.0, 420.0), steps: 0 }
    }

    /// Films this many steps, of which 60 are a second.
    fn film(&mut self, steps: usize) {
        for _ in 0..steps {
            self.h.step();
            self.steps += 1;
            if self.steps.is_multiple_of(3) {
                let picture = self.h.render().unwrap();
                self.ffmpeg.stdin.as_mut().unwrap().write_all(picture.as_raw()).unwrap();
            }
        }
    }

    /// Waits for the internet, which is left out of the film.
    fn wait(&mut self, what: &str, done: impl Fn(&App) -> bool) {
        for _ in 0..600 {
            self.h.step();
            if done(self.h.state()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("timed out: {what}");
    }

    /// Waits for the internet until this is on screen, or no longer.
    fn wait_label(&mut self, label: &str, there: bool) {
        for _ in 0..300 {
            self.h.step();
            if self.h.query_all_by_label(label).next().is_some() == there {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("timed out: {label}");
    }

    fn covers(&mut self) {
        self.h.run_steps(3); // so that they have been asked for
        self.wait("covers", |a| !a.art.is_empty() && a.art.values().all(|p| !matches!(p, Picture::Loading)));
        self.h.run_steps(60);
    }

    fn glide(&mut self, to: Pos2) {
        let from = self.mouse;
        let steps = (from.distance(to) / 13.0).clamp(20.0, 54.0) as usize;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            self.mouse = from.lerp(to, t * t * (3.0 - 2.0 * t));
            self.h.event(Event::PointerMoved(self.mouse));
            self.film(1);
        }
    }

    fn over(&mut self, label: &str) {
        let to = self.h.get_all_by_label(label).next().unwrap().rect().center();
        self.glide(to);
    }

    fn click(&mut self, label: &str) {
        self.over(label);
        self.press();
    }

    fn press(&mut self) {
        self.film(9);
        for pressed in [true, false] {
            self.h.event(Event::PointerButton { pos: self.mouse, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            self.film(3);
        }
    }

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.h.event(Event::Text(c.into()));
            self.film(6);
        }
    }

    fn scroll(&mut self, by: f32) {
        self.h.event(Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Unknown,
            delta: vec2(0.0, -by),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
        });
    }

    fn end(mut self) {
        drop(self.ffmpeg.stdin.take());
        assert!(self.ffmpeg.wait().unwrap().success());
        let filter = "scale=1000:-1:flags=lanczos,split[a][b];[a]palettegen=stats_mode=full[p];\
            [b][p]paletteuse=dither=bayer:bayer_scale=4:diff_mode=rectangle";
        let made = Command::new("ffmpeg")
            .args(["-y", "-v", "error", "-i"])
            .arg(self.to.with_extension("mkv"))
            .args(["-filter_complex", filter])
            .arg(self.to.with_extension("gif"))
            .status();
        assert!(made.unwrap().success());
    }
}

#[test]
#[ignore = "needs the network, a graphics driver and ffmpeg"]
fn preview_find() {
    let _turn = tests::drawing();
    let tmp = tempfile::tempdir().unwrap();
    let mut f = Film::start(tmp.path(), 26901, "find");
    f.covers();
    f.film(45);
    // Along a few covers, then follow one.
    for x in [536.0, 744.0] {
        f.glide(pos2(x, 380.0));
        f.film(18);
    }
    let follow = f.h.get_all_by_label("Follow").nth(2).unwrap().rect().center();
    f.glide(follow);
    f.press();
    f.wait_label("Looking at what is on Nyaa now", false);
    f.film(130);
    f.click("Cancel");
    f.film(15);
    f.click("Search anime");
    f.type_text("frieren");
    f.film(10);
    f.h.key_press(Key::Enter);
    f.wait_label("Frieren: Beyond Journey’s End", true);
    f.covers();
    f.film(20);
    f.over("Frieren: Beyond Journey’s End");
    f.film(25);
    f.click("Frieren: Beyond Journey’s End");
    f.wait("releases", |a| a.tab == Tab::Search && a.results.as_ref().is_some_and(|r| !r.releases.is_empty()));
    f.film(30);
    f.over("Download");
    f.film(130);
    f.end();
}

#[test]
#[ignore = "needs the network, a graphics driver and ffmpeg"]
fn preview_watch() {
    let _turn = tests::drawing();
    let tmp = tempfile::tempdir().unwrap();
    let mut f = Film::start(tmp.path(), 26902, "watch");
    let folder = tmp.path().join("shows");
    std::fs::create_dir_all(&folder).unwrap();
    let mut videos = Vec::new();
    for (show, episodes) in [
        ("Sousou no Frieren", 6),
        ("Spy x Family", 4),
        ("Dandadan", 3),
        ("Bocchi the Rock!", 5),
        ("Vinland Saga", 8),
        ("Mob Psycho 100", 2),
    ] {
        for n in 1..=episodes {
            let path = folder.join(format!("[Group] {show} - {n:02} [1080p].mkv"));
            std::fs::write(&path, "x").unwrap();
            videos.push(Finished { path, group: show.into(), size: 734_003_200 + n * 21_000_000 });
        }
    }
    let app = f.h.state_mut();
    app.library.add(videos.clone());
    for i in [0, 1, 6, 10, 18, 19, 20] {
        app.library.set_watched(&videos[i].path, true);
    }
    app.library.set_progress(&videos[2].path, 754.0, 1440.0, false);
    app.library_changed();
    app.tab = Tab::Watch;
    f.wait("shows", |a| a.shelf.len() == 6 && !a.looking_up && a.art.iter().filter(|((_, k), _)| *k == Art::Cover).count() == 6);
    f.covers();
    f.film(40);
    f.over("Frieren: Beyond Journey’s End");
    f.film(20);
    // Its banner is fetched before the film goes on.
    f.click("Frieren: Beyond Journey’s End");
    f.wait("banner", |a| a.art.iter().any(|((_, k), p)| *k == Art::Banner && matches!(p, Picture::Ready(_))));
    f.film(90);
    f.glide(pos2(760.0, 700.0));
    f.scroll(330.0);
    f.film(60);
    f.over("Resume 12:34");
    f.film(45);
    f.click("← Library");
    f.film(30);
    // The real one has the name of the Windows user in it.
    f.h.state_mut().draft.download_dir = r"D:\Anime".into();
    f.click("Settings");
    f.film(25);
    f.click("Appearance");
    f.film(25);
    for theme in ["Tachibana Hinano", "Dracula"] {
        f.click(theme);
        f.film(50);
    }
    f.click("Watch");
    f.film(100);
    f.end();
}

#[test]
#[ignore = "needs a graphics driver and ffmpeg"]
fn preview_storage() {
    let _turn = tests::drawing();
    let tmp = tempfile::tempdir().unwrap();
    let mut f = Film::start(tmp.path(), 26903, "storage");
    // The real one has the name of the Windows user in it.
    f.h.state_mut().draft.download_dir = r"D:\Anime".into();
    f.h.state_mut().tab = Tab::Settings;
    f.h.state_mut().options.open(options::Category::Storage);
    f.wait("measured", App::is_measured);
    f.h.state_mut().example_usage();
    f.h.run_steps(60);
    f.film(30);
    f.glide(pos2(700.0, 500.0));
    // Down to the storage panel.
    while f.h.get_by_label("Drive C:").rect().top() > 170.0 {
        let before = f.h.get_by_label("Drive C:").rect().top();
        f.scroll(120.0);
        f.film(12);
        if (before - f.h.get_by_label("Drive C:").rect().top()).abs() < 0.5 {
            break;
        }
    }
    f.film(40);
    let row = f.h.get_by_label("Drive C:").rect();
    for x in [60.0, 420.0, 1000.0] {
        f.glide(pos2(x, row.bottom() + 16.0));
        f.film(40);
    }
    f.click("Delete watched downloads…");
    f.film(110);
    f.click("Cancel");
    f.film(20);
    f.end();
}
