//! Craft along: enter many uses of one currency in a single step. See `poe_calc::repeat`.

use super::{AddOption, CraftScreen, mod_rows, number_int};
use crate::icons;
use crate::style::{self, muted, percent};
use eframe::egui::{self, RichText, Ui};
use poe_calc::craft::{Answers, ItemMod};
use poe_calc::repeat::{End, Repeat};
use poe_calc::tr;

/// The question how many were used, and what came out.
pub struct Many {
    repeat: Repeat,
    uses: u32,
    /// The chosen result, while it is open which mod exactly appeared.
    chosen: Option<End>,
}

/// What the player did on this screen.
enum Choice {
    Result(End),
    Mod(ItemMod),
    /// Enter one use in detail.
    Single,
    /// Enter the item in the editor.
    Other,
    Cancel,
}

impl Many {
    pub fn new(repeat: Repeat) -> Many {
        Many {
            repeat,
            uses: 1,
            chosen: None,
        }
    }
}

/// How many times to expect.
pub fn average(r: &Repeat) -> String {
    if r.average < 10.0 {
        format!("{:.1}", r.average)
    } else {
        number_int(r.average.round() as usize)
    }
}

impl CraftScreen {
    pub(super) fn many(&mut self, ui: &mut Ui) {
        let Some(mut many) = self.many.take() else {
            return;
        };
        let action = many.repeat.action;
        let name = self.bench.recipes[action].action.name.clone();
        let mut choice = None;
        if let Some(end) = &many.chosen {
            style::title(ui, tr!("repeat.which_one"));
            let options = end.new.iter().find(|n| n.1.len() > 1);
            let options: Vec<AddOption> = (options.iter())
                .flat_map(|n| n.1.iter().map(|m| (*m, None, None)))
                .collect();
            let mut chosen = None;
            let (b, divine) = (&self.bench, self.divine);
            mod_rows(
                ui,
                b,
                divine,
                tr!("repeat.new_mod"),
                options.iter(),
                &mut chosen,
            );
            choice = chosen.map(Choice::Mod);
        } else {
            style::row(ui, |ui| {
                style::title(ui, tr!("repeat.how_many"));
                icons::items(ui, &self.bench.recipes[action].items, icons::SMALL);
                ui.add(egui::DragValue::new(&mut many.uses).range(1..=100_000));
                muted(ui, name.as_str());
            });
            style::title(ui, tr!("repeat.what_now"));
            if let Some(end) = self.ends(ui, "ends", &many.repeat.ends, true) {
                choice = Some(Choice::Result(end));
            }
            let going = egui::CollapsingHeader::new(tr!("repeat.stopped_before"))
                .show(ui, |ui| self.ends(ui, "going", &many.repeat.going, true));
            if let Some(end) = going.body_returned.flatten() {
                choice = Some(Choice::Result(end));
            }
        }
        ui.add_space(4.0);
        style::row(ui, |ui| {
            if ui
                .button(tr!("repeat.something_else"))
                .on_hover_text(tr!("repeat.something_else_tip"))
                .clicked()
            {
                choice = Some(Choice::Other);
            }
            if ui
                .button(tr!("repeat.only_one"))
                .on_hover_text(tr!("repeat.only_one_tip"))
                .clicked()
            {
                choice = Some(Choice::Single);
            }
            if ui.button(tr!("common.cancel")).clicked()
                || ui.input(|i| i.key_pressed(egui::Key::Escape))
            {
                choice = Some(Choice::Cancel);
            }
        });
        let Some(choice) = choice else {
            self.many = Some(many);
            return;
        };
        match choice {
            Choice::Cancel => {}
            Choice::Single => self.record(action, Answers::default()),
            Choice::Other => self.edit_after(action, many.uses),
            Choice::Result(end) => self.settle(many, end),
            Choice::Mod(m) => {
                let mut end = many.chosen.clone().expect("a result was chosen");
                if let Some((at, options)) = end.new.iter_mut().find(|n| n.1.len() > 1) {
                    *options = vec![m];
                    if let Some(item) = &mut end.item {
                        item.mods[*at] = m;
                    }
                }
                self.settle(many, end);
            }
        }
    }

    /// Record the result, or ask which mod appeared first.
    fn settle(&mut self, mut many: Many, mut end: End) {
        // The exact tier only matters for the wanted mods.
        end.new
            .retain(|n| self.bench.wanted(n.1[0].kind) == Some(true));
        if end.new.iter().any(|n| n.1.len() > 1) {
            many.chosen = Some(end);
            self.many = Some(many);
            return;
        }
        let action = many.repeat.action;
        match end.item {
            Some(item) => self.used_many(action, many.uses, item),
            None => self.edit_after(action, many.uses),
        }
    }

    /// A table of results. With `buttons`, returns the one that was clicked.
    pub(super) fn ends(&self, ui: &mut Ui, id: &str, ends: &[End], buttons: bool) -> Option<End> {
        const SHOWN: usize = 12;
        let mut clicked = None;
        let wide = ui.available_width() > 600.0;
        let width = (ui.available_width() - if wide { 480.0 } else { 260.0 }).max(110.0);
        let texts: Vec<&str> = ends.iter().map(|e| e.text.as_str()).collect();
        style::table(ui, id, texts)
            .num_columns(if wide { 6 } else { 4 })
            .striped(true)
            .spacing([14.0, 5.0])
            .show(ui, |ui| {
                muted(ui, tr!("common.chance"));
                muted(ui, tr!("repeat.result"));
                muted(ui, tr!("repeat.mods")).on_hover_text(tr!("repeat.mods_tip"));
                if wide {
                    muted(ui, tr!("repeat.then"));
                }
                muted(ui, tr!("common.cost_to_finish"));
                if wide {
                    muted(ui, tr!("craft.finish_column")).on_hover_text(tr!("craft.finish_tip"));
                }
                ui.end_row();
                for e in ends.iter().take(SHOWN) {
                    ui.label(percent(e.chance));
                    let text = if e.mixed {
                        tr!("repeat.to_discard", change = e.text)
                    } else {
                        e.text.clone()
                    };
                    ui.scope(|ui| {
                        ui.set_max_width(width);
                        if !buttons {
                            ui.add(egui::Label::new(text).wrap());
                        } else if ui.add(egui::Button::new(text).wrap()).clicked() {
                            clicked = Some(e.clone());
                        }
                    });
                    let [p, s] = e.affixes;
                    ui.label(if e.mixed {
                        String::new()
                    } else {
                        format!("{p} + {s}")
                    });
                    if wide {
                        self.then(ui, e.next);
                    }
                    icons::price(ui, "", e.cost, self.divine, |t| t);
                    if wide {
                        ui.label(e.finish.map_or(String::new(), percent));
                    }
                    ui.end_row();
                }
            });
        if let Some(rest) = ends.get(SHOWN..).filter(|r| !r.is_empty()) {
            let chance: f64 = rest.iter().map(|e| e.chance).sum();
            let text = tr!(
                "craft.rarer_results",
                count = rest.len(),
                chance = percent(chance)
            );
            ui.label(RichText::new(text).color(style::MUTED));
        }
        clicked
    }

    /// The best action after a result.
    fn then(&self, ui: &mut Ui, action: Option<usize>) {
        match action {
            Some(a) if self.bench.is_restart(a) => {
                muted(ui, tr!("craft.discard"));
            }
            Some(a) => {
                let r = &self.bench.recipes[a];
                ui.scope(|ui| icons::items(ui, &r.items, icons::SMALL))
                    .response
                    .on_hover_text(&r.action.name);
            }
            None => {
                ui.label("");
            }
        }
    }
}
