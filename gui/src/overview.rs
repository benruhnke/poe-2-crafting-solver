//! Overview screen: what a solution costs, what to buy, and how the plan works.

use crate::craft::{number_int, worth_buying};
use crate::finish::FinishCard;
use crate::icons;
use crate::style::{self, money, muted, number, percent};
use crate::target::base_picker;
use eframe::egui::{self, RichText, Ui};
use poe_calc::craft::{FracturedStart, Item, MagicStart};
use poe_calc::data::{Group, Source};
use poe_calc::model::Rarity;
use poe_calc::problem::{GameData, LOCK, Problem, Recipe, start_rarity};
use poe_calc::solution::Header;
use poe_calc::tr;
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
    /// The chosen base; the player can change it to another one of `bases`.
    pub base: &'a mut Option<String>,
    /// The bases that share the solution.
    pub bases: &'a [Option<String>],
    /// What is typed into the search field for the bases.
    pub typed: &'a mut String,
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
    trade: Trade,
) -> Option<Start> {
    let mut start = None;
    // A change counts from the next frame on.
    let base = trade.base.clone();
    let league = trade.league;
    let search = |wanted: &trade::Wanted| {
        let problem = Problem {
            base: base.clone(),
            ..h.problem.clone()
        };
        trade::link(data.class(&problem.class)?, &problem, wanted, league)
    };
    let search = |ui: &mut Ui, wanted: trade::Wanted| {
        trade_button(ui, true, league, search(&wanted));
    };
    let (o, div) = (&h.overview, h.divine);
    let no_weights = data.class(&h.problem.class).is_ok_and(|class| {
        let wanted = |g: &Group| {
            let mut mods = h.problem.lines.iter().flat_map(|l| &l.mods);
            mods.any(|w| w.group == g.name)
        };
        let mut groups = class.pool.groups.iter();
        groups.any(|g| g.source == Source::Bloodforged && wanted(g))
    });
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.columns(4, |cols| {
                let cards = [
                    (
                        tr!("overview.average"),
                        o.expected,
                        tr!("overview.average_note"),
                    ),
                    (tr!("overview.lucky"), o.p10, tr!("overview.lucky_note")),
                    (
                        tr!("overview.median"),
                        o.median,
                        tr!("overview.median_note"),
                    ),
                    (tr!("overview.unlucky"), o.p90, tr!("overview.unlucky_note")),
                ];
                for (i, (ui, (name, cost, note))) in cols.iter_mut().zip(cards).enumerate() {
                    style::card(ui, |ui| {
                        ui.horizontal(|ui| {
                            muted(ui, name).on_hover_text(note);
                            if no_weights && i == 0 {
                                style::warning(ui, tr!("target.no_weights_tip"));
                            }
                        });
                        icons::price(ui, "", cost, div, |t| t.size(25.0).strong())
                            .on_hover_text(note);
                    });
                }
            });
            bases(ui, h);
            normal_base(ui, h, data, trade);
            if SHOW_EXAMPLE {
                example(ui, h);
            }
            magic_starts(ui, h, starts, &search, &mut start);
            fractured_starts(ui, h, fractured, &search, &mut start);
            let shopping = |ui: &mut Ui| {
                style::card(ui, |ui| {
                    style::title_info(ui, tr!("overview.shopping"), tr!("overview.shopping_tip"));
                    style::table(ui, "shopping", h.overview.expected.to_bits())
                        .num_columns(4)
                        .min_col_width(22.0)
                        .striped(true)
                        .spacing([10.0, 4.0])
                        .show(ui, |ui| {
                            for p in o.shopping.iter().filter(|p| {
                                p.count * p.price >= 0.002 * o.expected || p.count >= 1.0
                            }) {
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
                    let tip = tr!("overview.discards_tip", count = number(o.total_discards));
                    style::title_info(ui, tr!("overview.discards"), &tip);
                    let w = ui.available_width() - 100.0;
                    style::table(ui, "discards", h.overview.expected.to_bits())
                        .num_columns(2)
                        .striped(true)
                        .spacing([14.0, 5.0])
                        .show(ui, |ui| {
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
                style::title_info(ui, tr!("overview.progress"), tr!("overview.progress_tip"));
                let total = o.stages.len();
                for s in &o.stages {
                    let share = 100.0 * s.spend / o.expected;
                    let head = tr!(
                        "overview.progress_stage",
                        done = s.done,
                        total = total,
                        spent = money(s.spend, div),
                        share = format!("{:.0}", share),
                        discarded = number(s.discards)
                    );
                    egui::CollapsingHeader::new(RichText::new(head).strong())
                        .id_salt(s.done)
                        .default_open(share >= 25.0)
                        .show(ui, |ui| {
                            let w = ui.available_width() - 320.0;
                            style::table(ui, ("stage", s.done), h.overview.expected.to_bits())
                                .num_columns(5)
                                .striped(true)
                                .spacing([14.0, 5.0])
                                .show(ui, |ui| {
                                    for t in [
                                        tr!("overview.progress_times"),
                                        tr!("overview.item"),
                                        "",
                                        tr!("overview.do_this"),
                                        tr!("overview.progress_spent"),
                                    ] {
                                        muted(ui, t);
                                    }
                                    ui.end_row();
                                    for x in s.situations.iter().take(12) {
                                        ui.label(number(x.uses));
                                        wrapped(ui, &x.item, 0.6 * w);
                                        let recipe =
                                            recipes.iter().find(|r| r.action.name == x.action);
                                        icons::items(
                                            ui,
                                            recipe.map_or(&[], |r| &r.items),
                                            icons::SMALL,
                                        );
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
            muted(
                ui,
                tr!(
                    "overview.prices",
                    source = h.price_label,
                    divine = number(div)
                ),
            )
            .on_hover_text(tr!(
                "overview.solver_facts",
                states = number(h.states as f64),
                seconds = format!("{:.0}", h.solve_seconds),
                crafts = number(o.runs as f64)
            ));
        });
    start
}

/// The base that a craft normally starts with: another choice with the same solution, and a search
/// for it.
fn normal_base(ui: &mut Ui, h: &Header, data: &GameData, trade: Trade) {
    let Ok(class) = data.class(&h.problem.class) else {
        return;
    };
    style::row(ui, |ui| {
        ui.label(tr!("overview.base"));
        if trade.bases.len() > 1 && !class.is_jewel() {
            base_picker(ui, class, Some(trade.bases), trade.typed, trade.base);
        } else {
            ui.label(trade.base.as_ref().unwrap_or(&class.name));
        }
        let problem = Problem {
            base: trade.base.clone(),
            ..h.problem.clone()
        };
        let link = trade::base_link(class, &problem, trade.league);
        trade_button(ui, false, trade.league, link);
    });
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
        ui.label(tr!(
            "overview.bases_needed",
            average = average,
            enough = enough
        ))
        .on_hover_text(tr!("overview.bases_needed_tip", enough = enough));
        match (&h.problem.rising, need.too_few) {
            (Some(r), Some(chance)) => {
                let market = number_int(r.market as usize);
                let color = if chance >= 0.1 {
                    style::LOW
                } else {
                    style::MUTED
                };
                let text = tr!(
                    "overview.bases_short",
                    chance = percent(chance),
                    market = market
                );
                ui.label(RichText::new(text).color(color))
                    .on_hover_text(tr!("overview.bases_short_tip"));
            }
            _ if need.average >= 10.0 => style::info(ui, tr!("overview.bases_fixed_price_tip")),
            _ => {}
        }
    });
}

/// Hidden for now: it didn't help much (Ben, 2026-12-26).
const SHOW_EXAMPLE: bool = false;

/// The last item of a typical craft, step by step.
fn example(ui: &mut Ui, h: &Header) {
    style::card(ui, |ui| {
        style::title_info(ui, tr!("overview.example"), tr!("overview.example_tip"));
        let w = ui.available_width() - 300.0;
        style::table(ui, "example", h.overview.expected.to_bits())
            .num_columns(5)
            .striped(true)
            .spacing([14.0, 6.0])
            .show(ui, |ui| {
                for t in [
                    "",
                    tr!("overview.item"),
                    tr!("overview.do_this"),
                    tr!("overview.goes_this_way"),
                    tr!("common.cost_to_finish"),
                ] {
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
                ui.label(
                    RichText::new(tr!("overview.finished"))
                        .strong()
                        .color(style::GOOD),
                );
                ui.end_row();
            });
    });
}

/// What a craft usually starts from.
fn ordinary_base(h: &Header) -> &'static str {
    match start_rarity(h.actions.iter().map(String::as_str)) {
        Rarity::Normal => tr!("overview.normal_base"),
        Rarity::Magic => tr!("overview.magic_base"),
        Rarity::Rare => tr!("overview.rare_base"),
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
                    wrapped(ui, &s.mods.join(tr!("overview.and")), w);
                    let prices = [Some(s.price), s.price_with_unwanted];
                    for (unwanted, price) in prices.into_iter().enumerate() {
                        offer_cell(ui, cell, |ui| match price {
                            Some(x) if x >= 0.1 => {
                                icons::price(ui, tr!("overview.below"), x, h.divine, |t| t);
                                below_price(ui);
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

/// What Hinekora's Lock is worth for this target.
fn lock_value(ui: &mut Ui, h: &Header) {
    let Some(l) = &h.overview.lock else { return };
    let money = |x: f64| money(x, h.divine);
    style::card(ui, |ui| {
        ui.horizontal(|ui| {
            icons::icon(ui, LOCK, 28.0);
            style::title_info(
                ui,
                tr!("overview.lock"),
                &tr!("overview.lock_tip", action = l.action, item = l.item),
            );
        });
        // It can save at most what the whole item costs.
        if h.overview.expected <= l.price {
            ui.label(tr!(
                "overview.lock_too_expensive",
                price = money(l.price),
                cost = money(h.overview.expected)
            ));
            return;
        }
        let verdict = if l.price < l.limit {
            tr!("overview.lock_yes")
        } else {
            tr!("overview.lock_no")
        };
        ui.label(tr!(
            "overview.lock_price",
            verdict = verdict,
            price = money(l.price),
            limit = money(l.limit)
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
            tr!("overview.fractured"),
            &tr!("overview.fractured_tip", base = base),
        );
        let (rows, rest): (Vec<_>, Vec<_>) = starts.iter().partition(|s| worth(s.offers[0].price));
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
                    wrapped(ui, &s.fractured, 0.22 * w);
                    for (i, o) in s.offers.iter().enumerate() {
                        offer_cell(ui, cell, |ui| {
                            if !worth(o.price) {
                                muted(ui, tr!("overview.not_worth_it"));
                                return;
                            }
                            let step = style::action_name(&h.actions[o.action]);
                            icons::price(ui, tr!("overview.below"), o.price, h.divine, |t| t)
                                .on_hover_text(tr!("overview.first_step", step = step));
                            below_price(ui);
                            start_button(ui, &s.item, o.unwanted, start);
                            let wanted = trade::Wanted {
                                mods: std::slice::from_ref(&s.alternatives),
                                fractured: true,
                                max_mods: (i + 1 < columns).then_some(1 + o.unwanted),
                            };
                            search(ui, wanted);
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

fn below_price(ui: &mut Ui) {
    if ui.layout().main_wrap() {
        ui.end_row();
    }
}

fn start_button(ui: &mut Ui, item: &Item, unwanted: usize, start: &mut Option<Start>) {
    let tip = tr!("overview.start_tip");
    if ui
        .add(style::small_button(tr!("overview.start")))
        .on_hover_text(tip)
        .clicked()
    {
        *start = Some(Start {
            item: item.clone(),
            unwanted,
        });
    }
}

/// Opens a search in the browser.
pub fn trade_button(ui: &mut Ui, small: bool, league: &str, link: Result<String, String>) {
    let button = ui.add_enabled(
        link.is_ok(),
        if small {
            style::small_button(tr!("overview.trade"))
        } else {
            egui::Button::new(tr!("overview.trade"))
        },
    );
    match link {
        Ok(url) => {
            let tip = tr!("overview.trade_tip", league = league);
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
