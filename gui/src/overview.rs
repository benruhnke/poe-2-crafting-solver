//! Overview screen: what a solution costs, what to buy, and how the plan works.

use crate::craft::{number_int, worth_buying};
use crate::finish::FinishCard;
use crate::icons;
use crate::style::{self, money, muted, number, percent};
use eframe::egui::{self, RichText, Ui};
use poe_calc::craft::{FracturedStart, Item, MagicStart};
use poe_calc::model::Rarity;
use poe_calc::problem::{GameData, LOCK, Problem, Recipe, start_rarity};
use poe_calc::solution::Header;
use poe_calc::trade;

/// An item from the tables, to start a craft with.
pub struct Start {
    pub item: Item,
    /// How many unwanted mods it has besides.
    pub unwanted: usize,
}

/// What a search on the trade site needs besides the solution.
pub struct Trade<'a> {
    pub league: &'a str,
    pub base: Option<&'a String>,
}

/// Returns an item if the player wants to start a craft with it.
#[allow(clippy::too_many_arguments)]
pub fn ui(
    ui: &mut Ui,
    h: &Header,
    recipes: &[Recipe],
    starts: &[MagicStart],
    fractured: &[FracturedStart],
    finish: &mut FinishCard,
    data: &GameData,
    trade: &Trade,
) -> Option<Start> {
    let mut start = None;
    let search = |wanted: &trade::Wanted| {
        let problem = Problem {
            base: trade.base.cloned(),
            ..h.problem.clone()
        };
        trade::link(data.class(&problem.class)?, &problem, wanted, trade.league)
    };
    let search = |ui: &mut Ui, wanted: trade::Wanted| {
        trade_button(ui, trade.league, search(&wanted));
    };
    let (o, div) = (&h.overview, h.divine);
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.columns(4, |cols| {
            let cards = [
                ("Average cost", o.expected, "Per finished item"),
                ("Lucky (1 in 10)", o.p10, "1 in 10 finished items costs this or less"),
                ("Typical (median)", o.median, "Half of all finished items cost less"),
                ("Unlucky (1 in 10)", o.p90, "1 in 10 finished items costs this or more"),
            ];
            for (ui, (name, cost, note)) in cols.iter_mut().zip(cards) {
                style::card(ui, |ui| {
                    muted(ui, name).on_hover_text(note);
                    icons::price(ui, "", cost, div, |t| t.size(25.0).strong()).on_hover_text(note);
                });
            }
        });
        bases(ui, h);
        if SHOW_EXAMPLE {
            example(ui, h);
        }
        magic_starts(ui, h, starts, &search, &mut start);
        fractured_starts(ui, h, fractured, &search, &mut start);
        let shopping = |ui: &mut Ui| {
            style::card(ui, |ui| {
                style::title_info(ui, "Shopping list", "Average per finished item");
                egui::Grid::new("shopping").num_columns(4).min_col_width(22.0).striped(true).spacing([10.0, 4.0]).show(ui, |ui| {
                    for p in o.shopping.iter().filter(|p| p.count * p.price >= 0.002 * o.expected || p.count >= 1.0) {
                        ui.label(number(p.count));
                        if icons::icon(ui, &p.item, icons::SMALL).is_none() {
                            ui.label("");
                        }
                        ui.label(&p.item);
                        icons::price(ui, "", p.count * p.price, div, style::quiet);
                        ui.end_row();
                    }
                });
            });
        };
        let discards = |ui: &mut Ui| {
            style::card(ui, |ui| {
                let tip = format!("{} items per finished one. Some may be worth selling.", number(o.total_discards));
                style::title_info(ui, "What you throw away", &tip);
                let w = ui.available_width() - 100.0;
                egui::Grid::new("discards").num_columns(2).striped(true).spacing([14.0, 5.0]).show(ui, |ui| {
                    for (what, n) in o.discards.iter().filter(|d| d.1 >= 0.01) {
                        ui.label(number(*n));
                        wrapped(ui, what, w);
                        ui.end_row();
                    }
                });
            });
        };
        // One above the other if there is no room side by side.
        if ui.available_width() < 760.0 {
            shopping(ui);
            discards(ui);
        } else {
            ui.columns(2, |cols| {
                shopping(&mut cols[0]);
                discards(&mut cols[1]);
            });
        }
        style::card(ui, |ui| {
            style::title_info(ui, "The plan by progress", "What the best plan does most, grouped by how many of the wanted mods the item has. Counts are per finished item.");
            let total = o.stages.len();
            for s in &o.stages {
                let share = 100.0 * s.spend / o.expected;
                let head = format!("{} of {total} wanted mods:  {} spent ({share:.0}%), {} items discarded", s.done, money(s.spend, div), number(s.discards));
                egui::CollapsingHeader::new(RichText::new(head).strong()).id_salt(s.done).default_open(share >= 25.0).show(ui, |ui| {
                    let w = ui.available_width() - 320.0;
                    egui::Grid::new(("stage", s.done)).num_columns(5).striped(true).spacing([14.0, 5.0]).show(ui, |ui| {
                        for t in ["Times", "Item", "", "Do this", "Spent"] {
                            muted(ui, t);
                        }
                        ui.end_row();
                        for x in s.situations.iter().take(12) {
                            ui.label(number(x.uses));
                            wrapped(ui, &x.item, 0.6 * w);
                            let recipe = recipes.iter().find(|r| r.action.name == x.action);
                            icons::items(ui, recipe.map_or(&[], |r| &r.items), icons::SMALL);
                            wrapped(ui, style::action_name(&x.action), 0.4 * w);
                            icons::price(ui, "", x.spend, div, style::quiet);
                            ui.end_row();
                        }
                    });
                });
            }
        });
        lock_value(ui, h);
        finish.ui(ui, h, data);
        muted(ui, format!("Prices: {}, 1 Div = {} Ex", h.price_label, number(div))).on_hover_text(
            format!("{} item states, solved in {:.0} s, {} simulated crafts", number(h.states as f64), h.solve_seconds, number(o.runs as f64)),
        );
    });
    start
}

