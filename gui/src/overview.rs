//! Overview screen: what a solution costs, what to buy, and how the plan works.

mod example;
mod offers;

use crate::craft::{CraftScreen, number_int};
use crate::finish::FinishCard;
use crate::icons;
use crate::plan;
use crate::style::{self, money, muted, number, percent};
use crate::target::base_picker;
use eframe::egui::{self, RichText, Ui};
use example::example;
use offers::{Offers, Start};
use poe_calc::data::{Group, Source};
use poe_calc::problem::{GameData, ItemClass, LOCK, Problem};
use poe_calc::solution::Header;
use poe_calc::tr;
use poe_calc::trade;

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

/// Returns an item if the player wants to start a craft with it. Without `craft`, what depends on
/// the details of the solution is left out.
pub fn ui(
    ui: &mut Ui,
    h: &Header,
    craft: Option<&CraftScreen>,
    finish: &mut FinishCard,
    data: &GameData,
    trade: Trade,
) -> Option<Start> {
    let class = data.class(&h.problem.class).ok();
    let mut offers = Offers::new(h, data, &trade);
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            costs(ui, h, class.is_some_and(|c| no_weights(c, &h.problem)));
            bases(ui, h);
            normal_base(ui, h, data, trade);
            if SHOW_EXAMPLE {
                example(ui, h);
            }
            if let Some(craft) = craft {
                offers.magic(ui, &craft.starts);
                offers.fractured(ui, &craft.fractured);
            }
            // One above the other if there is no room side by side.
            if ui.available_width() < 760.0 {
                style::card(ui, |ui| shopping(ui, h));
                style::card(ui, |ui| discards(ui, h));
            } else {
                ui.columns(2, |cols| {
                    style::card(&mut cols[0], |ui| shopping(ui, h));
                    style::card(&mut cols[1], |ui| discards(ui, h));
                });
            }
            plan::ui(ui, h, craft.map_or(&[], CraftScreen::recipes), class);
            lock_value(ui, h);
            finish.ui(ui, h, data);
            let divine = number(h.divine);
            let source = tr!("overview.prices", source = h.price_label, divine = divine);
            muted(ui, source).on_hover_text(tr!(
                "overview.solver_facts",
                states = number(h.states as f64),
                seconds = format!("{:.0}", h.solve_seconds),
                crafts = number(h.overview.runs as f64)
            ));
        });
    offers.start
}

/// Does the target want a bloodforged mod? Nobody knows how likely those are.
fn no_weights(class: &ItemClass, target: &Problem) -> bool {
    let wanted = |g: &Group| {
        let mut mods = target.lines.iter().flat_map(|l| &l.mods);
        mods.any(|w| w.group == g.name)
    };
    let mut groups = class.pool.groups.iter();
    groups.any(|g| g.source == Source::Bloodforged && wanted(g))
}

/// What an item costs on average, with luck and without.
fn costs(ui: &mut Ui, h: &Header, no_weights: bool) {
    let o = &h.overview;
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
    ui.columns(cards.len(), |cols| {
        for (i, (ui, (name, cost, note))) in cols.iter_mut().zip(cards).enumerate() {
            style::card(ui, |ui| {
                ui.horizontal(|ui| {
                    muted(ui, name).on_hover_text(note);
                    if no_weights && i == 0 {
                        style::warning(ui, tr!("target.no_weights_tip"));
                    }
                });
                icons::price(ui, "", cost, h.divine, |t| t.size(25.0).strong()).on_hover_text(note);
            });
        }
    });
}

/// What to buy for a craft.
fn shopping(ui: &mut Ui, h: &Header) {
    let o = &h.overview;
    style::title_info(ui, tr!("overview.shopping"), tr!("overview.shopping_tip"));
    style::table(ui, "shopping", o.expected.to_bits())
        .num_columns(4)
        .min_col_width(22.0)
        .striped(true)
        .spacing([10.0, 4.0])
        .show(ui, |ui| {
            for p in &o.shopping {
                let cost = p.count * p.price;
                if cost < 0.002 * o.expected && p.count < 1.0 {
                    continue;
                }
                ui.label(number(p.count));
                if icons::icon(ui, &p.item, icons::SMALL).is_none() {
                    ui.label("");
                }
                ui.label(&p.item);
                icons::price(ui, "", cost, h.divine, style::quiet);
                ui.end_row();
            }
        });
}

/// Which items are given up.
fn discards(ui: &mut Ui, h: &Header) {
    let o = &h.overview;
    let tip = tr!("overview.discards_tip", count = number(o.total_discards));
    style::title_info(ui, tr!("overview.discards"), &tip);
    let w = ui.available_width() - 100.0;
    style::table(ui, "discards", o.expected.to_bits())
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
