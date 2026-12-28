//! A typical craft as a table.

use super::wrapped;
use crate::style::{self, money, muted, percent};
use eframe::egui::{RichText, Ui};
use poe_calc::solution::Header;
use poe_calc::tr;

/// The last item of a typical craft, step by step.
pub fn example(ui: &mut Ui, h: &Header) {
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