/// How many bases to expect.
fn bases(ui: &mut Ui, h: &Header) {
    let need = h.need();
    ui.horizontal_wrapped(|ui| {
        let average = if need.average < 10.0 {
            number(need.average)
        } else {
            number_int(need.average.round() as usize)
        };
        let enough = number_int(need.enough);
        ui.label(format!("Bases needed: {average} on average, {enough} with bad luck"))
            .on_hover_text(format!("{enough} bases are enough for 9 of 10 finished items"));
        match (&h.problem.rising, need.too_few) {
            (Some(r), Some(chance)) => {
                let market = number_int(r.market as usize);
                let color = if chance >= 0.1 { style::LOW } else { style::MUTED };
                let text = format!("{} chance to need more than the {market} on the market", percent(chance));
                ui.label(RichText::new(text).color(color))
                    .on_hover_text("The solver assumes that new ones appear for the price of the last one.");
            }
            _ if need.average >= 10.0 => style::info(
                ui,
                "The costs assume that every base has the same price. If it rises while you buy, turn on \"The price rises\" on the Target page.",
            ),
            _ => {}
        }
    });
}

/// Hidden for now: it didn't help much (Ben, 2026-12-26).
const SHOW_EXAMPLE: bool = false;

/// The last item of a typical craft, step by step.
fn example(ui: &mut Ui, h: &Header) {
    style::card(ui, |ui| {
        style::title_info(
            ui,
            "How one item gets made",
            "The last item of a typical craft, without its detours. Steps with a small chance work after many failed tries.",
        );
        let w = ui.available_width() - 300.0;
        egui::Grid::new("example")
            .num_columns(5)
            .striped(true)
            .spacing([14.0, 6.0])
            .show(ui, |ui| {
                for t in ["", "Item", "Do this", "Goes this way", "Cost to finish"] {
                    muted(ui, t);
                }
                ui.end_row();
                for (i, s) in h.overview.example.iter().enumerate() {
                    muted(ui, format!("{}", i + 1));
                    wrapped(ui, &s.item, 0.6 * w);
                    ui.scope(|ui| {
                        ui.visuals_mut().override_text_color = Some(style::GOLD);
                        wrapped(ui, style::action_name(&s.action), 0.4 * w);
                    });
                    ui.label(percent(s.chance));
                    ui.label(money(s.remaining, h.divine));
                    ui.end_row();
                }
                ui.label("");
                ui.label(RichText::new("Finished").strong().color(style::GOOD));
                ui.end_row();
            });
    });
}

