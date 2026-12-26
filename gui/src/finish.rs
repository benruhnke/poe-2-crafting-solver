//! Card on the overview: gamble with the finished item, with or without Hinekora's Lock.

use crate::icons;
use crate::style::{self, money, percent};
use eframe::egui::{self, Ui};
use poe_calc::finish::{Gamble, VaalWish, sanctify_chance, vaal_adds_socket, vaal_chance};
use poe_calc::problem::{CLEAR_FORESIGHT, GameData, LOCK};
use poe_calc::solution::Header;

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
            style::title_info(
                ui,
                "Gamble with the finished item",
                "A failed gamble costs the item. With Hinekora's Lock you see the result first. What a failed item still sells for is not counted.",
            );
            ui.horizontal(|ui| {
                let vaal = icons::labelled(ui, Some("Vaal Orb"), "Vaal Orb");
                let sanctify = icons::labelled(ui, Some("Omen of Sanctification"), "Sanctification");
                ui.selectable_value(&mut self.kind, Kind::Vaal, vaal).on_hover_text("Nothing, 1-3 new mods, an enchantment, a socket or quality: about 1 in 4 each, from community tests.");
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
                    ui.horizontal(|ui| {
                        ui.label("At least");
                        ui.add(
                            egui::DragValue::new(&mut self.factor)
                                .range(0.78..=1.21)
                                .speed(0.005)
                                .fixed_decimals(2),
                        );
                        ui.label("times the value on");
                        ui.add(
                            egui::DragValue::new(&mut self.mods)
                                .range(1..=6)
                                .speed(0.05),
                        );
                        ui.label("mods that matter");
                        style::info(ui, "Each mod is multiplied by a random factor from 0.78 to 1.22. All values in that range are equally likely.");
                    });
                    Gamble {
                        chance: sanctify_chance(self.mods, self.factor),
                        price: divine + omen,
                    }
                }
            };
            let mut item = self.item.unwrap_or(h.overview.expected / h.divine);
            ui.horizontal(|ui| {
                ui.label("Cost of another finished item:");
                let field = egui::DragValue::new(&mut item)
                    .range(0.0..=1e6)
                    .speed(1.0)
                    .max_decimals(1)
                    .suffix(" Div");
                if ui.add(field).changed() {
                    self.item = Some(item);
                }
                if self.item.is_some() && ui.button("Use the average").clicked() {
                    self.item = None;
                }
            });
            let Some(c) = gamble.cost(item * divine, lock, clear) else {
                ui.label("Choose at least one result.");
                return;
            };
            let best = c.with_lock < c.without_lock;
            let too_cheap = item * divine <= lock && !best;
            egui::Grid::new("gamble")
                .num_columns(2)
                .spacing([14.0, 4.0])
                .show(ui, |ui| {
                    let with_item = "Includes the item itself.";
                    let rows = [
                        (
                            "Average cost without a Lock",
                            c.without_lock,
                            !best,
                            with_item,
                        ),
                        (
                            "Average cost with Locks",
                            c.with_lock,
                            best,
                            "Includes the item itself. A preview that shows nothing useful gets cleared with a Divine Orb, which also rerolls the values.",
                        ),
                        ("Price of a Lock", lock, false, ""),
                        ("A Lock helps below", c.limit, false, ""),
                    ];
                    ui.label("Chance per try");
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
                ui.label(format!(
                    "A Lock costs {}, more than the item. It is never worth it for items cheaper than the Lock itself.",
                    money(lock, divine)
                ));
            }
        });
    }

    fn vaal(&mut self, ui: &mut Ui, class: &poe_calc::problem::ItemClass, ilvl: u32) {
        self.enchantments.resize(class.corruptions.len(), false);
        ui.checkbox(
            &mut self.any_harmless,
            "Anything that keeps the mods is fine",
        );
        ui.add_enabled_ui(!self.any_harmless, |ui| {
            if vaal_adds_socket(class) {
                ui.checkbox(&mut self.socket, "An extra augment socket");
            } else {
                self.socket = false;
            }
            egui::CollapsingHeader::new("Enchantments you want").show(ui, |ui| {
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
