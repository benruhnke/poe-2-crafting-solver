//! Optional: how the price of the base rises.

use super::TargetScreen;
use crate::style::{self, money};
use eframe::egui::{self, Ui};
use poe_calc::problem::GameData;
use poe_calc::rising::{LOOK_UP, Rising};
use poe_calc::tr;

impl TargetScreen {
    /// Optional: how the base price rises.
    pub(super) fn rising(&mut self, ui: &mut Ui, data: &GameData) {
        let p = &mut self.problem;
        let mut on = p.rising.is_some();
        let tip = tr!("target.rising_tip");
        ui.horizontal(|ui| {
            if ui.checkbox(&mut on, tr!("target.rising")).changed() {
                if on {
                    let first = p.base_price.max(0.1);
                    p.base_price = first;
                    p.rising = Some(self.rising.take().unwrap_or(Rising {
                        market: 100,
                        later: 5.0 * first,
                    }));
                    self.later_currency = self.base_currency.clone();
                } else {
                    self.rising = p.rising.take();
                }
            }
            style::info(ui, tip);
        });
        let Some(r) = &mut p.rising else {
            return;
        };
        ui.indent("rising", |ui| {
            style::row_wrapped(ui, |ui| {
                ui.label(tr!("target.rising_market"));
                ui.add(egui::DragValue::new(&mut r.market).range(2..=100_000));
                ui.add_space(12.0);
                ui.label(if r.market > LOOK_UP {
                    tr!("target.rising_price", number = LOOK_UP)
                } else {
                    tr!("target.rising_last_price").to_string()
                });
                self.later_currency
                    .ui(ui, "later", &data.prices, &mut r.later);
            });
            if r.check(p.base_price).is_ok() {
                let divine = data.prices.get("Divine Orb").unwrap_or(1.0);
                curve(ui, &r.prices(p.base_price), r.place() as usize, divine);
            }
        });
    }
}

/// The price of every base on the market as a line; the pointer shows single ones.
fn curve(ui: &mut Ui, prices: &[f64], known: usize, divine: f64) {
    let size = egui::vec2(ui.available_width().min(420.0), 64.0);
    let (area, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(area, 4.0, ui.visuals().extreme_bg_color);
    let inner = area.shrink(7.0);
    let last = prices.len() - 1;
    let at = |i: usize| {
        let x = i as f32 / last as f32;
        let y = (prices[i] / prices[last]) as f32;
        egui::pos2(
            inner.left() + x * inner.width(),
            inner.bottom() - y * inner.height(),
        )
    };
    // One point per pixel is enough.
    let points = (inner.width() as usize).min(last);
    let line = (0..=points).map(|i| at(i * last / points)).collect();
    painter.add(egui::Shape::line(line, egui::Stroke::new(2.0, style::GOLD)));
    for i in [0, known - 1] {
        painter.circle_filled(at(i), 3.5, style::GOLD);
    }
    let Some(pointer) = response.hover_pos() else {
        return;
    };
    let share = ((pointer.x - inner.left()) / inner.width()).clamp(0.0, 1.0);
    let i = (share * last as f32).round() as usize;
    painter.circle_filled(at(i), 4.5, egui::Color32::WHITE);
    let total: f64 = prices[..=i].iter().sum();
    response.on_hover_text_at_pointer(tr!(
        "target.curve_tip",
        number = i + 1,
        price = money(prices[i], divine),
        total = money(total, divine)
    ));
}
