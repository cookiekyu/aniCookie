//! The look of the app: AniList's colours, spacing and cover cards.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::emath::TSTransform;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin, Pos2, Rect, Response,
    RichText, Sense, Stroke, StrokeKind, TextStyle, Theme, Ui, Vec2, Visuals, pos2, vec2,
};

use crate::palettes::{self, Colors, PALETTES, Palette};

/// Where the chosen theme's colours are kept. Nothing is there for a theme that follows Windows.
fn chosen() -> egui::Id {
    egui::Id::unique("palette")
}

pub fn colors(ui: &Ui) -> &'static Colors {
    let default = &PALETTES[0];
    let by_windows = if ui.visuals().dark_mode { default.colors } else { default.light.unwrap_or(default.colors) };
    ui.data(|d| d.get_temp(chosen())).unwrap_or(by_windows)
}

/// Switches to a theme from `PALETTES`, from the next frame on.
pub fn choose(ctx: &egui::Context, id: &str) {
    let p = palettes::find(id);
    if let Some(light) = p.light {
        ctx.data_mut(|d| d.remove::<&'static Colors>(chosen()));
        ctx.set_visuals_of(Theme::Dark, visuals(Theme::Dark, p.colors));
        ctx.set_visuals_of(Theme::Light, visuals(Theme::Light, light));
        ctx.set_theme(egui::ThemePreference::System);
    } else {
        let theme = if is_dark(p.colors) { Theme::Dark } else { Theme::Light };
        ctx.data_mut(|d| d.insert_temp(chosen(), p.colors));
        ctx.set_visuals_of(theme, visuals(theme, p.colors));
        ctx.set_theme(theme); // the window's title bar follows this
    }
}

fn is_dark(c: &Colors) -> bool {
    c.background.intensity() < 0.5
}

fn bold_family() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, bold_family()))
}

/// Points the page moves per notch of the mouse wheel: 10% more than egui's own 40.
const NOTCH: f32 = 44.0;

/// Call once at the start.
pub fn apply(ctx: &egui::Context, id: &str) {
    ctx.options_mut(|o| o.input_options.line_scroll_speed = NOTCH);
    ctx.set_fonts(fonts());
    choose(ctx, id);
    ctx.all_styles_mut(|s| {
        s.text_styles.insert(TextStyle::Body, FontId::proportional(14.0));
        s.text_styles.insert(TextStyle::Small, FontId::proportional(12.0));
        s.text_styles.insert(TextStyle::Button, FontId::new(13.0, bold_family()));
        s.text_styles.insert(TextStyle::Heading, FontId::new(20.0, bold_family()));
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.interact_size.y = 32.0;
    });
}

/// Bright words, hints a step below them, and outlines around panels, buttons and fields.
fn visuals(theme: Theme, c: &Colors) -> Visuals {
    let line = |strength| Stroke::new(1.0, c.raised.lerp_to_gamma(c.text, strength));
    let mut v = theme.default_visuals();
    v.panel_fill = c.background;
    v.window_fill = c.panel;
    v.window_stroke = line(0.12);
    v.window_corner_radius = CornerRadius::same(6);
    v.extreme_bg_color = c.panel;
    v.faint_bg_color = c.background.lerp_to_gamma(c.panel, 0.5);
    v.hyperlink_color = c.link;
    v.error_fg_color = c.bad;
    v.weak_text_color = Some(c.text);
    v.disabled_alpha = 0.7;
    v.selection.bg_fill = c.accent;
    v.selection.stroke = Stroke::new(1.0, c.on_accent);
    let w = &mut v.widgets;
    for (state, fill, text) in [
        (&mut w.noninteractive, c.panel, c.strong),
        (&mut w.inactive, clear_fill(c), c.strong),
        (&mut w.hovered, c.raised.lerp_to_gamma(c.link, 0.18), c.strong),
        (&mut w.active, c.raised.lerp_to_gamma(c.link, 0.3), c.strong),
        (&mut w.open, c.raised, c.strong),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.fg_stroke = Stroke::new(1.0, text);
        state.bg_stroke = Stroke::NONE;
        state.corner_radius = CornerRadius::same(5);
        state.expansion = 0.0;
    }
    w.inactive.bg_fill = c.raised.lerp_to_gamma(c.text, 0.4); // checkboxes
    w.inactive.bg_stroke = line(0.35);
    w.open.bg_stroke = line(0.35);
    w.noninteractive.bg_stroke = line(0.12);
    w.hovered.bg_stroke = Stroke::new(1.0, c.link);
    w.active.bg_stroke = Stroke::new(1.0, c.link);
    v
}

/// Segoe UI from Windows, then its fonts for Japanese, Chinese, Korean, Hindi, Thai and symbols, which many titles need.
fn fonts() -> FontDefinitions {
    let folder = PathBuf::from(std::env::var_os("WINDIR").unwrap_or("C:\\Windows".into())).join("Fonts");
    let mut fonts = FontDefinitions::default();
    let mut add = |file: &str| {
        let data = std::fs::read(folder.join(file)).ok()?;
        fonts.font_data.insert(file.into(), Arc::new(FontData::from_owned(data)));
        Some(file.to_owned())
    };
    let (regular, semibold) = (add("segoeui.ttf"), add("seguisb.ttf"));
    let asian: Vec<String> = ["YuGothM.ttc", "msgothic.ttc", "msyh.ttc", "malgun.ttf", "Nirmala.ttc", "LeelawUI.ttf", "seguisym.ttf"].into_iter().filter_map(add).collect();
    let mut normal = fonts.families.remove(&FontFamily::Proportional).unwrap_or_default();
    normal.extend(asian.iter().cloned());
    let with = |first: Option<String>| first.into_iter().chain(normal.iter().cloned()).collect::<Vec<_>>();
    let (regular, semibold) = (with(regular), with(semibold));
    fonts.families.insert(FontFamily::Proportional, regular);
    fonts.families.insert(bold_family(), semibold);
    fonts.families.entry(FontFamily::Monospace).or_default().extend(asian);
    fonts
}

