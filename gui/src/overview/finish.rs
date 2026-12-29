//! Card on the overview: gamble with the finished item, with or without Hinekora's Lock.

use crate::icons;
use crate::price_field::PriceField;
use crate::style::{self, money, percent};
use eframe::egui::{self, Ui};
use poe_calc::data;
use poe_calc::finish::{Gamble, VaalWish, sanctify_chance, vaal_adds_socket, vaal_chance};
use poe_calc::problem::{CLEAR_FORESIGHT, GameData, ItemClass, LOCK};
use poe_calc::solution::Header;
use poe_calc::tr;

const OMEN: &str = "Omen of Sanctification";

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
    /// Cost of another finished item in Exalted Orbs, if it is not the average cost.
    item: Option<f64>,
    /// The currency of its field, once it was shown.
    currency: Option<PriceField>,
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
            currency: None,
        }
    }
}

/// In Exalted Orbs.
struct Prices {
    divine: f64,
    lock: f64,
    clear: f64,
    vaal: f64,
    omen: f64,
}

impl Prices {
    fn new(data: &GameData) -> Result<Self, String> {
        let price = |name: &str| data.prices.get(name);
        Ok(Prices {
            divine: price("Divine Orb")?,
            lock: price(LOCK)?,
            clear: price(CLEAR_FORESIGHT)?,
            vaal: price("Vaal Orb")?,
            omen: price(OMEN)?,
        })
    }
}

impl FinishCard {
    pub fn ui(&mut self, ui: &mut Ui, h: &Header, data: &GameData) {
        let (Ok(class), Ok(prices)) = (data.class(&h.problem.class), Prices::new(data)) else {
            return;
        };
        style::card(ui, |ui| {
            style::title_info(ui, tr!("gamble.title"), tr!("gamble.title_tip"));
            ui.horizontal(|ui| {
                let vaal = icons::labelled(ui, Some("Vaal Orb"), "Vaal Orb");
                let sanctify = icons::labelled(ui, Some(OMEN), tr!("gamble.sanctification"));
                ui.selectable_value(&mut self.kind, Kind::Vaal, vaal)
                    .on_hover_text(tr!("gamble.vaal_tip"));
                ui.selectable_value(&mut self.kind, Kind::Sanctify, sanctify);
            });
            let gamble = match self.kind {
                Kind::Vaal => Gamble {
                    chance: self.vaal(ui, class, h.problem.ilvl),
                    price: prices.vaal,
                },
                Kind::Sanctify => Gamble {
                    chance: self.sanctify(ui),
                    price: prices.divine + prices.omen,
                },
            };
            // At today's prices.
            let average = h.overview.expected / h.divine * prices.divine;
            let item = self.item_cost(ui, average, &data.prices);
            costs(ui, &gamble, item, &prices);
        });
    }

    /// The field for what another finished item costs, in Exalted Orbs.
    fn item_cost(&mut self, ui: &mut Ui, average: f64, prices: &data::Prices) -> f64 {
        let currency = &mut self.currency;
        let currency = currency.get_or_insert_with(|| PriceField::divine(prices));
        style::row(ui, |ui| {
            ui.label(tr!("gamble.other_item_cost"));
            // The average stays the same in every currency.
            let mut item = self.item.unwrap_or(average);
            let changed = currency.ui(ui, "item", prices, &mut item).changed();
            if changed || self.item.is_some() {
                self.item = Some(item);
            }
            if self.item.is_some() && ui.button(tr!("gamble.use_average")).clicked() {
                self.item = None;
            }
        });
        self.item.unwrap_or(average)
    }

    /// The wish for a sanctified item. Returns its chance.
    fn sanctify(&mut self, ui: &mut Ui) -> f64 {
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
        sanctify_chance(self.mods, self.factor)
    }

    /// The wish for a corrupted item. Returns its chance.
    fn vaal(&mut self, ui: &mut Ui, class: &ItemClass, ilvl: u32) -> f64 {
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
        let wish = VaalWish {
            enchantments: self.enchantments.iter().filter(|x| **x).count(),
            socket: self.socket,
            any_harmless: self.any_harmless,
        };
        vaal_chance(class, ilvl, wish)
    }
}

/// What the wish costs, and whether a Lock helps. `item`: price of another finished item.
fn costs(ui: &mut Ui, gamble: &Gamble, item: f64, prices: &Prices) {
    let (divine, lock) = (prices.divine, prices.lock);
    let Some(c) = gamble.cost(item, lock, prices.clear) else {
        ui.label(tr!("gamble.choose_result"));
        return;
    };
    let best = c.with_lock < c.without_lock;
    let too_cheap = item <= lock && !best;
    let rows = [
        (
            tr!("gamble.cost_without_lock"),
            c.without_lock,
            !best,
            tr!("gamble.includes_item_tip"),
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
    // Without the rows about Locks if they can't be worth it.
    let shown = if too_cheap { 1 } else { rows.len() };
    egui::Grid::new("gamble")
        .num_columns(2)
        .spacing([14.0, 4.0])
        .show(ui, |ui| {
            ui.label(tr!("gamble.chance_per_try"));
            ui.label(percent(gamble.chance));
            ui.end_row();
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
        let price = money(lock, divine);
        ui.label(tr!("gamble.lock_too_expensive", price = price));
    }
}
