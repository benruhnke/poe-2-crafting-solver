//! The item as it is now.

use super::{CraftScreen, mods::mod_label};
use crate::icons;
use crate::paste;
use crate::solutions::base_name;
use crate::style::{self, muted};
use eframe::egui::{self, Color32, RichText, Ui};
use poe_calc::craft::{Item, ItemRarity, Step, side_name};
use poe_calc::data::Side;
use poe_calc::model::{ALDUR_RUNE, Op, POOL_RUNE, SUFFIX_RUNE};
use poe_calc::tr;

impl CraftScreen {
    pub(super) fn item(&mut self, ui: &mut Ui) {
        let item = self.session.item.clone();
        style::row(ui, |ui| self.item_head(ui, &item));
        let mut clicked = None;
        for side in [Side::Prefix, Side::Suffix] {
            let mods = 0..item.mods.len();
            let here = mods.filter(|&i| self.bench.side(item.mods[i].kind) == side);
            let mut count = 0;
            for i in here {
                count += 1;
                ui.horizontal(|ui| {
                    side_label(ui, side);
                    if self.item_mod(ui, &item, i) {
                        clicked = Some(i);
                    }
                });
            }
            let room = self
                .bench
                .capacity(item.rarity, side, item.runes, &item.mods);
            for _ in count..room {
                ui.horizontal(|ui| {
                    side_label(ui, side);
                    let text = RichText::new(tr!("craft.empty_slot")).italics();
                    ui.label(text.color(Color32::from_rgb(105, 100, 95)));
                });
            }
        }
        self.item_notes(ui, &item);
        if let (Some(i), Some(p)) = (clicked, &self.view.pending) {
            let (action, mut answers) = (p.action, p.answers.clone());
            answers.picked.push(i);
            self.record(action, answers);
        }
    }

    /// Its name, and the buttons to enter another one.
    fn item_head(&mut self, ui: &mut Ui, item: &Item) {
        let color = match item.rarity {
            ItemRarity::Normal => Color32::WHITE,
            ItemRarity::Magic => style::MAGIC,
            ItemRarity::Rare => style::RARE,
        };
        let problem = &self.bench.solution.header.problem;
        let base = base_name(&self.bench.class, problem);
        let next =
            item.rarity == ItemRarity::Normal && self.bench.start_rarity() != ItemRarity::Normal;
        let name = if next {
            tr!("craft.next_base", base = base)
        } else {
            format!("{:?} {base}", item.rarity)
        };
        ui.label(RichText::new(name).size(19.0).strong().color(color));
        if !self.bench.class.is_jewel() {
            muted(ui, tr!("craft.item_level", level = problem.ilvl));
        }
        style::from_right(ui, |ui| {
            if self.view.pending.is_some() {
                return;
            }
            let set = ui.button(tr!("craft.set_item"));
            if set.on_hover_text(tr!("craft.set_item_tip")).clicked() {
                self.correct();
            }
            paste::button(ui, tr!("craft.paste_item_tip"));
        });
    }

    /// One mod, as a button if it answers the current question. Returns whether it was clicked.
    fn item_mod(&self, ui: &mut Ui, item: &Item, i: usize) -> bool {
        let mut text = mod_label(&self.bench, &item.mods[i]);
        let pending = self.view.pending.as_ref();
        if pending.is_some_and(|p| p.answers.picked.contains(&i)) {
            text = text.strikethrough();
        }
        if let Some(p) = pending
            && let Step::Pick { from, .. } = &p.step
            && from.contains(&i)
        {
            let clicked = ui.add(style::small_button(text)).clicked();
            let action = &self.bench.recipes[p.action].action;
            // The best one comes first.
            if from[0] == i && action.name.starts_with("Reforge") {
                let hint = RichText::new(tr!("craft.mark_this_one"));
                ui.label(hint.small().color(style::GOLD));
            }
            return clicked;
        }
        ui.label(text);
        false
    }

    /// What it has besides mods.
    fn item_notes(&self, ui: &mut Ui, item: &Item) {
        if item.rune {
            muted(ui, tr!("craft.second_crafted_rune"));
        }
        if item.foresight {
            muted(ui, tr!("craft.foresees"));
        }
        for r in self.bench.recipes.iter() {
            let socketed = match r.action.op {
                Op::PoolRune => POOL_RUNE,
                Op::SuffixRune => SUFFIX_RUNE,
                Op::AldurRune => ALDUR_RUNE,
                _ => continue,
            };
            if item.runes & socketed == 0 {
                continue;
            }
            let done = if socketed == ALDUR_RUNE {
                tr!("craft.aldur_done")
            } else {
                ""
            };
            ui.horizontal(|ui| {
                icons::items(ui, &r.items, icons::SMALL);
                muted(ui, tr!("craft.socketed", rune = r.action.name, done = done));
            });
        }
    }
}

/// "Prefix" or "Suffix" at the start of a line, as wide in all lines.
fn side_label(ui: &mut Ui, side: Side) {
    let text = RichText::new(side_name(side)).small().color(style::MUTED);
    ui.add_sized([52.0, 20.0], egui::Label::new(text));
}
