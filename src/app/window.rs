//! What the title bar would do. The window has none: the navigation bar takes its place.

use super::*;
use crate::theme::{WindowButton, window_button};
use eframe::egui::{CursorIcon, PointerButton, Rect, ResizeDirection, Vec2, ViewportCommand, pos2, vec2};

/// How close to the edge the window can be resized. Corners reach a little further.
const EDGE: f32 = 5.0;
const CORNER: f32 = 12.0;

/// The usual 16:9 ones, in pixels.
const RESOLUTIONS: [[u32; 2]; 6] = [[1280, 720], [1366, 768], [1600, 900], [1920, 1080], [2560, 1440], [3840, 2160]];
/// The least the pages need, in points.
pub const MIN_SIZE: Vec2 = Vec2::new(900.0, 520.0);

/// Where the window and its monitor are, in pixels.
#[derive(Clone, Copy)]
pub(super) struct Place {
    window: Rect,
    monitor: Rect,
}

impl Place {
    /// `None` in tests, which have no real window.
    pub(super) fn of(frame: &eframe::Frame) -> Option<Self> {
        let window = frame.winit_window()?;
        let monitor = window.current_monitor()?;
        let (at, size) = (window.outer_position().ok()?, window.outer_size());
        let (corner, whole) = (monitor.position(), monitor.size());
        let area = |x: i32, y: i32, w: u32, h: u32| Rect::from_min_size(pos2(x as f32, y as f32), vec2(w as f32, h as f32));
        Some(Self { window: area(at.x, at.y, size.width, size.height), monitor: area(corner.x, corner.y, whole.width, whole.height) })
    }

    /// Where to put a window of `size`: around the same middle, but not past the edges of the monitor.
    fn corner(&self, size: Vec2) -> egui::Pos2 {
        let last = (self.monitor.max - size).max(self.monitor.min);
        (self.window.center() - size / 2.0).clamp(self.monitor.min, last).round()
    }
}

fn pixels([width, height]: [u32; 2]) -> Vec2 {
    vec2(width as f32, height as f32)
}

fn fits(size: [u32; 2], monitor: Option<Rect>, scale: f32) -> bool {
    let size = pixels(size);
    monitor.is_none_or(|m| size.x <= m.width() && size.y <= m.height()) && size.x >= MIN_SIZE.x * scale && size.y >= MIN_SIZE.y * scale
}

/// `wanted`, or the next smaller one that this monitor has room for.
fn best(wanted: [u32; 2], monitor: Option<Rect>, scale: f32) -> Option<[u32; 2]> {
    RESOLUTIONS.into_iter().rev().find(|r| r[0] <= wanted[0] && fits(*r, monitor, scale))
}

impl App {
    /// Gives the window the size from the settings.
    pub(super) fn resize_window(&self, ctx: &egui::Context) {
        let scale = ctx.pixels_per_point();
        let Some(size) = best(self.settings.resolution, self.place.map(|p| p.monitor), scale).map(pixels) else { return };
        if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(false));
        }
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(size / scale));
        if let Some(place) = &self.place {
            let corner = place.corner(size);
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos2(corner.x / scale, corner.y / scale)));
        }
    }

    /// Applies at once and is saved by itself.
    pub(super) fn resolution_setting(&mut self, ui: &mut Ui) {
        let name = |[width, height]: [u32; 2]| format!("{width} × {height}");
        let label = theme::name(ui, "Resolution");
        let scale = ui.pixels_per_point();
        let now = (ui.ctx().content_rect().size() * scale).round();
        let now = [now.x as u32, now.y as u32];
        let mut chosen = None;
        ui.horizontal(|ui| {
            let menu = theme::soft(ui, egui::Id::unique("resolution menu"), |ui, _| {
                let menu = egui::ComboBox::from_id_salt("resolution").width(150.0).selected_text(name(now));
                menu.show_ui(ui, |ui| {
                    for size in RESOLUTIONS {
                        let mut picked = usize::from(size == now);
                        let fits = fits(size, self.place.map(|p| p.monitor), scale);
                        ui.add_enabled_ui(fits, |ui| {
                            // Unlike the one in use, any other counts as a change when clicked.
                            let before = picked;
                            theme::choice(ui, &mut picked, 1, &name(size));
                            if picked != before {
                                chosen = Some(size);
                            }
                        });
                    }
                })
                .response
            });
            menu.labelled_by(label.id);
            let saved = self.settings.resolution;
            ui.weak(if saved == now { "The app opens at this size".into() } else { format!("The app opens at {}", name(saved)) });
        });
        ui.end_row();
        if let Some(size) = chosen {
            self.settings.resolution = size;
            self.draft.resolution = size;
            if let Err(e) = self.settings.save(&self.settings_path) {
                self.error(format!("{e:#}"));
            }
            self.resize_window(ui.ctx());
        }
    }
}

