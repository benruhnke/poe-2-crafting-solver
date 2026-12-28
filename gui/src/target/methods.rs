//! The crafting methods that are optional, and how thoroughly to solve.

use super::TargetScreen;
use crate::icons::labelled;
use crate::style::{self, muted};
use eframe::egui::{self, Ui};
use poe_calc::problem::{
    Detail, FLUXES, GameData, ItemClass, LOCK, SUFFIX_RUNE_ITEM, sockets, takes_catalysts,
};
use poe_calc::tr;

impl TargetScreen {
    pub(super) fn methods(&mut self, ui: &mut Ui, data: &GameData) {
        let class = data.class(&self.problem.class).ok();
        let jewel = class.is_some_and(ItemClass::is_jewel);
        style::title_info(
            ui,
            tr!("target.methods"),
            if jewel {
                tr!("target.methods_jewel_tip")
            } else {
                tr!("target.methods_tip")
            },
        );
        let m = &mut self.problem.methods;
        choices(ui, tr!("target.expensive"), |ui| {
            let (orb, tip) = ("Fracturing Orb", tr!("target.fracturing_tip"));
            option(ui, &mut m.fracturing, Some(orb), orb, tip);
            option(ui, &mut m.lock, Some(LOCK), LOCK, tr!("target.lock_tip"));
        });
        choices(ui, tr!("target.temporary"), |ui| {
            let material = class.and_then(|c| c.forgemarks.last()).map(String::as_str);
            let tip = if jewel {
                tr!("target.forgemarks_jewel_tip")
            } else {
                tr!("target.forgemarks_tip")
            };
            let name = tr!("target.forgemarks");
            option(ui, &mut m.forgemarks, material, name, tip);
        });
        if jewel {
            // Without sockets, hidden choices from the last item must not count.
            (m.rune, m.aldur, m.extra_suffix) = (false, false, false);
        } else {
            choices(ui, tr!("target.special_runes"), |ui| {
                if class.is_some_and(|c| c.category.ends_with("Weapons")) {
                    let (name, tip) = (tr!("target.aldur"), tr!("target.aldur_method_tip"));
                    option(ui, &mut m.aldur, Some("Breath of Aldur"), name, tip);
                }
                if class.is_some_and(|c| sockets(&c.category, &c.id) > 0) {
                    let (rune, tip) = (SUFFIX_RUNE_ITEM, tr!("target.suffix_rune_tip"));
                    option(ui, &mut m.extra_suffix, Some(rune), rune, tip);
                }
                let (rune, tip) = ("Astrid's Creativity", tr!("target.second_crafted_tip"));
                option(ui, &mut m.rune, Some(rune), rune, tip);
            });
        }
        let jewellery = takes_catalysts(&self.problem.class);
        let resistances = class.is_some_and(|c| c.pool.group_index(FLUXES[0].1).is_ok());
        if jewellery || resistances {
            choices(ui, tr!("target.other"), |ui| {
                if jewellery {
                    let (name, tip) = (tr!("target.catalysts"), tr!("target.catalysts_tip"));
                    option(ui, &mut m.catalysts, Some("Flesh Catalyst"), name, tip);
                }
                if resistances {
                    let (name, tip) = (tr!("target.fluxes"), tr!("target.fluxes_tip"));
                    option(ui, &mut m.fluxes, Some("Blazing Flux"), name, tip);
                }
            });
        }
        choices(ui, tr!("target.solver"), |ui| self.solver(ui));
    }

    fn solver(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.x = 8.0;
        let detail = &mut self.problem.detail;
        ui.selectable_value(detail, Detail::Fast, tr!("target.fast"))
            .on_hover_text(tr!("target.fast_tip"));
        ui.selectable_value(detail, Detail::Fine, tr!("target.detailed"))
            .on_hover_text(tr!("target.detailed_tip"));
        ui.add_space(12.0);
        ui.label(tr!("target.memory"));
        ui.add(
            egui::DragValue::new(&mut self.memory_gb)
                .range(1.0..=128.0)
                .speed(0.1)
                .max_decimals(0)
                .suffix(tr!("target.memory_unit")),
        )
        .on_hover_text(tr!("target.memory_tip"));
    }
}

/// A checkbox with the picture of what the method uses.
fn option(ui: &mut Ui, on: &mut bool, item: Option<&str>, name: &'static str, tip: &str) {
    let text = labelled(ui, item, name);
    ui.checkbox(on, text).on_hover_text(tip);
}

/// The name of a group and its choices next to each other, in several lines if there is no room.
fn choices(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().interact_size.y = style::CONTROL;
        ui.spacing_mut().item_spacing.y = 0.0;
        // Centred on the first line of the choices.
        let left = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(egui::vec2(156.0, style::CONTROL), left, |ui| {
            ui.set_width(156.0);
            muted(ui, name);
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            add(ui);
        });
    });
}