/// What a craft usually starts from.
fn ordinary_base(h: &Header) -> &'static str {
    match start_rarity(h.actions.iter().map(String::as_str)) {
        Rarity::Normal => "a Normal base",
        Rarity::Magic => "any Magic one",
        Rarity::Rare => "any Rare one",
    }
}

/// Magic items to buy instead of the usual base.
fn magic_starts(
    ui: &mut Ui,
    h: &Header,
    starts: &[MagicStart],
    search: &dyn Fn(&mut Ui, trade::Wanted),
    start: &mut Option<Start>,
) {
    if !starts.iter().any(worth_buying) {
        return;
    }
    style::card(ui, |ui| {
        style::title_info(
            ui,
            "Magic items worth buying",
            &format!(
                "Below these prices, starting from the bought Magic item is cheaper on average than starting from {}.",
                ordinary_base(h)
            ),
        );
        let w = ui.available_width() - 500.0;
        egui::Grid::new("starts")
            .num_columns(3)
            .striped(true)
            .spacing([14.0, 5.0])
            .show(ui, |ui| {
                for t in ["Magic item with", "No other mod", "With an unwanted mod"] {
                    muted(ui, t);
                }
                ui.end_row();
                for s in starts.iter().filter(|s| worth_buying(s)) {
                    wrapped(ui, &s.mods.join(" and "), w);
                    let prices = [Some(s.price), s.price_with_unwanted];
                    for (unwanted, price) in prices.into_iter().enumerate() {
                        ui.horizontal(|ui| match price {
                            Some(x) if x >= 0.1 => {
                                icons::price(ui, "below ", x, h.divine, |t| t);
                                start_button(ui, &s.item, unwanted, start);
                                let wanted = trade::Wanted {
                                    mods: &s.alternatives,
                                    fractured: false,
                                    // With the unwanted mod a Magic item is full.
                                    max_mods: (unwanted == 0).then_some(s.mods.len()),
                                };
                                search(ui, wanted);
                            }
                            Some(_) => {
                                muted(ui, "not worth it");
                            }
                            None => {}
                        });
                    }
                    ui.end_row();
                }
            });
    });
}

/// What Hinekora's Lock is worth for this target.
fn lock_value(ui: &mut Ui, h: &Header) {
    let Some(l) = &h.overview.lock else { return };
    let money = |x: f64| money(x, h.divine);
    style::card(ui, |ui| {
        ui.horizontal(|ui| {
            icons::icon(ui, LOCK, 28.0);
            style::title_info(
                ui,
                "Is Hinekora's Lock worth it while crafting?",
                &format!("Most useful for {} on: {}", l.action, l.item),
            );
        });
        // It can save at most what the whole item costs.
        if h.overview.expected <= l.price {
            ui.label(format!(
                "No. A Lock costs {}, more than making the whole item ({}). It is never worth it for items cheaper than the Lock itself.",
                money(l.price),
                money(h.overview.expected)
            ));
            return;
        }
        let verdict = if l.price < l.limit {
            "Yes: allow it in the methods and solve again."
        } else {
            "No."
        };
        ui.label(format!(
            "{verdict} It costs {} now, and starts to help below {}.",
            money(l.price),
            money(l.limit)
        ));
    });
}

