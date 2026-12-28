//! Asks what an action did to the item.

use super::{CraftScreen, mods::AddOption, mods::mod_rows};
use crate::search;
use crate::style::{self, muted, percent};
use eframe::egui::{self, RichText, Ui};
use poe_calc::craft::{Answers, Bench, ItemMod, Kind, Reveal, SideRef, Step, side_name};
use poe_calc::data::Side;
use poe_calc::tr;

/// Action being recorded, the answers so far, and the current question.
pub(super) struct Pending {
    pub action: usize,
    pub answers: Answers,
    pub step: Step,
    /// Options of an Add question.
    options: Vec<AddOption>,
}

impl CraftScreen {
    /// Ask the next question about an action.
    pub(super) fn ask(&mut self, action: usize, answers: Answers, step: Step) {
        let mut options = Vec::new();
        if let Step::Add {
            options: list,
            reveal,
            ..
        } = &step
        {
            for c in list {
                let mut a = answers.clone();
                a.added.push(c.new);
                let cost = match self.bench.step(&self.session.item, action, &a) {
                    Step::Done(x) => Some(self.bench.advise(&x).cost),
                    _ => None,
                };
                options.push(AddOption {
                    new: c.new,
                    chance: c.chance,
                    cost,
                });
            }
            if reveal.is_some() {
                // Best option first; of equally good ones a desecration-only mod, because that is
                // what the solver assumes.
                let key = |o: &AddOption| {
                    let special = matches!(o.new.kind, Kind::Special(_));
                    o.cost.unwrap_or(f64::INFINITY) * if special { 0.99 } else { 1.0 }
                };
                options.sort_by(|a, b| key(a).total_cmp(&key(b)));
            }
        }
        self.search.clear();
        self.view.pending = Some(Pending {
            action,
            answers,
            step,
            options,
        });
    }

    pub(super) fn question(&mut self, ui: &mut Ui) {
        let Some(p) = &self.view.pending else { return };
        let name = &self.bench.recipes[p.action].action.name;
        ui.horizontal(|ui| muted(ui, tr!("craft.after", action = name)));
        let mut chosen = None;
        match &p.step {
            // Answered with the mods of the item above.
            Step::Pick { question, from } => {
                style::title(ui, question);
                let hint = if from.is_empty() {
                    tr!("craft.no_mod_fits")
                } else {
                    tr!("craft.click_mod")
                };
                muted(ui, hint);
            }
            Step::Add {
                question, reveal, ..
            } => {
                style::title(ui, question);
                if let Some(r) = reveal {
                    self.reveal_rules(ui, r);
                }
                let (bench, search) = (&self.bench, &mut self.search);
                chosen = new_mod(ui, bench, self.divine, &p.options, search);
            }
            Step::Done(_) => {}
        }
        ui.add_space(4.0);
        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if ui.button(tr!("common.cancel")).clicked() || escape {
            self.view.pending = None;
        } else if chosen.is_some() {
            let (action, mut answers) = (p.action, p.answers.clone());
            answers.added.extend(chosen);
            self.record(action, answers);
        }
    }

    /// Which option to take at the Well of Souls.
    fn reveal_rules(&self, ui: &mut Ui, r: &Reveal) {
        ui.label(tr!("craft.reveal_rule"));
        let sides = [tr!("common.prefixes"), tr!("common.suffixes")];
        for (limit, side) in r.reroll_above.iter().zip(sides) {
            if let Some(x) = limit {
                ui.label(tr!("craft.echoes_rule", side = side, cost = self.money(*x)));
            }
        }
    }
}

/// Which mod appeared?
fn new_mod(
    ui: &mut Ui,
    b: &Bench,
    divine: f64,
    options: &[AddOption],
    search: &mut String,
) -> Option<ItemMod> {
    // The rest is unwanted: which one hardly matters, so one click per side is enough. Too low
    // tiers of wanted mods are not among them, because they block those mods.
    let (listed, rest): (Vec<&AddOption>, Vec<&AddOption>) = options.iter().partition(|o| {
        let k = o.new.kind;
        b.wanted(k).is_some() || b.blocks(k) || matches!(k, Kind::Special(_) | Kind::Mark(_))
    });
    let wanted = mod_rows(ui, b, divine, "wanted", listed.into_iter());
    let other = style::row_wrapped(ui, |ui| any_other(ui, b, &rest));
    let mut chosen = wanted.or(other);
    if !rest.is_empty() {
        let exact = egui::CollapsingHeader::new(tr!("craft.exact_other_mod")).show(ui, |ui| {
            search::field(ui, search, tr!("craft.search_other_mod"), 240.0);
            let found = |o: &&AddOption| search::matches(&b.mod_text(o.new.kind), search);
            let found = rest.iter().copied().filter(found);
            mod_rows(ui, b, divine, "unwanted", found)
        });
        chosen = chosen.or(exact.body_returned.flatten());
        let tip = tr!("craft.exact_other_mod_tip");
        exact.header_response.on_hover_text(tip);
    }
    chosen
}

/// One button per side for all unwanted mods.
fn any_other(ui: &mut Ui, b: &Bench, unwanted: &[&AddOption]) -> Option<ItemMod> {
    let mut chosen = None;
    for side in [Side::Prefix, Side::Suffix] {
        let here = || unwanted.iter().filter(|o| b.side(o.new.kind) == side);
        let Some(first) = here().next() else { continue };
        let chance: f64 = here().filter_map(|o| o.chance).sum();
        let odds = if chance > 0.0 {
            format!(" ({})", percent(chance))
        } else {
            String::new()
        };
        let text = tr!("craft.any_other", side = side_name(side), odds = odds);
        let button = ui.button(RichText::new(text).strong());
        if button.on_hover_text(tr!("craft.blocking_tip")).clicked() {
            chosen = Some(ItemMod {
                kind: Kind::Other(SideRef::from(side)),
                ..first.new
            });
        }
    }
    chosen
}
