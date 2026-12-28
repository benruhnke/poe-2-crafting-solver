//! The price of the base: a number in a currency, or a curve that rises.

use super::TargetScreen;
use crate::icons::{self, labelled};
use crate::style::{self, money};
use eframe::egui::{self, Ui};
use poe_calc::problem::GameData;
use poe_calc::rising::{LOOK_UP, Rising};
use poe_calc::tr;

/// In what the player enters the price of the base. The solver counts in Exalted Orbs.
pub(super) struct Currency {
    item: &'static str,
    /// Its price in Exalted Orbs.
    rate: f64,
}

impl Currency {
    pub(super) fn new() -> Self {
        Currency {
            item: "Exalted Orb",
            rate: 1.0,
        }
    }

    fn set(&mut self, data: &GameData, item: &'static str, prices: [Option<&mut f64>; 2]) {
        let rate = data.prices.get(item).unwrap_or(1.0);
        if self.rate != rate {
            let prices = prices.into_iter().flatten();
            prices.for_each(|p| *p *= rate / self.rate);
        }
        (self.item, self.rate) = (item, rate);
    }

    /// With new prices, the player still means the same number of orbs.
    pub(super) fn refresh(&mut self, data: &GameData, prices: [Option<&mut f64>; 2]) {
        self.set(data, self.item, prices);
    }

    /// The field for a price, which is kept in Exalted Orbs.
    pub(super) fn price(&self, ui: &mut Ui, price: &mut f64) {
        let mut amount = *price / self.rate;
        let field = egui::DragValue::new(&mut amount)
            .range(0.0..=100_000.0)
            .speed(0.1)
            .max_decimals(2);
        if ui.add(field).changed() {
            *price = amount * self.rate;
        }
    }

    /// The list of currencies. The numbers in the fields stay: "2" in another currency.
    pub(super) fn choose(&mut self, ui: &mut Ui, data: &GameData, prices: [Option<&mut f64>; 2]) {
        let mut new = self.item;
        let name = if icons::exists(ui, self.item) {
            ""
        } else {
            self.item
        };
        egui::ComboBox::from_id_salt("currency")
            .selected_text(labelled(ui, Some(self.item), name))
            .width(30.0)
            .show_ui(ui, |ui| {
                for item in ["Exalted Orb", "Chaos Orb", "Divine Orb"] {
                    let text = labelled(ui, Some(item), item);
                    if ui.selectable_label(self.item == item, text).clicked() {
                        new = item;
                    }
                }
            })
            .response
            .on_hover_text(self.item);
        self.set(data, new, prices);
    }
}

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
                self.base_currency.price(ui, &mut r.later);
                let item = self.base_currency.item;
                if icons::icon(ui, item, icons::SMALL).is_none() {
                    ui.label(item);
                }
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