/// A raised block. Fields inside it are darker than it is, as they are lighter than the page elsewhere.
pub fn panel<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let id = ui.next_auto_id();
    rise(ui, id, 0.0, |ui| still_panel(ui, add))
}

fn still_panel<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let c = colors(ui);
    Frame::new()
        .fill(c.panel)
        .stroke(ui.visuals().window_stroke)
        .corner_radius(4)
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.visuals_mut().extreme_bg_color = c.background;
            ui.set_min_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// A centred column, so lines do not stretch across a wide window.
pub fn column<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let full = ui.available_width();
    let width = (full - 56.0).min(1240.0);
    let left = ui.max_rect().left() + (full - width) / 2.0;
    let rect = Rect::from_min_size(pos2(left, ui.cursor().top()), vec2(width, ui.available_height()));
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        ui.set_min_width(width);
        add(ui)
    })
    .inner
}

pub fn modal(ctx: &egui::Context, id: &str) -> egui::Modal {
    let frame = Frame::popup(&ctx.global_style()).inner_margin(Margin::same(20));
    egui::Modal::new(egui::Id::unique(id)).frame(frame)
}

pub fn section(ui: &mut Ui, title: &str) -> Response {
    ui.label(bold(title.to_uppercase(), 15.0).color(ui.visuals().text_color()))
}

/// The buttons.
pub fn clear_fill(c: &Colors) -> Color32 {
    c.raised.lerp_to_gamma(c.text, 0.05)
}

/// What a setting is called, in front of it.
pub fn name(ui: &mut Ui, text: &str) -> Response {
    ui.label(bold(text, 14.0))
}

/// One part of a `bar`.
pub struct Part {
    pub name: &'static str,
    pub value: u64,
    /// The value as text.
    pub text: String,
    pub color: Color32,
}

/// Three colours that stay apart for everyone, also with colour blindness, on the panels of every theme.
pub fn series(ui: &Ui) -> [Color32; 3] {
    let rgb = if ui.visuals().dark_mode { [[0x33, 0x8c, 0xed], [0xe7, 0x66, 0x24], [0x00, 0xa8, 0x88]] } else { [[0x25, 0x7d, 0xe0], [0xf4, 0x72, 0x30], [0x00, 0xb8, 0x94]] };
    rgb.map(|[r, g, b]| Color32::from_rgb(r, g, b))
}

/// Shares `width` by value. What is there at all stays wide enough to be seen.
fn widths(values: &[u64], width: f32) -> Vec<f32> {
    const LEAST: f32 = 5.0;
    let all = values.iter().sum::<u64>().max(1) as f32;
    let shares: Vec<f32> = values.iter().map(|v| if *v == 0 { 0.0 } else { (*v as f32 / all * width).max(LEAST) }).collect();
    // The widest gives up what the small ones got extra.
    let extra = shares.iter().sum::<f32>() - width;
    let widest = (0..shares.len()).max_by(|a, b| shares[*a].total_cmp(&shares[*b]));
    shares.iter().enumerate().map(|(i, w)| if Some(i) == widest && *w > 0.0 { w - extra } else { *w }).collect()
}

/// One bar divided into parts, with what each part is below it.
pub fn bar(ui: &mut Ui, id: &str, parts: &[Part]) {
    const GAP: f32 = 2.0;
    const HEIGHT: f32 = 14.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    let shown: Vec<&Part> = parts.iter().filter(|p| p.value > 0).collect();
    if shown.is_empty() {
        ui.painter().rect_filled(rect, 4, clear_fill(colors(ui)));
    }
    let values: Vec<u64> = shown.iter().map(|p| p.value).collect();
    let mut left = rect.left();
    for (part, width) in shown.iter().zip(widths(&values, rect.width() - GAP * values.len().saturating_sub(1) as f32)) {
        let block = Rect::from_min_size(pos2(left, rect.top()), vec2(width, HEIGHT));
        left += width + GAP;
        // Taller than what is drawn, so that it is easy to point at.
        let response = ui.interact(block.expand2(vec2(GAP / 2.0, 6.0)), ui.scope_id().with((id, part.name)), Sense::hover());
        let t = fade(ui.ctx(), response.id, response.hovered());
        ui.painter().rect_filled(block.expand2(vec2(0.0, 2.0 * t)), 4, part.color);
        let share = part.value as f64 / values.iter().sum::<u64>() as f64 * 100.0;
        let share = if share < 1.0 { "less than 1%".into() } else { format!("{share:.0}%") };
        response.on_hover_text(format!("{}: {}, {share}", part.name, part.text));
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for part in parts {
            let (dot, _) = ui.allocate_exact_size(vec2(10.0, 32.0), Sense::hover());
            ui.painter().rect_filled(Rect::from_center_size(dot.center(), vec2(10.0, 10.0)), 3, part.color);
            ui.weak(part.name);
            ui.label(bold(&part.text, 13.0));
            ui.add_space(18.0);
        }
    });
}

