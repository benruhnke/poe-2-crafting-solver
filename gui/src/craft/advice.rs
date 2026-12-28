//! What to do next: the best action with what can happen, and all others.

use super::{CraftScreen, repeat};
use crate::icons;
use crate::search;
use crate::style::{self, muted, percent};
use eframe::egui::{self, RichText, Ui};
use poe_calc::craft::{Answers, Outcome};
use poe_calc::model::Op;
use poe_calc::problem::Recipe;
use poe_calc::tr;

/// How many results are listed.
const SHOWN: usize = 9;

impl CraftScreen {
    pub(super) fn advice(&mut self, ui: &mut Ui) {
        let Some(action) = self.view.advice.action else {
            self.finished(ui);
            return;
        };
        let bench = self.bench.clone();
        let r = &bench.recipes[action];
        let restart = bench.is_restart(action);
        muted(ui, tr!("craft.best_next_step"));
        self.next_step(ui, r, restart);
        ui.horizontal_wrapped(|ui| self.expected(ui, restart));
        ui.add_space(4.0);
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter))
            && ui.ctx().memory(|m| m.focused().is_none());
        let done = if restart {
            tr!("craft.i_discarded")
        } else {
            tr!("craft.i_did_this")
        };
        if style::main_button(ui, done, true).clicked() || enter {
            self.start(action);
            return;
        }
        let lock = matches!(r.action.op, Op::Lock);
        if lock {
            ui.label(tr!("craft.lock_note"));
            if bench.solution.header.problem.methods.catalysts {
                muted(ui, tr!("craft.lock_catalysts_note"));
            }
        }
        if let Some(r) = &self.view.repeat {
            ui.add_space(4.0);
            ui.label(tr!("craft.repeat_until", times = repeat::average(r)));
            self.ends(ui, "until", &r.ends, false);
        } else if !restart && !lock {
            ui.add_space(4.0);
            self.outcomes(ui);
        }
    }

    fn finished(&mut self, ui: &mut Ui) {
        style::title(ui, tr!("craft.finished"));
        ui.label(tr!("craft.finished_note"));
        if ui.button(tr!("craft.start_new_item")).clicked() {
            let mut actions = 0..self.bench.recipes.len();
            let restart = actions.find(|&a| self.bench.is_restart(a));
            let restart = restart.expect("Restart is always offered");
            self.record(restart, Answers::default());
        }
    }

    /// The action and what it uses.
    fn next_step(&self, ui: &mut Ui, r: &Recipe, restart: bool) {
        let name = if restart {
            tr!("common.discard")
        } else {
            &r.action.name
        };
        ui.horizontal(|ui| {
            // A base has no picture.
            if r.items.iter().any(|i| icons::exists(ui, &i.item)) {
                icons::items(ui, &r.items, 44.0);
            }
            let name = RichText::new(name).size(22.0).strong().color(style::GOLD);
            ui.add(egui::Label::new(name).wrap());
        });
        ui.horizontal_wrapped(|ui| {
            if r.items.is_empty() {
                let price = self.bench.solution.next_base();
                ui.label(tr!("craft.new_base_costs", price = self.money(price)));
                return;
            }
            let items = r.items.iter().map(|i| match i.count {
                0..=1 => i.item.clone(),
                n => format!("{n} x {}", i.item),
            });
            let items = items.collect::<Vec<_>>().join(" + ");
            ui.label(tr!("craft.uses", items = items));
            icons::price(ui, "", r.price(), self.divine, |t| t);
        });
        if !self.view.marks.is_empty() {
            ui.label(tr!("craft.mark", mods = self.view.marks.join("; ")));
        }
    }

    /// The cost and the chance to finish the item.
    fn expected(&self, ui: &mut Ui, restart: bool) {
        let (cost, exact) = (self.view.advice.cost, self.view.advice.exact);
        let label = tr!("craft.expected_cost");
        icons::price(ui, label, cost, self.divine, |t| t.strong());
        ui.add_space(8.0);
        let fresh = self.bench.solution.from_new_base();
        let label = tr!("craft.starting_over");
        icons::price(ui, label, fresh, self.divine, style::quiet);
        if let Some(chance) = self.view.finish.filter(|_| !restart) {
            ui.add_space(8.0);
            ui.label(tr!("craft.finish_chance", chance = percent(chance)))
                .on_hover_text(tr!("craft.finish_tip"));
        } else if !self.bench.solution.header.finish {
            ui.add_space(8.0);
            muted(ui, tr!("craft.finish_chance_missing"));
        }
        if !exact {
            ui.label(RichText::new(tr!("craft.estimate")).color(style::LOW))
                .on_hover_text(tr!("craft.estimate_tip"));
        }
    }

    /// What the best action can do.
    fn outcomes(&self, ui: &mut Ui) {
        let all = &self.view.outcomes;
        let wide = ui.available_width() > 560.0;
        // What the other columns leave.
        let width = ui.available_width() - if wide { 420.0 } else { 220.0 };
        let finish = wide && self.view.finish.is_some();
        let texts: Vec<&str> = all.iter().map(|o| o.text.as_str()).collect();
        style::table(ui, "odds", texts)
            .num_columns(5)
            .striped(true)
            .spacing([14.0, 5.0])
            .show(ui, |ui| {
                muted(ui, tr!("common.chance"));
                muted(ui, tr!("craft.what_can_happen"));
                muted(ui, tr!("craft.cost_then"));
                if finish {
                    muted(ui, tr!("craft.finish_column")).on_hover_text(tr!("craft.finish_tip"));
                }
                if wide {
                    ui.label("");
                }
                ui.end_row();
                for o in all.iter().take(SHOWN) {
                    ui.label(percent(o.chance));
                    ui.scope(|ui| {
                        ui.set_max_width(width.max(110.0));
                        ui.add(egui::Label::new(&o.text).wrap());
                    });
                    icons::price(ui, "", o.cost, self.divine, |t| t);
                    if finish {
                        ui.label(o.finish.map_or(String::new(), percent));
                    }
                    if wide {
                        muted(ui, discard_text(o));
                    }
                    ui.end_row();
                }
            });
        if let Some(rest) = all.get(SHOWN..).filter(|r| !r.is_empty()) {
            let chance: f64 = rest.iter().map(|o| o.chance).sum();
            let text = tr!(
                "craft.rarer_results",
                count = rest.len(),
                chance = percent(chance)
            );
            muted(ui, text);
        }
    }

    /// All other actions.
    pub(super) fn others(&mut self, ui: &mut Ui) {
        let open = egui::CollapsingHeader::new(tr!("craft.something_else"))
            .show(ui, |ui| self.action_list(ui));
        open.header_response.on_hover_text(tr!("craft.actions_tip"));
        if let Some(Some(a)) = open.body_returned {
            self.start(a);
        }
    }

    /// Returns the action that was clicked.
    fn action_list(&mut self, ui: &mut Ui) -> Option<usize> {
        let (bench, item) = (&self.bench, &self.session.item);
        let list = &mut self.view.alternatives;
        let list = list.get_or_insert_with(|| bench.alternatives(item));
        search::field(ui, &mut self.search, tr!("craft.search_action"), 240.0);
        let name = |a: usize| &bench.recipes[a].action.name;
        let found = list
            .iter()
            .filter(|x| search::matches(name(x.0), &self.search));
        let best = self.view.advice.cost;
        let mut chosen = None;
        let names = (ui.available_width() - 350.0).max(160.0);
        egui::ScrollArea::vertical()
            .max_height(320.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                egui::Grid::new("others")
                    .num_columns(4)
                    .striped(true)
                    .spacing([14.0, 4.0])
                    .show(ui, |ui| {
                        for &(a, cost) in found.take(80) {
                            icons::items(ui, &bench.recipes[a].items, icons::SMALL);
                            if action_button(ui, name(a), names) {
                                chosen = Some(a);
                            }
                            icons::price(ui, "", cost, self.divine, |t| t);
                            let more = cost - best;
                            if more < 0.01 * best.max(1.0) {
                                muted(ui, tr!("craft.as_good"));
                            } else {
                                icons::price(ui, "+", more, self.divine, style::quiet);
                            }
                            ui.end_row();
                        }
                    });
            });
        chosen
    }
}

/// Whether the item is given up after this result.
fn discard_text(o: &Outcome) -> &'static str {
    match o.discard {
        x if x > 0.999 => tr!("craft.discard"),
        x if x > 0.5 => tr!("craft.mostly_discard"),
        x if x > 0.001 => tr!("craft.sometimes_discard"),
        _ => "",
    }
}

/// Button to use an action. Long names wrap at this width. True if clicked.
pub(super) fn action_button(ui: &mut Ui, name: &str, width: f32) -> bool {
    ui.scope(|ui| {
        ui.set_max_width(width);
        ui.add(egui::Button::new(style::action_name(name)).wrap())
            .clicked()
    })
    .inner
}
