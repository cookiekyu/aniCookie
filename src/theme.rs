//! The look of the app: AniList's colours, spacing and cover cards.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin, Pos2, Rect, Response,
    RichText, Sense, Stroke, StrokeKind, TextStyle, Theme, Ui, Vec2, Visuals, pos2, vec2,
};

pub struct Colors {
    pub background: Color32,
    pub panel: Color32,
    pub raised: Color32,
    pub nav: Color32,
    pub text: Color32,
    pub strong: Color32,
    pub weak: Color32,
    pub link: Color32,
    /// Behind white text.
    pub accent: Color32,
    pub good: Color32,
    pub bad: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

const DARK: Colors = Colors {
    background: rgb(11, 22, 34),
    panel: rgb(21, 31, 46),
    raised: rgb(30, 42, 56),
    nav: rgb(21, 34, 50),
    text: rgb(159, 173, 189),
    strong: rgb(224, 233, 242),
    weak: rgb(133, 150, 165),
    link: rgb(61, 180, 242),
    accent: rgb(43, 108, 210),
    good: rgb(123, 213, 85),
    bad: rgb(240, 110, 130),
};

const LIGHT: Colors = Colors {
    background: rgb(237, 241, 245),
    panel: rgb(250, 250, 250),
    raised: rgb(221, 230, 238),
    nav: rgb(43, 45, 66),
    text: rgb(80, 98, 118),
    strong: rgb(33, 45, 59),
    weak: rgb(96, 113, 132),
    link: rgb(12, 112, 178),
    accent: rgb(43, 108, 210),
    good: rgb(46, 125, 35),
    bad: rgb(200, 40, 70),
};

/// The navigation bar is dark in both themes.
pub const NAV_TEXT: Color32 = rgb(160, 177, 197);
pub const NAV_ACTIVE: Color32 = rgb(240, 246, 252);
pub const NAV_LINE: Color32 = rgb(61, 180, 242);

pub fn colors(ui: &Ui) -> &'static Colors {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
}

fn bold_family() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, bold_family()))
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    for (theme, c) in [(Theme::Dark, &DARK), (Theme::Light, &LIGHT)] {
        ctx.set_visuals_of(theme, visuals(theme, c));
    }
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

fn visuals(theme: Theme, c: &Colors) -> Visuals {
    let mut v = theme.default_visuals();
    v.panel_fill = c.background;
    v.window_fill = c.panel;
    v.window_stroke = Stroke::NONE;
    v.window_corner_radius = CornerRadius::same(6);
    v.extreme_bg_color = c.panel;
    v.faint_bg_color = c.background.lerp_to_gamma(c.panel, 0.5);
    v.hyperlink_color = c.link;
    v.error_fg_color = c.bad;
    v.weak_text_color = Some(c.weak);
    v.selection.bg_fill = c.accent;
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    let w = &mut v.widgets;
    for (state, fill, text) in [
        (&mut w.noninteractive, c.panel, c.text),
        (&mut w.inactive, c.raised, c.text),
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
    w.inactive.bg_fill = c.raised.lerp_to_gamma(c.text, 0.3); // checkboxes
    w.noninteractive.bg_stroke = Stroke::new(1.0, c.raised);
    w.hovered.bg_stroke = Stroke::new(1.0, c.link);
    w.active.bg_stroke = Stroke::new(1.0, c.link);
    v
}

/// Segoe UI from Windows, then its fonts for Japanese, Chinese and Korean, which many titles need.
fn fonts() -> FontDefinitions {
    let folder = PathBuf::from(std::env::var_os("WINDIR").unwrap_or("C:\\Windows".into())).join("Fonts");
    let mut fonts = FontDefinitions::default();
    let mut add = |file: &str| {
        let data = std::fs::read(folder.join(file)).ok()?;
        fonts.font_data.insert(file.into(), Arc::new(FontData::from_owned(data)));
        Some(file.to_owned())
    };
    let (regular, semibold) = (add("segoeui.ttf"), add("seguisb.ttf"));
    let asian: Vec<String> = ["YuGothM.ttc", "msgothic.ttc", "msyh.ttc", "malgun.ttf"].into_iter().filter_map(add).collect();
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
    let c = colors(ui);
    Frame::new()
        .fill(c.panel)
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
    ui.label(bold(title.to_uppercase(), 15.0).color(colors(ui).text))
}

pub fn primary(text: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(DARK.accent)
}

pub fn field(text: &mut String) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text).margin(Margin::symmetric(12, 7))
}