pub fn primary(text: impl Into<String>) -> Button<'static> {
    Button { primary: true, ..Button::new(text.into()) }
}

/// Seconds for hover colours to fade in or out.
const FADE: f32 = 0.14;
/// How quickly things spring to a new place, and how soon they stop swinging: at 1 they would not overshoot at all.
const SPEED: f32 = 24.0;
const DAMPING: f32 = 0.48;
/// Where the spring goes while the mouse button is down: smaller than at rest.
const PRESSED: f32 = -0.6;

/// Moves smoothly between 0 and 1 as `on` changes.
fn fade(ctx: &egui::Context, id: egui::Id, on: bool) -> f32 {
    egui::emath::easing::cubic_out(ctx.animate_bool_with_time(id, on, FADE))
}

#[derive(Clone, Copy)]
struct Spring {
    at: f32,
    speed: f32,
}

impl Spring {
    fn step(&mut self, target: f32, seconds: f32) {
        let steps = (seconds * 240.0).ceil().max(1.0);
        let dt = seconds / steps;
        for _ in 0..steps as usize {
            self.speed += (SPEED * SPEED * (target - self.at) - 2.0 * DAMPING * SPEED * self.speed) * dt;
            self.at += self.speed * dt;
        }
        if (self.at - target).abs() < 0.005 && self.speed.abs() < 0.1 {
            *self = Self { at: target, speed: 0.0 };
        }
    }
}

/// Moves to `target` with a small bounce, so it goes a little past it first.
fn spring(ctx: &egui::Context, id: egui::Id, target: f32) -> f32 {
    let (now, dt) = ctx.input(|i| (i.time, i.stable_dt.min(0.05)));
    let (mut spring, last) = ctx.data(|d| d.get_temp(id)).unwrap_or((Spring { at: target, speed: 0.0 }, now));
    if spring.at != target || spring.speed != 0.0 {
        if now > last {
            spring.step(target, dt);
        }
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(id, (spring, now)));
    spring.at
}

/// Where the spring of something clickable should go.
fn pull(response: &Response, lit: bool) -> f32 {
    if response.is_pointer_button_down_on() {
        PRESSED
    } else if lit {
        1.0
    } else {
        0.0
    }
}

/// How far a hover effect is.
#[derive(Clone, Copy)]
struct Motion {
    /// From 0 to 1, for colours.
    lit: f32,
    /// The same with a bounce, for size and place: it goes past 1, and below 0 when pressed.
    bounce: f32,
}

/// For things that only know whether the pointer is on them once they are drawn.
/// `draw` gets the current motion and returns where its spring should go.
fn hover<R>(ui: &mut Ui, id: egui::Id, draw: impl FnOnce(&mut Ui, Motion) -> (R, f32)) -> R {
    let seen = id.with("hovered");
    let before = ui.data(|d| d.get_temp::<f32>(seen)).unwrap_or(0.0);
    let motion = Motion { lit: fade(ui.ctx(), id.with("fade"), before != 0.0), bounce: spring(ui.ctx(), id.with("spring"), before) };
    let (result, now) = draw(ui, motion);
    if now != before {
        ui.data_mut(|d| d.insert_temp(seen, now));
        ui.ctx().request_repaint();
    }
    result
}

/// Moves or resizes what `draw` paints. The layout and the area to click stay as they are.
fn moved<R>(ui: &mut Ui, draw: impl FnOnce(&mut Ui) -> (R, TSTransform)) -> R {
    let layer = ui.layer_id();
    let next = |ui: &Ui| ui.ctx().graphics(|g| g.get(layer).map_or(0, |l| l.next_idx().0));
    let start = next(ui);
    let (result, by) = draw(ui);
    let end = next(ui);
    if by != TSTransform::IDENTITY {
        ui.ctx().graphics_mut(|g| {
            let list = g.entry(layer);
            for i in start..end {
                // The clip area stays, so nothing shows outside its page.
                list.mutate_shape(egui::layers::ShapeIdx(i), |s| s.transform_after_tessellation = by * s.transform_after_tessellation);
            }
        });
    }
    result
}

/// How far below its place something starts to rise, and for how many seconds it does.
const RISE: f32 = 56.0;
const RISE_TIME: f64 = 0.45;

