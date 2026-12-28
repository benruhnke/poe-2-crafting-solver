//! What to do with an item that foresees the next result.

use super::{CraftScreen, advice::action_button};
use crate::icons;
use crate::style::{self, muted, percent};
use eframe::egui::{self, Ui};
use poe_calc::craft::{Answers, Foreseen};
use poe_calc::tr;

impl CraftScreen {
    pub(super) fn foresight(&mut self, ui: &mut Ui) {
        style::title_info(
            ui,
            tr!("craft.lock_question"),
            tr!("craft.lock_question_tip"),
        );
        ui.label(tr!("craft.lock_rule"));
        let mut chosen = None;
        // What the pictures and the numbers leave, for the two texts.
        let width = 0.5 * (ui.available_width() - 370.0).max(240.0);
        egui::ScrollArea::vertical()
            .id_salt("foreseen")
            .max_height(360.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                style::table(ui, "foreseen", self.session.history.len())
                    .num_columns(5)
                    .striped(true)
                    .spacing([14.0, 4.0])
                    .show(ui, |ui| {
                        for t in [
                            "",
                            tr!("craft.lock_currency"),
                            tr!("common.cost_to_finish"),
                            tr!("common.chance"),
                            tr!("craft.lock_shows"),
                        ] {
                            muted(ui, t);
                        }
                        ui.end_row();
                        for f in self.view.foreseen.iter().take(150) {
                            if self.foreseen(ui, f, width) {
                                chosen = Some(f.action);
                            }
                            ui.end_row();
                        }
                    });
            });
        ui.add_space(4.0);
        if let Some(clear) = self.bench.clear_action() {
            style::row(ui, |ui| {
                ui.label(tr!("craft.lock_none_of_them"));
                let button = ui.button(tr!("craft.lock_divine"));
                if button.on_hover_text(tr!("craft.lock_divine_tip")).clicked() {
                    chosen = Some(clear);
                }
            });
        }
        if let Some(a) = chosen {
            self.record(a, Answers::default());
        }
    }

    /// One result worth taking. Returns whether its action was clicked.
    fn foreseen(&self, ui: &mut Ui, f: &Foreseen, width: f32) -> bool {
        let recipe = &self.bench.recipes[f.action];
        icons::items(ui, &recipe.items, icons::SMALL);
        let clicked = action_button(ui, &recipe.action.name, width);
        icons::price(ui, "", f.cost, self.divine, |t| t);
        muted(ui, percent(f.chance));
        let (text, hint) = if f.mixed {
            let text = tr!("craft.lock_only_some", result = f.text);
            (text, tr!("craft.lock_worse_tip"))
        } else {
            (f.text.clone(), tr!("craft.lock_use_tip"))
        };
        style::wrapped(ui, text, width).on_hover_text(hint);
        clicked
    }
}
