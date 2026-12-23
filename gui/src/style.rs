//! Colours, number formats and small widgets shared by the screens.

use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, Ui};

pub const GOLD: Color32 = Color32::from_rgb(214, 178, 106);
pub const GOOD: Color32 = Color32::from_rgb(126, 200, 120);
pub const LOW: Color32 = Color32::from_rgb(222, 168, 88);
pub const BAD: Color32 = Color32::from_rgb(224, 108, 96);
pub const MUTED: Color32 = Color32::from_rgb(160, 156, 150);
pub const MAGIC: Color32 = Color32::from_rgb(136, 144, 255);
const CARD: Color32 = Color32::from_rgb(36, 34, 33);
const EDGE: Color32 = Color32::from_rgb(66, 61, 55);

pub fn setup(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        s.visuals.panel_fill = Color32::from_rgb(25, 24, 24);
        s.visuals.window_fill = CARD;
        s.visuals.extreme_bg_color = Color32::from_rgb(17, 16, 16);
        s.visuals.override_text_color = Some(Color32::from_rgb(226, 221, 212));
        s.visuals.selection.bg_fill = Color32::from_rgb(98, 78, 40);
        s.visuals.hyperlink_color = GOLD;
        s.spacing.item_spacing = egui::vec2(8.0, 7.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        for (style, size) in [
            (egui::TextStyle::Body, 15.0),
            (egui::TextStyle::Button, 15.0),
            (egui::TextStyle::Small, 12.5),
            (egui::TextStyle::Heading, 21.0),
        ] {
            if let Some(f) = s.text_styles.get_mut(&style) {
                f.size = size;
            }
        }
    });
}

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, EDGE))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

pub fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(17.0).strong().color(GOLD));
}

pub fn muted(ui: &mut Ui, text: impl Into<String>) -> egui::Response {
    ui.label(RichText::new(text).color(MUTED))
}

/// A button that stands out: the main thing to do on a screen.
pub fn main_button(ui: &mut Ui, text: &str, enabled: bool) -> egui::Response {
    let b = egui::Button::new(
        RichText::new(text)
            .size(17.0)
            .strong()
            .color(Color32::from_rgb(28, 22, 10)),
    )
    .fill(GOLD)
    .min_size(egui::vec2(150.0, 36.0));
    ui.horizontal(|ui| ui.add_enabled(enabled, b)).inner
}

/// Exalted below one Divine, Divine above.
pub fn money(ex: f64, divine: f64) -> String {
    if ex.abs() >= divine {
        format!("{} Div", number(ex / divine))
    } else {
        format!("{} Ex", number(ex))
    }
}

pub fn number(x: f64) -> String {
    let a = x.abs();
    if a >= 1000.0 {
        let n = x.round() as i64;
        let digits = n.abs().to_string();
        let mut out = String::new();
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(c);
        }
        if n < 0 { format!("-{out}") } else { out }
    } else if a >= 100.0 {
        format!("{x:.0}")
    } else if a >= 10.0 {
        format!("{x:.1}")
    } else {
        format!("{x:.2}")
    }
}

pub fn percent(p: f64) -> String {
    let p = 100.0 * p;
    if p >= 99.95 {
        "100%".into()
    } else if p >= 10.0 {
        format!("{p:.0}%")
    } else if p >= 1.0 {
        format!("{p:.1}%")
    } else if p >= 0.01 {
        format!("{p:.2}%")
    } else {
        "<0.01%".into()
    }
}

pub fn action_name(name: &str) -> &str {
    if name == "Restart" {
        "Discard it and start over"
    } else {
        name
    }
}
