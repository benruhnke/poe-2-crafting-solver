//! Overview screen: what a solution costs, what to buy, and how the plan works.

use crate::style::{self, money, muted, number, percent};
use eframe::egui::{self, RichText, Ui};
use poe_calc::solution::Header;

pub fn ui(ui: &mut Ui, h: &Header) {
    let (o, div) = (&h.overview, h.divine);
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.columns(4, |cols| {
            let cards = [
                ("Average cost", o.expected, "per finished item"),
                ("Lucky (1 in 10)", o.p10, "or less"),
                ("Typical (median)", o.median, "half of all crafts cost less"),
                ("Unlucky (1 in 10)", o.p90, "or more"),
            ];
            for (ui, (name, cost, note)) in cols.iter_mut().zip(cards) {
                style::card(ui, |ui| {
                    muted(ui, name);
                    ui.label(RichText::new(money(cost, div)).size(25.0).strong());
                    muted(ui, note);
                });
            }
        });
        style::card(ui, |ui| {
            style::title(ui, "How one item gets made");
            muted(ui, "The last item of a typical craft, without its detours. Steps with a small chance work after many failed tries.");
            let w = ui.available_width() - 300.0;
            egui::Grid::new("example").num_columns(5).striped(true).spacing([14.0, 6.0]).show(ui, |ui| {
                for t in ["", "Item", "Do this", "Goes this way", "Cost to finish"] {
                    muted(ui, t);
                }
                ui.end_row();
                for (i, s) in o.example.iter().enumerate() {
                    muted(ui, format!("{}", i + 1));
                    wrapped(ui, &s.item, 0.6 * w);
                    ui.scope(|ui| {
                        ui.visuals_mut().override_text_color = Some(style::GOLD);
                        wrapped(ui, style::action_name(&s.action), 0.4 * w);
                    });
                    ui.label(percent(s.chance));
                    ui.label(money(s.remaining, div));
                    ui.end_row();
                }
                ui.label("");
                ui.label(RichText::new("Finished").strong().color(style::GOOD));
                ui.end_row();
            });
        });
        ui.columns(2, |cols| {
            style::card(&mut cols[0], |ui| {
                style::title(ui, "Shopping list");
                muted(ui, "Average per finished item");
                egui::Grid::new("shopping").num_columns(3).striped(true).spacing([14.0, 5.0]).show(ui, |ui| {
                    for p in o.shopping.iter().filter(|p| p.count * p.price >= 0.002 * o.expected || p.count >= 1.0) {
                        ui.label(number(p.count));
                        ui.label(&p.item);
                        muted(ui, money(p.count * p.price, div));
                        ui.end_row();
                    }
                });
            });
            style::card(&mut cols[1], |ui| {
                style::title(ui, "What you throw away");
                muted(ui, format!("{} items per finished one. Some may be worth selling.", number(o.total_discards)));
                let w = ui.available_width() - 100.0;
                egui::Grid::new("discards").num_columns(2).striped(true).spacing([14.0, 5.0]).show(ui, |ui| {
                    for (what, n) in o.discards.iter().filter(|d| d.1 >= 0.01) {
                        ui.label(number(*n));
                        wrapped(ui, what, w);
                        ui.end_row();
                    }
                });
            });
        });
        style::card(ui, |ui| {
            style::title(ui, "The plan by progress");
            muted(ui, "What the best plan does most, grouped by how many of the wanted mods the item has. Counts are per finished item.");
            let total = o.stages.len();
            for s in &o.stages {
                let share = 100.0 * s.spend / o.expected;
                let head = format!("{} of {total} wanted mods:  {} spent ({share:.0}%), {} items discarded", s.done, money(s.spend, div), number(s.discards));
                egui::CollapsingHeader::new(RichText::new(head).strong()).id_salt(s.done).default_open(share >= 25.0).show(ui, |ui| {
                    let w = ui.available_width() - 210.0;
                    egui::Grid::new(("stage", s.done)).num_columns(4).striped(true).spacing([14.0, 5.0]).show(ui, |ui| {
                        for t in ["Times", "Item", "Do this", "Spent"] {
                            muted(ui, t);
                        }
                        ui.end_row();
                        for x in s.situations.iter().take(12) {
                            ui.label(number(x.uses));
                            wrapped(ui, &x.item, 0.6 * w);
                            wrapped(ui, style::action_name(&x.action), 0.4 * w);
                            muted(ui, money(x.spend, div));
                            ui.end_row();
                        }
                    });
                });
            }
        });
        muted(
            ui,
            format!("{} item states, solved in {:.0} s, {} simulated crafts. Prices: {}, 1 Div = {} Ex.", number(h.states as f64), h.solve_seconds, number(o.runs as f64), h.price_label, number(div)),
        );
    });
}

/// Text that wraps inside a grid cell of this width.
fn wrapped(ui: &mut Ui, text: &str, width: f32) {
    ui.scope(|ui| {
        ui.set_width(width);
        ui.add(egui::Label::new(text).wrap());
    });
}
