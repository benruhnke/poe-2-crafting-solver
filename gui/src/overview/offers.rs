//! Items to buy instead of a base: up to which price, a search for them, and a craft with them.

use super::{Trade, trade_button};
use crate::craft::worth_buying;
use crate::icons;
use crate::style::{self, muted};
use eframe::egui::{self, RichText, Ui};
use poe_calc::craft::{FracturedStart, Item, MagicStart};
use poe_calc::model::Rarity;
use poe_calc::problem::{GameData, Problem, start_rarity};
use poe_calc::solution::Header;
use poe_calc::tr;
use poe_calc::trade;

/// Room for a price limit.
const LIMIT_WIDTH: f32 = 98.0;

/// An item from the tables, to start a craft with.
pub struct Start {
    pub item: Item,
    /// How many unwanted mods it has besides.
    pub unwanted: usize,
}

/// The tables of items to buy.
pub struct Offers<'a> {
    header: &'a Header,
    data: &'a GameData,
    league: &'a str,
    /// The target with the chosen base.
    problem: Problem,
    /// The item that the player wants to start a craft with.
    pub start: Option<Start>,
}

impl<'a> Offers<'a> {
    pub fn new(header: &'a Header, data: &'a GameData, trade: &Trade<'a>) -> Self {
        Offers {
            header,
            data,
            league: trade.league,
            problem: Problem {
                base: trade.base.clone(),
                ..header.problem.clone()
            },
            start: None,
        }
    }

    /// "Start" and "Trade" for one item.
    fn buttons(&mut self, ui: &mut Ui, item: &Item, unwanted: usize, wanted: trade::Wanted) {
        let button = ui.add(style::small_button(tr!("overview.start")));
        if button.on_hover_text(tr!("overview.start_tip")).clicked() {
            self.start = Some(Start {
                item: item.clone(),
                unwanted,
            });
        }
        let class = self.data.class(&self.problem.class);
        let link = class.and_then(|c| trade::link(c, &self.problem, &wanted, self.league));
        trade_button(ui, true, self.league, link);
    }

    /// Magic items to buy instead of the usual base.
    pub fn magic(&mut self, ui: &mut Ui, starts: &[MagicStart]) {
        let h = self.header;
        if !starts.iter().any(worth_buying) {
            return;
        }
        style::card(ui, |ui| {
            style::title_info(
                ui,
                tr!("overview.magic"),
                &tr!("overview.magic_tip", base = ordinary_base(h)),
            );
            let cell = if ui.available_width() > 700.0 {
                220.0
            } else {
                150.0
            };
            let w = ui.available_width() - 2.0 * (cell + 20.0);
            style::table(ui, "starts", h.overview.expected.to_bits())
                .num_columns(3)
                .striped(true)
                .spacing([14.0, 5.0])
                .show(ui, |ui| {
                    for t in [
                        tr!("overview.magic_with"),
                        tr!("overview.no_other_mod"),
                        tr!("overview.with_unwanted_mod"),
                    ] {
                        muted(ui, t);
                    }
                    ui.end_row();
                    for s in starts.iter().filter(|s| worth_buying(s)) {
                        style::wrapped(ui, s.mods.join(tr!("overview.and")), w);
                        let prices = [Some(s.price), s.price_with_unwanted];
                        for (unwanted, price) in prices.into_iter().enumerate() {
                            offer_cell(ui, cell, |ui| match price {
                                Some(x) if x >= 0.1 => {
                                    limit(ui, x, h.divine);
                                    let wanted = trade::Wanted {
                                        mods: &s.alternatives,
                                        fractured: false,
                                        // With the unwanted mod a Magic item is full.
                                        max_mods: (unwanted == 0).then_some(s.mods.len()),
                                    };
                                    self.buttons(ui, &s.item, unwanted, wanted);
                                }
                                Some(_) => {
                                    muted(ui, tr!("overview.not_worth_it"));
                                }
                                None => {}
                            });
                        }
                        ui.end_row();
                    }
                });
        });
    }