pub fn nav_link(ui: &mut Ui, text: &str, active: bool) -> Response {
    let color = if active { NAV_ACTIVE } else { NAV_TEXT };
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::new(14.0, bold_family()), color);
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 28.0, ui.available_height()), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, text));
    let color = if response.hovered() || response.has_focus() { NAV_ACTIVE } else { color };
    ui.painter().galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, color);
    if active || response.has_focus() {
        let line = Rect::from_min_max(pos2(rect.left() + 14.0, rect.bottom() - 3.0), rect.right_bottom() - vec2(14.0, 0.0));
        ui.painter().rect_filled(line, 0, NAV_LINE);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Paints a picture so that it fills `rect`, cutting off what does not fit.
pub fn cover_fit(painter: &egui::Painter, texture: &egui::TextureHandle, rect: Rect, radius: u8) {
    let size = texture.resolution_vec2();
    let scale = (rect.width() / size.x).max(rect.height() / size.y);
    let shown = rect.size() / (size * scale);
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
        let (rect, response) = ui.allocate_exact_size(vec2(width, height + 62.0), Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, self.title));
        let cover = Rect::from_min_size(rect.min, vec2(width, height));
        let lit = response.contains_pointer() || response.has_focus();
        let painter = ui.painter_at(rect.expand(3.0));

        if let Some(texture) = self.cover {
            cover_fit(&painter, texture, cover, 4);
        } else {
            painter.rect_filled(cover, 4, self.color.map_or(c.panel, |x| c.panel.lerp_to_gamma(x, 0.35)));
            wrapped(&painter, self.title, 16.0, c.text, cover.shrink(14.0), 6);
        }
        if self.progress > 0.0 {
            let bar = Rect::from_min_max(pos2(cover.left(), cover.bottom() - 5.0), cover.max);
            painter.rect_filled(bar, 0, Color32::from_black_alpha(170));
            painter.rect_filled(bar.with_max_x(bar.left() + bar.width() * self.progress.min(1.0)), 0, DARK.link);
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

        let title = if lit { c.link } else { c.text };
        let below = Rect::from_min_max(pos2(rect.left(), cover.bottom() + 8.0), rect.max);
        let used = wrapped(&painter, self.title, 14.0, title, below, 2);
        let font = FontId::proportional(12.0);
        let note = painter.layout(self.note.to_owned(), font, c.weak, width);
        painter.with_clip_rect(below).galley(below.min + vec2(0.0, used + 2.0), note, c.weak);

        let mut clicks = CardClicks::default();
        if lit && !self.play.is_empty() {
            let center = cover.right_bottom() - vec2(28.0, 32.0);
            let button = ui.interact(Rect::from_center_size(center, Vec2::splat(40.0)), response.id.with("play"), Sense::click());
            button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, self.play));
            let fill = if button.hovered() { DARK.link } else { DARK.accent };
            painter.circle_filled(center, 20.0, fill);
            triangle(&painter, center);
            clicks.play = button.on_hover_text(self.play).clicked();
        }
        clicks.open = response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !clicks.play;
        clicks
    }
}

fn triangle(painter: &egui::Painter, center: Pos2) {
    let points = vec![center + vec2(-5.0, -8.0), center + vec2(9.0, 0.0), center + vec2(-5.0, 8.0)];
    painter.add(egui::Shape::convex_polygon(points, Color32::WHITE, Stroke::NONE));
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
