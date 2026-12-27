//! Card on the overview: gamble with the finished item, with or without Hinekora's Lock.

use crate::icons;
use crate::style::{self, money, percent};
use eframe::egui::{self, Ui};
use poe_calc::finish::{Gamble, VaalWish, sanctify_chance, vaal_adds_socket, vaal_chance};
use poe_calc::problem::{CLEAR_FORESIGHT, GameData, LOCK};
use poe_calc::solution::Header;
use poe_calc::tr;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Vaal,
    Sanctify,
}

/// What the player wants from the gamble.
pub struct FinishCard {
    kind: Kind,
    enchantments: Vec<bool>,
    socket: bool,
    any_harmless: bool,
    mods: u32,
    factor: f64,
    /// Cost of another finished item in Divine Orbs, if it is not the average cost.
    item: Option<f64>,
}

impl Default for FinishCard {
    fn default() -> Self {
        FinishCard {
            kind: Kind::Vaal,
            enchantments: Vec::new(),
            socket: true,
            any_harmless: false,
            mods: 3,
            factor: 1.0,
            item: None,
        }
    }
}

impl FinishCard {
    pub fn ui(&mut self, ui: &mut Ui, h: &Header, data: &GameData) {
        let Ok(class) = data.class(&h.problem.class) else {
            return;
        };
        let price = |name: &str| data.prices.get(name);
        let (Ok(divine), Ok(lock), Ok(clear), Ok(vaal), Ok(omen)) = (
            price("Divine Orb"),
            price(LOCK),
            price(CLEAR_FORESIGHT),
            price("Vaal Orb"),
            price("Omen of Sanctification"),
        ) else {
            return;
        };
        style::card(ui, |ui| {
            style::title_info(ui, tr!("gamble.title"), tr!("gamble.title_tip"));
            ui.horizontal(|ui| {
                let vaal = icons::labelled(ui, Some("Vaal Orb"), "Vaal Orb");
                let sanctify = icons::labelled(
                    ui,
                    Some("Omen of Sanctification"),
                    tr!("gamble.sanctification"),
                );
                ui.selectable_value(&mut self.kind, Kind::Vaal, vaal)
                    .on_hover_text(tr!("gamble.vaal_tip"));
                ui.selectable_value(&mut self.kind, Kind::Sanctify, sanctify);
            });
            let gamble = match self.kind {
                Kind::Vaal => {
                    self.vaal(ui, class, h.problem.ilvl);
                    let wish = VaalWish {
                        enchantments: self.enchantments.iter().filter(|x| **x).count(),
                        socket: self.socket,
                        any_harmless: self.any_harmless,
                    };
                    Gamble {
                        chance: vaal_chance(class, h.problem.ilvl, wish),
                        price: vaal,
                    }
                }
                Kind::Sanctify => {
                    style::row(ui, |ui| {
                        ui.label(tr!("gamble.at_least"));
                        ui.add(
                            egui::DragValue::new(&mut self.factor)
                                .range(0.78..=1.21)
                                .speed(0.005)
                                .fixed_decimals(2),
                        );
                        ui.label(tr!("gamble.times_the_value"));
                        ui.add(
                            egui::DragValue::new(&mut self.mods)
                                .range(1..=6)
                                .speed(0.05),
                        );
                        ui.label(tr!("gamble.mods_that_matter"));
                        style::info(ui, tr!("gamble.mods_that_matter_tip"));
                    });
                    Gamble {
                        chance: sanctify_chance(self.mods, self.factor),
                        price: divine + omen,
                    }
                }
            };
            let mut item = self.item.unwrap_or(h.overview.expected / h.divine);
            style::row(ui, |ui| {
                ui.label(tr!("gamble.other_item_cost"));
                let field = egui::DragValue::new(&mut item)
                    .range(0.0..=1e6)
                    .speed(1.0)
                    .max_decimals(1)
                    .suffix(tr!("common.div_suffix"));
                if ui.add(field).changed() {
                    self.item = Some(item);
                }
                if self.item.is_some() && ui.button(tr!("gamble.use_average")).clicked() {
                    self.item = None;
                }
            });
            let Some(c) = gamble.cost(item * divine, lock, clear) else {
                ui.label(tr!("gamble.choose_result"));
                return;
            };
            let best = c.with_lock < c.without_lock;
            let too_cheap = item * divine <= lock && !best;
            egui::Grid::new("gamble")
                .num_columns(2)
                .spacing([14.0, 4.0])
                .show(ui, |ui| {
                    let with_item = tr!("gamble.includes_item_tip");
                    let rows = [
                        (
                            tr!("gamble.cost_without_lock"),
                            c.without_lock,
                            !best,
                            with_item,
                        ),
                        (
                            tr!("gamble.cost_with_lock"),
                            c.with_lock,
                            best,
                            tr!("gamble.cost_with_lock_tip"),
                        ),
                        (tr!("gamble.lock_price"), lock, false, ""),
                        (tr!("gamble.lock_helps_below"), c.limit, false, ""),
                    ];
                    ui.label(tr!("gamble.chance_per_try"));
                    ui.label(percent(gamble.chance));
                    ui.end_row();
                    // Without the rows about Locks if they can't be worth it.
                    let shown = if too_cheap { 1 } else { rows.len() };
                    for (name, value, strong, tip) in rows.into_iter().take(shown) {
                        ui.horizontal(|ui| {
                            ui.label(name);
                            if !tip.is_empty() {
                                style::info(ui, tip);
                            }
                        });
                        icons::price(ui, "", value, divine, |t| {
                            if strong {
                                t.strong().color(style::GOOD)
                            } else {
                                t
                            }
                        });
                        ui.end_row();
                    }
                });
            if too_cheap {
                ui.label(tr!(
                    "gamble.lock_too_expensive",
                    price = money(lock, divine)
                ));
            }
        });
    }

    fn vaal(&mut self, ui: &mut Ui, class: &poe_calc::problem::ItemClass, ilvl: u32) {
        self.enchantments.resize(class.corruptions.len(), false);
        ui.checkbox(&mut self.any_harmless, tr!("gamble.any_harmless"));
        ui.add_enabled_ui(!self.any_harmless, |ui| {
            if vaal_adds_socket(class) {
                ui.checkbox(&mut self.socket, tr!("gamble.socket"));
            } else {
                self.socket = false;
            }
            egui::CollapsingHeader::new(tr!("gamble.enchantments")).show(ui, |ui| {
                for (on, (level, stat)) in self.enchantments.iter_mut().zip(&class.corruptions) {
                    if *level <= ilvl {
                        ui.checkbox(on, stat);
                    } else {
                        *on = false;
                    }
                }
            });
        });
    }
}
