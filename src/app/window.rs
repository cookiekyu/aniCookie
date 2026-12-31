//! What the title bar would do. The window has none: the navigation bar takes its place.

use super::*;
use crate::theme::{WindowButton, window_button};
use eframe::egui::{CursorIcon, PointerButton, Rect, ResizeDirection, ViewportCommand, pos2};

/// How close to the edge the window can be resized. Corners reach a little further.
const EDGE: f32 = 5.0;
const CORNER: f32 = 12.0;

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
