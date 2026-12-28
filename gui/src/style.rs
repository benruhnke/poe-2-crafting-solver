//! Colours, number formats and small widgets shared by the screens.

use crate::icons;
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, Ui};
use poe_calc::data::Side;
use poe_calc::tr;

pub const GOLD: Color32 = Color32::from_rgb(214, 178, 106);
pub const GOOD: Color32 = Color32::from_rgb(126, 200, 120);
pub const LOW: Color32 = Color32::from_rgb(222, 168, 88);
pub const BAD: Color32 = Color32::from_rgb(224, 108, 96);
pub const MUTED: Color32 = Color32::from_rgb(160, 156, 150);
pub const MAGIC: Color32 = Color32::from_rgb(136, 144, 255);
pub const RARE: Color32 = Color32::from_rgb(240, 226, 110);
const CARD: Color32 = Color32::from_rgb(36, 34, 33);
const EDGE: Color32 = Color32::from_rgb(66, 61, 55);
/// Backgrounds of mods, by side.
const PREFIX: Color32 = Color32::from_rgb(43, 52, 66);
const SUFFIX: Color32 = Color32::from_rgb(70, 53, 40);

/// Height of a line of text, of small buttons and of the pictures between them.
pub const LINE: f32 = 22.0;
/// Height of buttons, fields and lists to choose from.
pub const CONTROL: f32 = 28.0;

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
        s.spacing.interact_size.y = LINE;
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

/// Things next to each other, with buttons or fields among them. egui centres each thing on what is
/// already there, so the line has to have its full height from the start.
pub fn row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    controls(ui, |ui| ui.horizontal(add).inner)
}

pub fn row_wrapped<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    controls(ui, |ui| ui.horizontal_wrapped(add).inner)
}

fn controls<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let before = std::mem::replace(&mut ui.spacing_mut().interact_size.y, CONTROL);
    let r = add(ui);
    ui.spacing_mut().interact_size.y = before;
    r
}

/// Text that wraps inside a table cell of this width.
pub fn wrapped(ui: &mut Ui, text: impl Into<egui::WidgetText>, width: f32) -> egui::Response {
    ui.scope(|ui| {
        ui.set_width(width);
        ui.add(egui::Label::new(text).wrap())
    })
    .inner
}

/// Things at the right end of a line, the last one first.
pub fn from_right<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    ui.with_layout(layout, add).inner
}

/// A grid whose rows are as high as their contents need: egui never makes a row lower again, so
/// other contents or another width have to be another grid.
pub fn table(
    ui: &Ui,
    name: impl std::hash::Hash + std::fmt::Debug,
    content: impl std::hash::Hash + std::fmt::Debug,
) -> egui::Grid {
    egui::Grid::new((name, content, ui.available_width() as i32))
}

/// A button for a line of text or a table.
pub fn small_button(text: impl Into<egui::WidgetText>) -> egui::Button<'static> {
    egui::Button::new(text.into())
        .small()
        .min_size(egui::vec2(0.0, LINE))
}

/// The button that removes what is left of it.
pub fn cross(ui: &mut Ui) -> egui::Response {
    ui.add(egui::Button::new("×").min_size(egui::Vec2::splat(CONTROL)))
}

pub fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(17.0).strong().color(GOLD));
}

/// A title with a question mark that explains it.
pub fn title_info(ui: &mut Ui, text: &str, tip: &str) {
    ui.horizontal(|ui| {
        title(ui, text);
        info(ui, tip);
    });
}

/// A small question mark with an explanation as its tooltip.
pub fn info(ui: &mut Ui, tip: &str) {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
    let color = if r.hovered() { GOLD } else { MUTED };
    let p = ui.painter();
    p.circle_stroke(rect.center(), 7.0, Stroke::new(1.0, color));
    let font = egui::FontId::proportional(11.5);
    p.text(rect.center(), egui::Align2::CENTER_CENTER, "?", font, color);
    r.on_hover_text(tip);
}

/// A sign with a warning as its tooltip.
pub fn warning(ui: &mut Ui, tip: &str) {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(17.0, 16.0), egui::Sense::hover());
    let p = ui.painter();
    let corners = [(0.5, 0.05), (0.98, 0.93), (0.02, 0.93)]
        .map(|(x, y)| rect.min + egui::vec2(x, y) * rect.size());
    p.add(egui::Shape::closed_line(
        corners.to_vec(),
        Stroke::new(1.3, LOW),
    ));
    let font = egui::FontId::proportional(11.5);
    let middle = rect.center() + egui::vec2(0.0, 2.0);
    p.text(middle, egui::Align2::CENTER_CENTER, "!", font, LOW);
    r.on_hover_text(tip);
}

