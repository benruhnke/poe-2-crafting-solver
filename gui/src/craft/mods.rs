//! Mods as texts, and a table to choose one from.

use crate::icons;
use crate::style::{self, muted, percent};
use eframe::egui::{self, RichText, Ui};
use poe_calc::craft::{Bench, ItemMod, Kind, side_name};
use poe_calc::problem::group_label;
use poe_calc::tr;

/// A mod that can be chosen.
pub(super) struct AddOption {
    pub new: ItemMod,
    /// How likely it is, if that is known.
    pub chance: Option<f64>,
    /// Cost to finish afterwards, if this is the last question.
    pub cost: Option<f64>,
}

impl From<ItemMod> for AddOption {
    fn from(new: ItemMod) -> Self {
        AddOption {
            new,
            chance: None,
            cost: None,
        }
    }
}

/// Possible new mods, one row per group with a button for each tier. Wanted and too low tiers get
/// their own rows. The order of the options is kept. Returns the one that was clicked.
pub(super) fn mod_rows<'a>(
    ui: &mut Ui,
    b: &Bench,
    divine: f64,
    id: &str,
    options: impl Iterator<Item = &'a AddOption>,
) -> Option<ItemMod> {
    let rows = by_group(b, options);
    let mut chosen = None;
    // Width of the name, tiers in one line, and whether there is room for the cost.
    let (name, tiers, costs) = match ui.available_width() {
        700.0.. => (215.0, 8, true),
        530.0.. => (150.0, 4, true),
        _ => (110.0, 3, false),
    };
    let content = rows.iter().map(|r| b.mod_text(r[0].new.kind));
    style::table(ui, id, content.collect::<Vec<_>>())
        .num_columns(5)
        .striped(true)
        .spacing([14.0, 4.0])
        .show(ui, |ui| {
            for row in &rows {
                let kind = row[0].new.kind;
                muted(ui, side_name(b.side(kind)));
                let clicked = if let Kind::Regular { group, .. } = kind {
                    let label = group_label(&b.class.pool.groups[group]);
                    style::wrapped(ui, mod_color(b, kind, label), name);
                    tier_buttons(ui, b, row, tiers)
                } else {
                    style::wrapped(ui, mod_color(b, kind, b.mod_text(kind)), name);
                    let button = ui.button(tr!("craft.this_one"));
                    button.clicked().then_some(row[0].new)
                };
                chosen = chosen.or(clicked);
                let chance: f64 = row.iter().filter_map(|o| o.chance).sum();
                ui.label(if chance > 0.0 {
                    percent(chance)
                } else {
                    String::new()
                });
                let cost = row.iter().filter_map(|o| o.cost);
                let cost = cost.fold(f64::INFINITY, f64::min);
                if cost.is_finite() && costs {
                    icons::price(ui, tr!("craft.to_finish"), cost, divine, |t| t);
                } else {
                    ui.label("");
                }
                ui.end_row();
            }
        });
    chosen
}

/// The rows of the table: tiers of one group that are equally useful.
fn by_group<'a>(
    b: &Bench,
    options: impl Iterator<Item = &'a AddOption>,
) -> Vec<Vec<&'a AddOption>> {
    let mut rows: Vec<Vec<&AddOption>> = Vec::new();
    for o in options {
        let same = |r: &&mut Vec<&AddOption>| match (r[0].new.kind, o.new.kind) {
            (Kind::Regular { group: x, .. }, Kind::Regular { group: y, .. }) => {
                x == y && b.wanted(r[0].new.kind) == b.wanted(o.new.kind)
            }
            _ => false,
        };
        match rows.iter_mut().find(same) {
            Some(r) => r.push(o),
            None => rows.push(vec![o]),
        }
    }
    rows
}

/// A button for each tier, so many in one line.
fn tier_buttons(ui: &mut Ui, b: &Bench, row: &[&AddOption], in_line: usize) -> Option<ItemMod> {
    let mut chosen = None;
    let mut line = |ui: &mut Ui, line: &[&AddOption]| {
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding = egui::vec2(5.0, 1.0);
            ui.spacing_mut().item_spacing.x = 3.0;
            for o in line {
                let kind = o.new.kind;
                let mut text = b.tier_text(kind);
                if text.is_empty() {
                    text = tr!("craft.this_one").into();
                }
                let button = ui.button(mod_color(b, kind, text));
                if button.on_hover_text(b.mod_text(kind)).clicked() {
                    chosen = Some(o.new);
                }
            }
        });
    };
    // One line directly in the table is centred in its row.
    if row.len() <= in_line {
        line(ui, row);
    } else {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            row.chunks(in_line).for_each(|x| line(ui, x));
        });
    }
    chosen
}

/// Text of a mod: green if wanted, orange if it blocks a wanted one, e.g. at a too low tier.
pub(super) fn mod_label(b: &Bench, m: &ItemMod) -> RichText {
    let tier = b.tier_text(m.kind);
    let mut text = if tier.is_empty() {
        b.mod_text(m.kind)
    } else {
        format!("{tier}  {}", b.mod_text(m.kind))
    };
    for (on, note) in [
        (m.fractured, tr!("common.fractured")),
        (m.desecrated, tr!("common.desecrated")),
        (m.crafted, tr!("common.crafted")),
    ] {
        if on {
            text += &format!(" ({note})");
        }
    }
    mod_color(b, m.kind, text)
}

fn mod_color(b: &Bench, kind: Kind, text: String) -> RichText {
    match b.wanted(kind) {
        Some(true) => RichText::new(text).color(style::GOOD),
        Some(false) => RichText::new(text).color(style::LOW),
        None if b.blocks(kind) => RichText::new(text).color(style::LOW),
        None => RichText::new(text),
    }
}
