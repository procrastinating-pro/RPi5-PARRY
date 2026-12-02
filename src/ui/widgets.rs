//! Wspólne elementy interfejsu (w stylu motywu cyberpunk).

use eframe::egui::{self, Color32, RichText, Stroke};

use super::theme::{self, alpha, CYAN, DIM, MAGENTA};

pub const OK: Color32 = theme::GREEN;
pub const ERR: Color32 = theme::RED;
pub const WARN: Color32 = theme::YELLOW;

pub fn title(ui: &mut egui::Ui, text: &str, sub: &str) {
    ui.add_space(4.0);
    theme::glitch_text(ui, &text.to_uppercase(), 24.0, CYAN);
    if !sub.is_empty() {
        ui.label(RichText::new(format!("> {sub}")).color(DIM));
    }
    // neonowa linia pod nagłówkiem
    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 6.0), egui::Sense::hover());
    let y = r.center().y;
    ui.painter().line_segment([egui::pos2(r.left(), y), egui::pos2(r.left() + 140.0, y)], Stroke::new(2.0, MAGENTA));
    ui.painter().line_segment([egui::pos2(r.left() + 146.0, y), egui::pos2(r.right(), y)], Stroke::new(1.0, alpha(CYAN, 60)));
    ui.add_space(6.0);
}

pub fn section<R>(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let resp = egui::Frame::new()
        .fill(alpha(theme::SURFACE, 235))
        .stroke(Stroke::new(1.0, alpha(CYAN, 70)))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(format!("// {}", title.to_uppercase())).monospace().size(13.0).color(MAGENTA).strong());
            ui.add_space(4.0);
            add(ui)
        });
    theme::hud_corners(ui.painter(), resp.response.rect, CYAN, 10.0);
    resp.inner
}

pub fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).small().color(DIM));
}

pub fn warn(ui: &mut egui::Ui, text: &str) {
    ui.colored_label(WARN, format!("[!] {text}"));
}

/// Główny przycisk akcji (magenta).
pub fn primary(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(format!(">> {}", text.to_uppercase())).strong().color(Color32::WHITE))
        .fill(alpha(MAGENTA, 150))
        .stroke(Stroke::new(1.5, MAGENTA))
        .min_size(egui::vec2(170.0, 34.0))
}

/// Przycisk operacji niszczącej (czerwony obrys).
pub fn danger(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(format!("!! {}", text.to_uppercase())).strong().color(theme::RED))
        .fill(alpha(theme::RED, 30))
        .stroke(Stroke::new(1.5, theme::RED))
}

pub fn text_row(ui: &mut egui::Ui, label: &str, value: &mut String) {
    ui.label(label);
    ui.add(egui::TextEdit::singleline(value).desired_width(320.0).text_color(CYAN));
    ui.end_row();
}

pub fn password_row(ui: &mut egui::Ui, label: &str, value: &mut String) {
    ui.label(label);
    ui.add(egui::TextEdit::singleline(value).password(true).desired_width(320.0).text_color(CYAN));
    ui.end_row();
}

pub fn port_row(ui: &mut egui::Ui, label: &str, value: &mut u16) {
    ui.label(label);
    ui.add(egui::DragValue::new(value).range(1..=65535));
    ui.end_row();
}

pub fn grid(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id).num_columns(2).spacing([16.0, 6.0]).show(ui, add);
}

/// Pasek wypełnienia z opisem (CPU, RAM, dysk).
pub fn meter(ui: &mut egui::Ui, label: &str, frac: f32, text: String) {
    ui.label(RichText::new(label.to_uppercase()).monospace().color(DIM));
    let color = if frac > 0.9 {
        ERR
    } else if frac > 0.75 {
        WARN
    } else {
        CYAN
    };
    ui.add(
        egui::ProgressBar::new(frac.clamp(0.0, 1.0))
            .text(RichText::new(text).monospace().color(Color32::WHITE))
            .fill(alpha(color, 170))
            .corner_radius(0)
            .desired_width(320.0),
    );
    ui.end_row();
}

pub fn temp_color(t: f32) -> Color32 {
    if t >= 75.0 {
        ERR
    } else if t >= 60.0 {
        WARN
    } else {
        OK
    }
}