    /// Rare items with one fractured mod to buy instead of a base.
    pub fn fractured(&mut self, ui: &mut Ui, starts: &[FracturedStart]) {
        let h = self.header;
        let Some(first) = starts.first() else {
            return;
        };
        // Nobody sells one for less than the cheapest usual price.
        let worth = |price: f64| price >= 1.0;
        style::card(ui, |ui| {
            let base = ordinary_base(h);
            style::title_info(
                ui,
                tr!("overview.fractured"),
                &tr!("overview.fractured_tip", base = base),
            );
            let (rows, rest): (Vec<_>, Vec<_>) =
                starts.iter().partition(|s| worth(s.offers[0].price));
            if rows.is_empty() {
                muted(ui, tr!("overview.fractured_none"));
                return;
            }
            let columns = first.offers.len();
            let gaps = 14.0 * columns as f32;
            let w = ui.available_width() - gaps;
            let cell = 0.76 * w / columns as f32;
            style::table(ui, "fractured", h.overview.expected.to_bits())
                .num_columns(1 + columns)
                .striped(true)
                .spacing([14.0, 6.0])
                .show(ui, |ui| {
                    muted(ui, tr!("overview.fractured_mod"));
                    for (i, o) in first.offers.iter().enumerate() {
                        let head: String = match o.unwanted {
                            0 => tr!("overview.no_other_mod").into(),
                            n if i + 1 == columns => tr!("overview.fractured_full", count = n),
                            n => tr!("overview.fractured_unwanted", count = n),
                        };
                        ui.scope(|ui| {
                            ui.set_width(cell);
                            ui.add(egui::Label::new(style::quiet(RichText::new(head))).wrap());
                        });
                    }
                    ui.end_row();
                    for s in rows {
                        style::wrapped(ui, &s.fractured, 0.22 * w);
                        for (i, o) in s.offers.iter().enumerate() {
                            offer_cell(ui, cell, |ui| {
                                if !worth(o.price) {
                                    muted(ui, tr!("overview.not_worth_it"));
                                    return;
                                }
                                let step = style::action_name(&h.actions[o.action]);
                                limit(ui, o.price, h.divine)
                                    .on_hover_text(tr!("overview.first_step", step = step));
                                let wanted = trade::Wanted {
                                    mods: std::slice::from_ref(&s.alternatives),
                                    fractured: true,
                                    max_mods: (i + 1 < columns).then_some(1 + o.unwanted),
                                };
                                self.buttons(ui, &s.item, o.unwanted, wanted);
                            });
                        }
                        ui.end_row();
                    }
                });
            if !rest.is_empty() {
                let names: Vec<&str> = rest.iter().map(|s| s.fractured.as_str()).collect();
                muted(ui, tr!("overview.fractured_rest", mods = names.join(", ")));
            }
        });
    }
}

/// What a craft usually starts from.
fn ordinary_base(h: &Header) -> &'static str {
    match start_rarity(h.actions.iter().map(String::as_str)) {
        Rarity::Normal => tr!("overview.normal_base"),
        Rarity::Magic => tr!("overview.magic_base"),
        Rarity::Rare => tr!("overview.rare_base"),
    }
}

/// A price with its buttons in a table; the buttons go below the price if there is no room.
fn offer_cell(ui: &mut Ui, width: f32, add: impl FnOnce(&mut Ui)) {
    let add = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing = egui::vec2(5.0, 4.0);
        add(ui);
    };
    if width >= 210.0 {
        ui.horizontal(|ui| {
            ui.set_min_width(width);
            add(ui);
        });
    } else {
        ui.vertical(|ui| {
            ui.set_width(width);
            ui.horizontal_wrapped(add);
        });
    }
}

/// Up to which price an item is worth buying. As wide in every row, so that the buttons after it line
/// up.
fn limit(ui: &mut Ui, price: f64, divine: f64) -> egui::Response {
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    let size = egui::vec2(LIMIT_WIDTH, style::LINE);
    let r = ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.set_min_width(LIMIT_WIDTH);
        icons::price(ui, tr!("overview.below"), price, divine, |t| t)
    });
    if ui.layout().main_wrap() {
        ui.end_row();
    }
    r.inner
}