fn maximized(ui: &Ui) -> bool {
    ui.input(|i| i.viewport().maximized.unwrap_or(false))
}

/// Lets you drag the window by `bar`. Double-clicking makes it fill the screen, or goes back.
pub(super) fn drag(ui: &mut Ui, bar: Rect) {
    let bar = ui.interact(bar, egui::Id::unique("title bar"), Sense::click_and_drag());
    if bar.double_clicked() {
        ui.send_viewport_cmd(ViewportCommand::Maximized(!maximized(ui)));
    } else if bar.drag_started_by(PointerButton::Primary) {
        ui.send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

/// For a layout from right to left.
pub(super) fn buttons(ui: &mut Ui) {
    if window_button(ui, WindowButton::Close).clicked() {
        ui.send_viewport_cmd(ViewportCommand::Close);
    }
    if window_button(ui, WindowButton::Minimize).clicked() {
        ui.send_viewport_cmd(ViewportCommand::Minimized(true));
    }
}

/// Lets you resize the window by its edges and corners.
pub(super) fn edges(ui: &mut Ui) {
    if maximized(ui) {
        return;
    }
    let all = ui.ctx().content_rect();
    let (l, r, t, b) = (all.left(), all.right(), all.top(), all.bottom());
    let area = |x0, y0, x1, y1| Rect::from_min_max(pos2(x0, y0), pos2(x1, y1));
    use ResizeDirection::*;
    for (direction, rect, cursor) in [
        (North, area(l, t, r, t + EDGE), CursorIcon::ResizeNorth),
        (South, area(l, b - EDGE, r, b), CursorIcon::ResizeSouth),
        (West, area(l, t, l + EDGE, b), CursorIcon::ResizeWest),
        (East, area(r - EDGE, t, r, b), CursorIcon::ResizeEast),
        // On top of the edges.
        (NorthWest, area(l, t, l + CORNER, t + EDGE), CursorIcon::ResizeNorthWest),
        (NorthEast, area(r - CORNER, t, r, t + EDGE), CursorIcon::ResizeNorthEast),
        (SouthWest, area(l, b - CORNER, l + CORNER, b), CursorIcon::ResizeSouthWest),
        (SouthEast, area(r - CORNER, b - CORNER, r, b), CursorIcon::ResizeSouthEast),
    ] {
        let edge = ui.interact(rect, egui::Id::unique(("edge", direction as u8)), Sense::drag()).on_hover_and_drag_cursor(cursor);
        if edge.drag_started_by(PointerButton::Primary) {
            ui.send_viewport_cmd(ViewportCommand::BeginResize(direction));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn picks_a_resolution_with_room() {
        let monitor = |x: f32, w: f32, h: f32| Some(Rect::from_min_size(pos2(x, 0.0), vec2(w, h)));
        assert_eq!(best([1920, 1080], monitor(0.0, 1920.0, 1080.0), 1.0), Some([1920, 1080]));
        assert_eq!(best([3840, 2160], monitor(0.0, 1920.0, 1200.0), 1.0), Some([1920, 1080]), "the monitor changed");
        assert_eq!(best([1700, 3], None, 1.0), Some([1600, 900]), "changed by hand in the file");
        assert_eq!(best([0, 0], None, 1.0), None);
        assert!(!fits([1280, 720], None, 1.5), "the pages need more at 150%");

        // On a second monitor left of the first.
        let place = Place { window: Rect::from_min_size(pos2(-600.0, 500.0), vec2(500.0, 500.0)), monitor: monitor(-1920.0, 1920.0, 1080.0).unwrap() };
        assert_eq!(place.corner(vec2(1280.0, 720.0)), pos2(-1280.0, 360.0));
        assert_eq!(place.corner(vec2(1920.0, 1080.0)), pos2(-1920.0, 0.0));
    }

    #[test]
    fn the_resolution_is_remembered() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("settings.json");
        let settings =
            Settings { download_dir: tmp.path().join("files"), port_forwarding: false, anilist: false, port: 26890, ..Default::default() };
        settings.save(&file).unwrap();
        let open = || Harness::builder().with_size([1280.0, 1000.0]).build_eframe(|cc| App::new(&cc.egui_ctx, tmp.path()).unwrap());
        let sizes = |h: &Harness<'_, App>| {
            let all = h.output().viewport_output.values().flat_map(|v| v.commands.clone());
            all.filter_map(|c| if let ViewportCommand::InnerSize(s) = c { Some(s) } else { None }).collect::<Vec<_>>()
        };
        let mut h = open();
        h.get_by_label("Settings").click();
        h.run_steps(3);
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Resolution").click();
        h.run_steps(10);
        h.get_by_label("1920 × 1080").click();
        let mut sent = Vec::new();
        for _ in 0..4 {
            h.step();
            sent.extend(sizes(&h));
        }
        assert_eq!(sent, [vec2(1920.0, 1080.0)]);
        assert_eq!(Settings::load(&file).0.resolution, [1920, 1080]);
        assert!(h.state().draft == h.state().settings, "nothing left to save");
        h.run_steps(10);
        h.get_by_label("The app opens at this size");

        // The end of the page is not stuck to the edge of the window.
        h.set_size(vec2(1280.0, 720.0));
        h.event(egui::Event::PointerMoved(pos2(640.0, 400.0)));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Wheel,
            delta: vec2(0.0, -5000.0),
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
        });
        h.run_steps(90);
        let end = h.get_by_label("Undo changes").rect().bottom();
        assert!((680.0..=692.0).contains(&end), "ends at {end} of 720");
        drop(h);
        assert_eq!(open().state().settings.resolution, [1920, 1080]);
    }

    #[test]
    fn the_top_bar_replaces_the_title_bar() {
        let tmp = tempfile::tempdir().unwrap();
        let settings =
            Settings { download_dir: tmp.path().join("files"), port_forwarding: false, anilist: false, port: 26887, ..Default::default() };
        settings.save(&tmp.path().join("settings.json")).unwrap();
        let mut h = Harness::builder()
            .with_size([1280.0, 800.0])
            .with_step_dt(1.0 / 60.0) // quick enough for a double click
            .build_eframe(|cc| App::new(&cc.egui_ctx, tmp.path()).unwrap());
        h.run_steps(3);
        type Commands = Vec<ViewportCommand>;
        fn sent(h: &mut Harness<'_, App>, steps: usize) -> Commands {
            let mut all = Vec::new();
            for _ in 0..steps {
                h.step();
                all.extend(h.output().viewport_output.values().flat_map(|v| v.commands.clone()));
            }
            all.retain(|c| !matches!(c, ViewportCommand::SetTheme(_)));
            all
        }
        let button = |h: &mut Harness<'_, App>, at, pressed| {
            h.event(egui::Event::PointerMoved(at));
            h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() });
        };
        let pull = |h: &mut Harness<'_, App>, from: egui::Pos2, by: egui::Vec2| {
            button(h, from, true);
            let mut all = sent(h, 1);
            h.event(egui::Event::PointerMoved(from + by));
            all.extend(sent(h, 2));
            button(h, from + by, false);
            all.extend(sent(h, 40)); // long enough not to count as a double click
            all
        };
        let right = egui::vec2(40.0, 0.0);
        let logo = h.get_by_label("Cookie").rect().center();
        for at in [logo, pos2(800.0, 30.0), pos2(1100.0, 30.0)] {
            assert_eq!(pull(&mut h, at, right), [ViewportCommand::StartDrag], "{at:?}");
        }
        assert_eq!(pull(&mut h, pos2(800.0, 300.0), right), [], "only the bar");
        for (at, direction) in [
            (pos2(1278.0, 400.0), ResizeDirection::East),
            (pos2(700.0, 2.0), ResizeDirection::North),
            (pos2(1276.0, 796.0), ResizeDirection::SouthEast),
            (pos2(1278.0, 2.0), ResizeDirection::NorthEast),
        ] {
            assert_eq!(pull(&mut h, at, right * -1.0), [ViewportCommand::BeginResize(direction)]);
        }

        for pressed in [true, false, true, false] {
            button(&mut h, pos2(800.0, 30.0), pressed);
        }
        assert_eq!(sent(&mut h, 4), [ViewportCommand::Maximized(true)]);
        h.get_by_label("Watch").click();
        assert_eq!(sent(&mut h, 4), []);
        assert!(h.state().tab == Tab::Watch, "the links still work");
        h.get_by_label("Minimize").click();
        assert_eq!(sent(&mut h, 4), [ViewportCommand::Minimized(true)]);
        h.get_by_label("Close window").click();
        assert_eq!(sent(&mut h, 4), [ViewportCommand::Close]);
    }
}