/// Lets what `add` draws rise into its place and fade in, once it is scrolled into view from below.
pub fn rise<R>(ui: &mut Ui, id: egui::Id, delay: f64, add: impl FnOnce(&mut Ui) -> R) -> R {
    let id = id.with("rise");
    let now = ui.input(|i| i.time);
    let clip = ui.clip_rect();
    // When it came into view; it has not while it is below.
    let came = if ui.cursor().top() >= clip.bottom() {
        f64::INFINITY
    } else {
        match ui.data(|d| d.get_temp::<f64>(id)) {
            Some(f64::INFINITY) => now + delay,
            Some(came) => came,
            None => f64::NEG_INFINITY, // there when the page opened
        }
    };
    ui.data_mut(|d| d.insert_temp(id, came));
    let t = ((now - came) / RISE_TIME).clamp(0.0, 1.0) as f32;
    if t >= 1.0 || came == f64::INFINITY {
        return add(ui);
    }
    ui.ctx().request_repaint();
    let t = egui::emath::easing::cubic_out(t);
    let by = vec2(0.0, RISE * (1.0 - t));
    let opacity = ui.opacity();
    let layer = ui.layer_id();
    let next = |ui: &Ui| ui.ctx().graphics(|g| g.get(layer).map_or(0, |l| l.next_idx().0));
    let start = next(ui);
    ui.set_opacity(opacity * t);
    let result = add(ui);
    ui.set_opacity(opacity);
    let end = next(ui);
    ui.ctx().graphics_mut(|g| {
        let list = g.entry(layer);
        for i in start..end {
            list.mutate_shape(egui::layers::ShapeIdx(i), |s| {
                s.transform_after_tessellation = TSTransform::from_translation(by) * s.transform_after_tessellation;
                s.clip_rect = s.clip_rect.translate(by).intersect(clip); // or it would cut itself off
            });
        }
    });
    result
}

/// Resizes around the middle of `rect`.
fn scaled(rect: Rect, scale: f32) -> TSTransform {
    TSTransform::new(rect.center().to_vec2() * (1.0 - scale), scale)
}

/// Draws a standard control that lights up and grows with a bounce under the pointer, and shrinks when pressed.
pub fn soft(ui: &mut Ui, id: egui::Id, add: impl FnOnce(&mut Ui, f32) -> Response) -> Response {
    hover(ui, id, |ui, Motion { lit: t, bounce }| {
        let style = ui.style().clone();
        let w = &mut ui.visuals_mut().widgets;
        let (from, to) = (w.inactive, w.hovered);
        let mut now = to;
        now.bg_fill = from.bg_fill.lerp_to_gamma(to.bg_fill, t);
        now.weak_bg_fill = from.weak_bg_fill.lerp_to_gamma(to.weak_bg_fill, t);
        now.fg_stroke.color = from.fg_stroke.color.lerp_to_gamma(to.fg_stroke.color, t);
        let line = from.bg_stroke.color.lerp_to_gamma(to.bg_stroke.color, t);
        now.bg_stroke = if t > 0.0 || from.bg_stroke.width > 0.0 { Stroke::new(1.0, line) } else { Stroke::NONE };
        (w.inactive, w.hovered) = (now, now);
        let response = moved(ui, |ui| {
            let response = add(ui, t);
            // Wide controls grow by as many pixels as small ones.
            let most = (7.0 / response.rect.width().max(1.0)).min(0.07);
            let by = if bounce == 0.0 { TSTransform::IDENTITY } else { scaled(response.rect, 1.0 + most * bounce) };
            (response, by)
        });
        ui.set_style(style);
        let target = pull(&response, response.hovered());
        (response, target)
    })
}

/// Gives any of egui's own controls the same hover effect as the buttons.
pub struct Soft<W>(pub W);

impl<W: egui::Widget> egui::Widget for Soft<W> {
    fn ui(self, ui: &mut Ui) -> Response {
        let id = ui.next_auto_id();
        soft(ui, id, |ui, _| ui.add(self.0))
    }
}

/// One line of a drop-down menu.
pub fn choice(ui: &mut Ui, current: &mut usize, value: usize, text: &str) {
    if ui.add(Soft(egui::Button::selectable(*current == value, text))).clicked() {
        *current = value;
    }
}

/// egui's button with a soft hover effect.
pub struct Button<'a> {
    button: egui::Button<'a>,
    fill: Option<Color32>,
    /// In the accent colour.
    primary: bool,
}

impl<'a> Button<'a> {
    pub fn new(content: impl egui::IntoAtoms<'a>) -> Self {
        Self { button: egui::Button::new(content), fill: None, primary: false }
    }

    pub fn fill(mut self, color: Color32) -> Self {
        self.fill = Some(color);
        self
    }

    pub fn min_size(mut self, size: Vec2) -> Self {
        self.button = self.button.min_size(size);
        self
    }

    pub fn truncate(mut self) -> Self {
        self.button = self.button.truncate();
        self
    }

    pub fn frame(mut self, frame: bool) -> Self {
        self.button = self.button.frame(frame);
        self
    }
}

impl egui::Widget for Button<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let id = ui.next_auto_id();
        soft(ui, id, |ui, t| {
            let c = colors(ui);
            if self.primary {
                let w = &mut ui.visuals_mut().widgets;
                for state in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.noninteractive] {
                    state.fg_stroke.color = c.on_accent;
                }
            }
            let button = match self.fill.or(self.primary.then_some(c.accent)) {
                Some(color) => self.button.fill(color.lerp_to_gamma(c.link, 0.35 * t)),
                None => self.button,
            };
            ui.add(button)
        })
    }
}

pub fn button(ui: &mut Ui, text: &str) -> Response {
    ui.add(Button::new(text))
}

pub fn checkbox(ui: &mut Ui, checked: &mut bool, text: &str) -> Response {
    let id = ui.next_auto_id();
    soft(ui, id, |ui, _| ui.checkbox(checked, text))
}