/// One wanted mod in a list: its tier, or the item it comes from, and its name on a background that tells prefixes and suffixes apart.
/// Without a `tier`, there is no space for one either.
pub fn mod_row(ui: &mut Ui, side: Side, tier: Option<&str>, item: Option<&str>, name: &str) {
    egui::Frame::new()
        .fill(if side == Side::Prefix { PREFIX } else { SUFFIX })
        .corner_radius(CornerRadius::same(3))
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                // An empty one keeps the space, so that all names line up.
                if let Some(tier) = tier {
                    ui.scope(|ui| {
                        ui.set_width(31.0);
                        if let Some(item) = item {
                            icons::icon(ui, item, 18.0);
                        }
                        ui.label(RichText::new(tier).size(13.0).strong().color(GOLD));
                    });
                }
                ui.add(egui::Label::new(RichText::new(name).size(13.0)).wrap());
            });
        });
}

/// The name of a mod in a line of text, on the background for its side.
pub fn mod_tag(ui: &mut Ui, side: Side, text: RichText) {
    // A button moves to the next line as a whole if there is no room; a frame doesn't.
    let fill = if side == Side::Prefix { PREFIX } else { SUFFIX };
    let tag = egui::Button::new(text)
        .fill(fill)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(3))
        .sense(egui::Sense::hover())
        .min_size(egui::vec2(0.0, 20.0));
    let before = std::mem::replace(&mut ui.spacing_mut().button_padding, egui::vec2(6.0, 1.0));
    ui.add(tag);
    ui.spacing_mut().button_padding = before;
}

/// A box around things that belong together, with a small heading.
pub fn group(ui: &mut Ui, heading: &str, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .stroke(Stroke::new(1.0, MUTED.gamma_multiply(0.6)))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::same(4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(heading).small().color(MUTED));
            add(ui);
        });
}

/// A short word on a coloured outline.
pub fn tag(ui: &mut Ui, text: &str, color: Color32) -> egui::Response {
    egui::Frame::new()
        .stroke(Stroke::new(1.0, color))
        .corner_radius(CornerRadius::same(3))
        .inner_margin(Margin::symmetric(5, 0))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).color(color))
        })
        .response
}

/// A list entry that can be clicked as a whole.
pub fn entry(ui: &mut Ui, selected: bool, add: impl FnOnce(&mut Ui)) -> egui::Response {
    let click = egui::UiBuilder::new().sense(egui::Sense::click());
    ui.scope_builder(click, |ui| {
        let hovered = ui.response().hovered();
        ui.style_mut().interaction.selectable_labels = false;
        let edge = if selected || hovered { GOLD } else { EDGE };
        egui::Frame::new()
            .fill(if selected {
                Color32::from_rgb(58, 48, 31)
            } else {
                CARD
            })
            .stroke(Stroke::new(1.0, edge))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::same(7))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 3.0;
                add(ui);
            });
    })
    .response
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

/// Exalted below one Divine, Divine above: the number and the currency.
pub fn amount(ex: f64, divine: f64) -> (String, &'static str) {
    if ex.abs() >= divine {
        (number(ex / divine), "Divine Orb")
    } else {
        (number(ex), "Exalted Orb")
    }
}

/// The same as a text.
pub fn money(ex: f64, divine: f64) -> String {
    let (number, currency) = amount(ex, divine);
    let short = if currency == "Divine Orb" {
        tr!("common.div")
    } else {
        tr!("common.ex")
    };
    format!("{number} {short}")
}

pub fn quiet(text: RichText) -> RichText {
    text.color(MUTED)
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

/// A whole number, short if it is large.
pub fn number_int(n: usize) -> String {
    if n < 1000 {
        n.to_string()
    } else {
        number(n as f64)
    }
}

pub fn percent(p: f64) -> String {
    let p = 100.0 * p;
    if p >= 99.95 {
        "100%".into()
    } else if p < 1e-7 {
        "0%".into()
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
        tr!("common.discard")
    } else {
        name
    }
}
