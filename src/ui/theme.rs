//! Motyw „cyberpunk”: czerń, neonowy cyjan i magenta, ostre krawędzie, poświata, linie skanowania.

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Sense, Shadow, Stroke, TextStyle, Vec2,
};

pub const BG: Color32 = Color32::from_rgb(6, 6, 12);
pub const PANEL: Color32 = Color32::from_rgb(11, 11, 22);
pub const SURFACE: Color32 = Color32::from_rgb(16, 16, 30);
pub const INPUT: Color32 = Color32::from_rgb(4, 4, 10);
pub const CYAN: Color32 = Color32::from_rgb(0, 240, 255);
pub const MAGENTA: Color32 = Color32::from_rgb(255, 42, 109);
pub const YELLOW: Color32 = Color32::from_rgb(252, 238, 10);
pub const GREEN: Color32 = Color32::from_rgb(57, 255, 140);
pub const RED: Color32 = Color32::from_rgb(255, 51, 85);
pub const TEXT: Color32 = Color32::from_rgb(214, 228, 255);
pub const DIM: Color32 = Color32::from_rgb(110, 124, 160);

pub fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);

    ctx.all_styles_mut(|style| {
        use FontFamily::{Monospace, Proportional};
        style.text_styles = [
            (TextStyle::Heading, FontId::new(24.0, Monospace)),
            (TextStyle::Body, FontId::new(14.0, Proportional)),
            (TextStyle::Button, FontId::new(13.5, Monospace)),
            (TextStyle::Monospace, FontId::new(13.0, Monospace)),
            (TextStyle::Small, FontId::new(10.5, Monospace)),
        ]
        .into();

        let s = &mut style.spacing;
        s.item_spacing = Vec2::new(8.0, 7.0);
        s.button_padding = Vec2::new(10.0, 5.0);
        s.interact_size.y = 24.0;

        let v = &mut style.visuals;
        v.dark_mode = true;
        v.override_text_color = None;
        v.panel_fill = BG;
        v.window_fill = PANEL;
        v.window_stroke = Stroke::new(1.0, MAGENTA);
        v.window_corner_radius = CornerRadius::ZERO;
        v.menu_corner_radius = CornerRadius::ZERO;
        v.window_shadow = Shadow { offset: [0, 0], blur: 28, spread: 2, color: alpha(MAGENTA, 70) };
        v.popup_shadow = Shadow { offset: [0, 0], blur: 14, spread: 0, color: alpha(CYAN, 50) };
        v.extreme_bg_color = INPUT;
        v.text_edit_bg_color = Some(INPUT);
        v.faint_bg_color = Color32::from_rgb(14, 14, 28);
        v.hyperlink_color = CYAN;
        v.warn_fg_color = YELLOW;
        v.error_fg_color = RED;
        v.selection.bg_fill = alpha(MAGENTA, 110);
        v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        v.text_cursor.stroke = Stroke::new(2.0, CYAN);

        let w = &mut v.widgets;
        for wv in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
            wv.corner_radius = CornerRadius::ZERO;
            wv.expansion = 0.0;
        }
        w.noninteractive.bg_fill = PANEL;
        w.noninteractive.weak_bg_fill = PANEL;
        w.noninteractive.bg_stroke = Stroke::new(1.0, alpha(CYAN, 45));
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);

        w.inactive.bg_fill = SURFACE;
        w.inactive.weak_bg_fill = SURFACE;
        w.inactive.bg_stroke = Stroke::new(1.0, alpha(CYAN, 110));
        w.inactive.fg_stroke = Stroke::new(1.0, TEXT);

        w.hovered.bg_fill = alpha(CYAN, 30);
        w.hovered.weak_bg_fill = alpha(CYAN, 30);
        w.hovered.bg_stroke = Stroke::new(1.5, CYAN);
        w.hovered.fg_stroke = Stroke::new(1.5, CYAN);

        w.active.bg_fill = alpha(MAGENTA, 70);
        w.active.weak_bg_fill = alpha(MAGENTA, 70);
        w.active.bg_stroke = Stroke::new(1.5, MAGENTA);
        w.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);

        w.open.bg_fill = SURFACE;
        w.open.weak_bg_fill = SURFACE;
        w.open.bg_stroke = Stroke::new(1.0, MAGENTA);
        w.open.fg_stroke = Stroke::new(1.0, MAGENTA);
    });
}

/// Napis z przesuniętym „cieniem” w kolorze magenty (efekt glitch).
pub fn glitch_text(ui: &mut egui::Ui, text: &str, size: f32, color: Color32) {
    let font = FontId::monospace(size);
    let main = ui.painter().layout_no_wrap(text.to_string(), font.clone(), color);
    let ghost_m = ui.painter().layout_no_wrap(text.to_string(), font.clone(), alpha(MAGENTA, 200));
    let ghost_c = ui.painter().layout_no_wrap(text.to_string(), font, alpha(CYAN, 90));
    let (rect, _) = ui.allocate_exact_size(main.size() + Vec2::new(4.0, 2.0), Sense::hover());
    let p = rect.min + Vec2::new(1.0, 0.0);
    ui.painter().galley(p + Vec2::new(2.0, 1.0), ghost_m, MAGENTA);
    ui.painter().galley(p - Vec2::new(1.5, 0.0), ghost_c, CYAN);
    ui.painter().galley(p, main, color);
}

/// Narożniki w stylu HUD wokół prostokąta.
pub fn hud_corners(painter: &egui::Painter, r: Rect, color: Color32, len: f32) {
    let s = Stroke::new(2.0, color);
    let c = |a: Pos2, dx: f32, dy: f32| {
        painter.line_segment([a, a + Vec2::new(dx, 0.0)], s);
        painter.line_segment([a, a + Vec2::new(0.0, dy)], s);
    };
    c(r.left_top(), len, len);
    c(r.right_top(), -len, len);
    c(r.left_bottom(), len, -len);
    c(r.right_bottom(), -len, -len);
}

/// Subtelna siatka w tle obszaru roboczego.
pub fn grid_background(painter: &egui::Painter, r: Rect) {
    let step = 36.0;
    let stroke = Stroke::new(1.0, alpha(CYAN, 7));
    let mut x = r.left() - (r.left() % step);
    while x < r.right() {
        painter.line_segment([Pos2::new(x, r.top()), Pos2::new(x, r.bottom())], stroke);
        x += step;
    }
    let mut y = r.top() - (r.top() % step);
    while y < r.bottom() {
        painter.line_segment([Pos2::new(r.left(), y), Pos2::new(r.right(), y)], stroke);
        y += step;
    }
}

/// Linie skanowania CRT nakładane na całe okno.
pub fn scanlines(ctx: &egui::Context) {
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("scanlines")));
    let r = ctx.content_rect();
    let stroke = Stroke::new(1.0, Color32::from_black_alpha(38));
    let mut y = r.top();
    while y < r.bottom() {
        painter.line_segment([Pos2::new(r.left(), y), Pos2::new(r.right(), y)], stroke);
        y += 3.0;
    }
}