/// Lights up a table row under the pointer. Call it first in the row's first cell, with the
/// width of the table; the table's own stripes must be off, because they would cover it.
pub fn table_row(ui: &mut Ui, x: egui::Rangef, index: usize) {
    let c = colors(ui);
    let gap = ui.spacing().item_spacing.y / 2.0;
    let rect = Rect::from_x_y_ranges(x.expand(8.0), ui.max_rect().y_range().expand(gap));
    let visible = Rect::from_x_y_ranges(rect.x_range(), ui.clip_rect().y_range()).intersect(rect);
    let on = ui.is_enabled() && ui.ctx().rect_contains_pointer(ui.layer_id(), visible);
    let id = ui.scope_id().with(("row", index));
    let t = fade(ui.ctx(), id, on);
    let bounce = spring(ui.ctx(), id.with("spring"), if on { 1.0 } else { 0.0 });
    let stripe = if index.is_multiple_of(2) { ui.visuals().faint_bg_color } else { Color32::TRANSPARENT };
    let painter = egui::Painter::new(ui.ctx().clone(), ui.layer_id(), visible);
    painter.rect_filled(rect, 4, stripe);
    painter.rect_filled(rect, 4, c.link.gamma_multiply(0.09 * t));
    edge(&painter, rect, c.link, t, bounce);
}

/// The coloured edge of the row under the pointer.
fn edge(painter: &egui::Painter, rect: Rect, color: Color32, lit: f32, bounce: f32) {
    if lit > 0.0 && bounce > 0.0 {
        let edge = Rect::from_center_size(rect.left_center() + vec2(1.5, 0.0), vec2(3.0, rect.height() * 0.75 * bounce));
        painter.rect_filled(edge, 1, color.gamma_multiply(lit));
    }
}

/// A block that lights up under the pointer, with a coloured edge. What is in it moves aside a little.
pub fn row<R>(ui: &mut Ui, margin: Margin, add: impl FnOnce(&mut Ui) -> R) -> R {
    let id = ui.next_auto_id();
    rise(ui, id, 0.0, |ui| still_row(ui, id, margin, add))
}

fn still_row<R>(ui: &mut Ui, id: egui::Id, margin: Margin, add: impl FnOnce(&mut Ui) -> R) -> R {
    let c = colors(ui);
    hover(ui, id, |ui, Motion { lit, bounce }| {
        let fill = c.panel.lerp_to_gamma(c.raised, 0.55 * lit);
        let shown = Frame::new().fill(fill).stroke(ui.visuals().window_stroke).corner_radius(4).inner_margin(margin).show(ui, |ui| {
            moved(ui, |ui| (add(ui), TSTransform::from_translation(vec2(5.0 * bounce, 0.0))))
        });
        let rect = shown.response.rect;
        edge(ui.painter(), rect, c.link, lit, bounce);
        (shown.inner, if ui.rect_contains_pointer(rect) { 1.0 } else { 0.0 })
    })
}

pub fn field(text: &mut String) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text).margin(Margin::symmetric(12, 7))
}