/// Rare items with one fractured mod to buy instead of a base.
fn fractured_starts(
    ui: &mut Ui,
    h: &Header,
    starts: &[FracturedStart],
    search: &dyn Fn(&mut Ui, trade::Wanted),
    start: &mut Option<Start>,
) {
    let Some(first) = starts.first() else {
        return;
    };
    // Nobody sells one for less than the cheapest usual price.
    let worth = |price: f64| price >= 1.0;
    style::card(ui, |ui| {
        let base = ordinary_base(h);
        style::title_info(
            ui,
            "Fractured items worth buying",
            &format!(
                "Below these prices, starting from a Rare item with this one mod fractured is cheaper on average than starting from {base}. They already count what it costs to deal with unwanted mods. Hover over a price for the best first step.\n\nDoes the item have more of the wanted mods? Enter it in Craft along with \"Set item...\" to see what it is worth."
            ),
        );
        let (rows, rest): (Vec<_>, Vec<_>) = starts.iter().partition(|s| worth(s.offers[0].price));
        if rows.is_empty() {
            muted(ui, "None for this target");
            return;
        }
        let columns = first.offers.len();
        let gaps = 14.0 * columns as f32;
        let w = ui.available_width() - gaps;
        let cell = 0.7 * w / columns as f32;
        egui::Grid::new("fractured")
            .num_columns(1 + columns)
            .striped(true)
            .spacing([14.0, 6.0])
            .show(ui, |ui| {
                muted(ui, "Fractured mod");
                for (i, o) in first.offers.iter().enumerate() {
                    let head: String = match o.unwanted {
                        0 => "No other mod".into(),
                        n if i + 1 == columns => format!("Full ({n} unwanted mods)"),
                        n => format!("{n} unwanted mods"),
                    };
                    ui.scope(|ui| {
                        ui.set_width(cell);
                        ui.add(egui::Label::new(style::quiet(RichText::new(head))).wrap());
                    });
                }
                ui.end_row();
                for s in rows {
                    wrapped(ui, &s.fractured, 0.28 * w);
                    for (i, o) in s.offers.iter().enumerate() {
                        ui.vertical(|ui| {
                            ui.set_width(cell);
                            if !worth(o.price) {
                                muted(ui, "not worth it");
                                return;
                            }
                            let step = style::action_name(&h.actions[o.action]);
                            ui.horizontal_wrapped(|ui| {
                                icons::price(ui, "below ", o.price, h.divine, |t| t)
                                    .on_hover_text(format!("First step: {step}"));
                                start_button(ui, &s.item, o.unwanted, start);
                                let wanted = trade::Wanted {
                                    mods: std::slice::from_ref(&s.alternatives),
                                    fractured: true,
                                    max_mods: (i + 1 < columns).then_some(1 + o.unwanted),
                                };
                                search(ui, wanted);
                            });
                        });
                    }
                    ui.end_row();
                }
            });
        if !rest.is_empty() {
            let names: Vec<&str> = rest.iter().map(|s| s.fractured.as_str()).collect();
            muted(ui, format!("Not worth it: {}", names.join(", ")));
        }
    });
}

fn start_button(ui: &mut Ui, item: &Item, unwanted: usize, start: &mut Option<Start>) {
    let tip =
        "Start a craft with this item. You can first enter what you paid and correct its mods.";
    if ui.small_button("Start").on_hover_text(tip).clicked() {
        *start = Some(Start {
            item: item.clone(),
            unwanted,
        });
    }
}

/// Opens a search in the browser.
fn trade_button(ui: &mut Ui, league: &str, link: Result<String, String>) {
    let button = ui.add_enabled(link.is_ok(), egui::Button::new("Trade").small());
    match link {
        Ok(url) => {
            let tip = format!(
                "Search for such items on the trade site, cheapest first ({league}). Buy one only below the price on the left."
            );
            if button.on_hover_text(tip).clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
            }
        }
        Err(e) => {
            button.on_disabled_hover_text(e);
        }
    }
}

/// Text that wraps inside a grid cell of this width.
fn wrapped(ui: &mut Ui, text: &str, width: f32) {
    ui.scope(|ui| {
        ui.set_width(width);
        ui.add(egui::Label::new(text).wrap());
    });
}