/// An entry of a list at the side of a page.
pub fn side_link(ui: &mut Ui, text: &str, active: bool) -> Response {
    let c = colors(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, text));
    let lit = fade(ui.ctx(), response.id.with("lit"), response.hovered() || response.has_focus());
    let open = fade(ui.ctx(), response.id.with("open"), active);
    ui.painter().rect_filled(rect, 4, c.raised.gamma_multiply(open.max(0.5 * lit)));
    edge(ui.painter(), rect, c.link, open, 1.0);
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::new(14.0, bold_family()), Color32::PLACEHOLDER);
    ui.painter().galley(rect.left_center() + vec2(14.0, -galley.size().y / 2.0), galley, c.text.lerp_to_gamma(c.strong, open.max(lit)));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn nav_link(ui: &mut Ui, text: &str, active: bool) -> Response {
    let c = colors(ui);
    let color = c.nav_text;
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::new(14.0, bold_family()), color);
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 28.0, ui.available_height()), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, text));
    let lit = fade(ui.ctx(), response.id.with("lit"), response.hovered() || response.has_focus());
    let line = fade(ui.ctx(), response.id.with("line"), active || response.has_focus());
    let color = color.lerp_to_gamma(c.nav_active, lit.max(line));
    let over = spring(ui.ctx(), response.id.with("over"), pull(&response, response.hovered() || response.has_focus()));
    let open = spring(ui.ctx(), response.id.with("open"), if active { 1.0 } else { 0.0 });
    moved(ui, |ui| {
        ui.painter().galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, color);
        let up = TSTransform::from_translation(vec2(0.0, -2.0 * over));
        ((), if over == 0.0 { up } else { up * scaled(rect, 1.0 + 0.05 * over) })
    });
    // Grows from the middle: part of the way when pointed at, fully for the open page.
    let width = (rect.width() - 28.0) * open.max(0.5 * over).max(0.0);
    if width > 0.0 {
        let line = Rect::from_center_size(rect.center_bottom() - vec2(0.0, 1.5), vec2(width, 3.0));
        ui.painter().rect_filled(line, 0, c.nav_line);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[derive(Clone, Copy, PartialEq)]
pub enum WindowButton {
    Minimize,
    Close,
}

/// As tall as the navigation bar, for its corner.
pub fn window_button(ui: &mut Ui, kind: WindowButton) -> Response {
    let c = colors(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(48.0, ui.available_height()), Sense::click());
    let (name, fill, over) = match kind {
        WindowButton::Minimize => ("Minimize", c.nav.lerp_to_gamma(c.nav_text, 0.2), c.nav_active),
        WindowButton::Close => ("Close window", Color32::from_rgb(196, 43, 28), Color32::WHITE),
    };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let lit = response.hovered() || response.has_focus();
    let t = fade(ui.ctx(), response.id.with("lit"), lit);
    let bounce = spring(ui.ctx(), response.id.with("spring"), pull(&response, lit));
    ui.painter().rect_filled(rect, 0, fill.gamma_multiply(t));
    let line = Stroke::new(1.3, c.nav_text.lerp_to_gamma(over, t));
    let r = 5.0 * (1.0 + 0.2 * bounce);
    let line_to = |a: Vec2, b: Vec2| _ = ui.painter().line_segment([rect.center() + a * r, rect.center() + b * r], line);
    match kind {
        WindowButton::Minimize => line_to(vec2(-1.0, 0.0), vec2(1.0, 0.0)),
        WindowButton::Close => {
            line_to(vec2(-1.0, -1.0), vec2(1.0, 1.0));
            line_to(vec2(-1.0, 1.0), vec2(1.0, -1.0));
        }
    }
    response
}

/// Paints a picture so that it fills `rect`, cutting off what does not fit.
pub fn cover_fit(painter: &egui::Painter, texture: &egui::TextureHandle, rect: Rect, radius: u8) {
    cover_zoom(painter, texture, rect, radius, 1.0);
}

fn cover_zoom(painter: &egui::Painter, texture: &egui::TextureHandle, rect: Rect, radius: u8, zoom: f32) {
    let size = texture.resolution_vec2();
    let scale = (rect.width() / size.x).max(rect.height() / size.y);
    let shown = rect.size() / (size * scale * zoom);
    let uv = Rect::from_center_size(pos2(0.5, 0.5), shown);
    painter.add(
        egui::epaint::RectShape::filled(rect, radius, Color32::WHITE).with_texture(texture.id(), uv),
    );
}

/// Darkens the lower part of a banner.
pub fn shade(painter: &egui::Painter, rect: Rect) {
    let mut mesh = egui::Mesh::default();
    let dark = Color32::from_black_alpha(130);
    for (at, color) in [
        (pos2(rect.left(), rect.center().y), Color32::TRANSPARENT),
        (pos2(rect.right(), rect.center().y), Color32::TRANSPARENT),
        (rect.right_bottom(), dark),
        (rect.left_bottom(), dark),
    ] {
        mesh.colored_vertex(at, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

/// AniList's own colour for a cover, such as `#e4a15d`.
pub fn parse_color(hex: &str) -> Option<Color32> {
    Color32::from_hex(hex).ok()
}

pub struct Card<'a> {
    pub title: &'a str,
    pub note: &'a str,
    pub cover: Option<&'a egui::TextureHandle>,
    pub color: Option<Color32>,
    /// How far you are, from 0 to 1.
    pub progress: f32,
    pub badge: Option<String>,
    pub play: &'a str,
    /// What a click does, shown on the cover under the pointer.
    pub hint: &'a str,
}

#[derive(Default)]
pub struct CardClicks {
    pub open: bool,
    pub play: bool,
}

pub const GAP: f32 = 26.0;

/// How many cards fit next to each other, and how wide each one is.
pub fn grid(width: f32) -> (usize, f32) {
    let count = (((width + GAP) / (160.0 + GAP)) as usize).max(2);
    (count, ((width - GAP * (count - 1) as f32) / count as f32).min(200.0))
}

impl Card<'_> {
    pub fn show(self, ui: &mut Ui, width: f32) -> CardClicks {
        let c = colors(ui);
        let height = (width * 1.42).round();
        let (rect, response) = ui.allocate_exact_size(vec2(width, height + 66.0), Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, self.title));
        let cover = Rect::from_min_size(rect.min, vec2(width, height));
        let lit = response.contains_pointer() || response.has_focus();
        let t = fade(ui.ctx(), response.id.with("lit"), lit);
        let bounce = spring(ui.ctx(), response.id.with("spring"), pull(&response, lit));
        let by = TSTransform::from_translation(vec2(0.0, -4.0 * bounce)) * scaled(cover, 1.0 + 0.035 * bounce);
        let by = if bounce == 0.0 { TSTransform::IDENTITY } else { by };
        let painter = ui.painter_at(rect.expand(14.0));

        moved(ui, |ui| {
        if let Some(texture) = self.cover {
            cover_zoom(&painter, texture, cover, 4, 1.0 + 0.06 * t);
            painter.rect_filled(cover, 4, Color32::from_black_alpha((70.0 * t) as u8));
        } else {
            painter.rect_filled(cover, 4, self.color.map_or(c.panel, |x| c.panel.lerp_to_gamma(x, 0.35)));
            painter.rect_stroke(cover, 4, ui.visuals().window_stroke, StrokeKind::Inside);
            wrapped(&painter, self.title, 16.0, c.strong, cover.shrink(14.0), 6);
        }
        if self.progress > 0.0 {
            let bar = Rect::from_min_max(pos2(cover.left(), cover.bottom() - 5.0), cover.max);
            painter.rect_filled(bar, 0, Color32::from_black_alpha(170));
            painter.rect_filled(bar.with_max_x(bar.left() + bar.width() * self.progress.min(1.0)), 0, c.link);
        }
        if let Some(badge) = self.badge {
            let galley = painter.layout_no_wrap(badge, FontId::new(12.0, bold_family()), Color32::WHITE);
            let size = galley.size() + vec2(14.0, 6.0);
            let tag = Rect::from_min_size(pos2(cover.right() - size.x - 8.0, cover.top() + 8.0), size);
            painter.rect_filled(tag, 4, Color32::from_black_alpha(190));
            painter.galley(tag.center() - galley.size() / 2.0, galley, Color32::WHITE);
        }
        if response.has_focus() {
            painter.rect_stroke(cover, 4, Stroke::new(2.0, c.link), StrokeKind::Outside);
        }
        ((), by)
        });

        let title = c.strong.lerp_to_gamma(c.link, t);
        let below = Rect::from_min_max(pos2(rect.left(), cover.bottom() + 8.0), rect.max);
        let used = wrapped(&painter, self.title, 14.0, title, below, 2);
        let font = FontId::proportional(12.0);
        let note = painter.layout(self.note.to_owned(), font, c.text, width);
        painter.with_clip_rect(below).galley(below.min + vec2(0.0, used + 2.0), note, c.text);

        if !self.hint.is_empty() && t > 0.0 {
            moved(ui, |_| {
                let galley = painter.layout_no_wrap(self.hint.to_owned(), FontId::new(14.0, bold_family()), c.on_accent);
                let pill = Rect::from_center_size(cover.center(), galley.size() + vec2(28.0, 16.0));
                painter.rect_filled(pill, 5, c.accent.gamma_multiply(t));
                painter.galley_with_override_text_color(pill.center() - galley.size() / 2.0, galley, c.on_accent.gamma_multiply(t));
                ((), by * scaled(pill, 0.7 + 0.3 * bounce.max(0.0)))
            });
        }

        let mut clicks = CardClicks::default();
        if !self.play.is_empty() && (lit || t > 0.0) {
            let center = cover.right_bottom() - vec2(28.0, 32.0);
            let (mut over, mut pop) = (0.0, 0.0);
            if lit {
                let button = ui.interact(Rect::from_center_size(center, Vec2::splat(40.0)), response.id.with("play"), Sense::click());
                button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, self.play));
                over = fade(ui.ctx(), button.id.with("over"), button.hovered());
                pop = spring(ui.ctx(), button.id.with("spring"), pull(&button, button.hovered()));
                clicks.play = button.on_hover_text(self.play).clicked();
            }
            let size = 0.5 + 0.5 * bounce.max(0.0) + 0.15 * pop;
            let center = by * center;
            painter.circle_filled(center, 20.0 * size, c.accent.lerp_to_gamma(c.link, over).gamma_multiply(t));
            triangle(&painter, center, size, c.on_accent.gamma_multiply(t));
        }
        clicks.open = response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !clicks.play;
        clicks
    }
}

/// Small pictures of every theme. Returns the one you press.
pub fn picker(ui: &mut Ui, current: &str) -> Option<&'static Palette> {
    const SPACE: f32 = 16.0;
    let per_row = (((ui.available_width() + SPACE) / (180.0 + SPACE)) as usize).max(2);
    let width = ((ui.available_width() + SPACE) / per_row as f32 - SPACE).floor();
    let current = palettes::find(current).id;
    let mut pressed = None;
    ui.spacing_mut().item_spacing = vec2(SPACE, 14.0);
    for row in PALETTES.chunks(per_row) {
        ui.horizontal(|ui| {
            for p in row {
                if sample(ui, p, width, p.id == current).clicked() {
                    pressed = Some(p);
                }
            }
        });
    }
    pressed
}

fn sample(ui: &mut Ui, p: &Palette, width: f32, active: bool) -> Response {
    let c = colors(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 118.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, p.name));
    let lit = response.hovered() || response.has_focus();
    let t = fade(ui.ctx(), response.id.with("lit"), lit);
    let bounce = spring(ui.ctx(), response.id.with("spring"), pull(&response, lit));
    let window = rect.with_max_y(rect.bottom() - 26.0);
    moved(ui, |ui| {
        small_window(ui.painter(), window, p.colors);
        if let Some(light) = p.light {
            small_window(&ui.painter().with_clip_rect(window.with_min_x(window.center().x).intersect(ui.clip_rect())), window, light);
        }
        let line = if active { Stroke::new(2.0, c.accent) } else { Stroke::new(1.0, c.raised.lerp_to_gamma(c.link, t)) };
        ui.painter().rect_stroke(window, 5, line, StrokeKind::Outside);
        ((), if bounce == 0.0 { TSTransform::IDENTITY } else { scaled(window, 1.0 + 0.035 * bounce) })
    });
    let color = if active { c.strong } else { c.text.lerp_to_gamma(c.strong, t) };
    wrapped(ui.painter(), p.name, 13.0, color, rect.with_min_y(window.bottom() + 7.0), 1);
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if p.light.is_some() { response.on_hover_text("Dark or light, as in Windows") } else { response }
}

/// The app in a theme's colours, much simplified.
fn small_window(painter: &egui::Painter, rect: Rect, c: &Colors) {
    let part = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(rect.min + vec2(x, y), vec2(w, h));
    let width = rect.width();
    painter.rect_filled(rect, 5, c.background);
    painter.rect_filled(part(0.0, 0.0, width, 16.0), CornerRadius { nw: 5, ne: 5, sw: 0, se: 0 }, c.nav);
    // Everything is there twice, because one theme shows half of its dark and half of its light side.
    for x in [0.0, width / 2.0] {
        painter.rect_filled(part(x + 10.0, 6.0, 18.0, 4.0), 2, c.nav_active);
        painter.rect_filled(part(x + 34.0, 6.0, 18.0, 4.0), 2, c.nav_text);
        painter.rect_filled(part(x + 10.0, 14.0, 18.0, 2.0), 0, c.nav_line);
        painter.rect_filled(part(x + 10.0, 26.0, width / 2.0 - 18.0, 56.0), 3, c.panel);
        painter.rect_filled(part(x + 17.0, 34.0, 44.0, 4.0), 2, c.strong);
        painter.rect_filled(part(x + 17.0, 43.0, 32.0, 4.0), 2, c.weak);
        painter.rect_filled(part(x + 17.0, 52.0, 24.0, 4.0), 2, c.link);
        painter.rect_filled(part(x + 17.0, 64.0, 28.0, 11.0), 3, c.accent);
        painter.rect_filled(part(x + 49.0, 64.0, 18.0, 11.0), 3, c.raised);
    }
}

fn triangle(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let points = [vec2(-5.0, -8.0), vec2(9.0, 0.0), vec2(-5.0, 8.0)].map(|p| center + p * size).to_vec();
    painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
}

/// Paints bold text over at most `rows` lines and returns its height.
fn wrapped(painter: &egui::Painter, text: &str, size: f32, color: Color32, rect: Rect, rows: usize) -> f32 {
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), FontId::new(size, bold_family()), color, rect.width());
    job.wrap.max_rows = rows;
    let galley = painter.layout_job(job);
    let height = galley.size().y;
    painter.galley(Align2::LEFT_TOP.anchor_size(rect.min, galley.size()).min, galley, color);
    height
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_parts_of_a_bar_stay_visible() {
        let w = widths(&[1, 0, 600_000, 300_000], 900.0);
        assert_eq!((w[0], w[1]), (5.0, 0.0));
        assert!((w.iter().sum::<f32>() - 900.0).abs() < 0.1 && w[2] > w[3] && w[3] > 290.0, "{w:?}");
        assert_eq!(widths(&[7], 300.0), [300.0]);
        assert!(widths(&[], 300.0).is_empty());
    }

    #[test]
    fn what_is_scrolled_into_view_rises() {
        let mut h = egui_kittest::Harness::builder().with_size([400.0, 400.0]).with_step_dt(1.0 / 60.0).build_ui_state(
            |ui, (offset, moving): &mut (f32, bool)| {
                let area = egui::ScrollArea::vertical().auto_shrink(false).vertical_scroll_offset(*offset);
                area.show(ui, |ui| {
                    ui.add_space(500.0);
                    let id = ui.next_auto_id();
                    rise(ui, id, 0.0, |ui| {
                        *moving = ui.opacity() < 1.0;
                        ui.label("Row");
                    });
                    ui.add_space(1000.0);
                });
            },
            (0.0, false),
        );
        h.run_steps(3);
        assert!(!h.state().1, "still below");
        h.state_mut().0 = 200.0;
        h.step();
        assert!(h.state().1, "from the first frame, or it would flash");
        h.run_steps(40);
        assert!(!h.state().1, "in its place");
        h.state_mut().0 = 600.0;
        h.run_steps(3);
        h.state_mut().0 = 300.0;
        h.run_steps(2);
        assert!(!h.state().1, "not when scrolling up");
    }

    #[test]
    fn a_notch_of_the_wheel_moves_ten_percent_further() {
        let mut h = egui_kittest::Harness::builder().with_size([400.0, 400.0]).build_ui_state(
            |ui, at: &mut f32| {
                apply(ui.ctx(), "auto");
                let area = egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| ui.allocate_space(vec2(100.0, 5000.0)));
                *at = area.state.clamped_offset().y;
            },
            0.0,
        );
        h.run_steps(2);
        for (notches, place) in [(-3.0, 132.0), (1.0, 88.0)] {
            h.event(egui::Event::PointerMoved(pos2(200.0, 200.0)));
            h.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                source: egui::MouseWheelSource::Unknown,
                delta: vec2(0.0, notches),
                phase: egui::TouchPhase::Move,
                modifiers: Default::default(),
            });
            h.run_steps(60);
            assert!((*h.state() - place).abs() < 1.0, "{} instead of {place}", h.state());
        }
    }

    #[test]
    fn springs_go_a_little_too_far_and_settle() {
        let mut spring = Spring { at: 0.0, speed: 0.0 };
        let mut path = Vec::new();
        while (spring.at, spring.speed) != (1.0, 0.0) {
            spring.step(1.0, 1.0 / 60.0);
            path.push(spring.at);
            assert!(path.len() < 40, "still moving after {} frames", path.len());
        }
        let most = path.iter().copied().fold(0.0, f32::max);
        assert!((1.08..1.25).contains(&most), "went to {most}");

        // Slow frames must not make it swing wildly.
        let mut slow = Spring { at: 0.0, speed: 0.0 };
        for _ in 0..40 {
            slow.step(1.0, 0.05);
            assert!((0.0..1.25).contains(&slow.at));
        }
        assert_eq!(slow.at, 1.0);
    }
}
