//! The editor for an item: to start a craft with one, or to correct the current one.

use super::{
    CraftScreen, Record,
    mods::{AddOption, mod_label, mod_rows},
};
use crate::price_field::PriceField;
use crate::search;
use crate::style;
use eframe::egui::{self, RichText, Ui};
use poe_calc::craft::{Bench, Item, ItemMod, ItemRarity, Kind, Worth, side_name};
use poe_calc::data::{Side, Source};
use poe_calc::model::MARK_GRADES;
use poe_calc::problem::EssenceMod;
use poe_calc::tr;

/// What the item in the editor is for.
#[derive(Clone, Copy, PartialEq)]
enum Goal {
    /// Begin a new craft with it.
    Start,
    /// Correct the current item.
    Correct,
    /// It is the result of this many uses of an action.
    After { action: usize, uses: u32 },
}

/// The item being entered. Nothing changes until the player confirms it, so a craft in progress is
/// safe.
pub(super) struct Editor {
    item: Item,
    goal: Goal,
    /// Its price, if it was bought.
    paid: f64,
    currency: PriceField,
    /// What to check about it, if it was pasted.
    notes: Vec<String>,
    /// What it is worth, and for which item that was computed.
    worth: Option<(Item, Worth)>,
}

impl Editor {
    fn new(item: Item, goal: Goal) -> Self {
        Editor {
            item,
            goal,
            paid: 0.0,
            currency: PriceField::exalted(),
            notes: Vec::new(),
            worth: None,
        }
    }
}

impl CraftScreen {
    /// Open the editor with an item to start a new craft with.
    pub fn start_with(&mut self, mut item: Item, unwanted: usize) {
        self.bench.add_unwanted(&mut item, unwanted);
        self.open_editor(Editor::new(item, Goal::Start));
    }

    /// The same with an item copied from the game or the trade site.
    pub(super) fn start_with_pasted(
        &mut self,
        item: Item,
        (paid, currency): (f64, PriceField),
        notes: Vec<String>,
    ) {
        self.open_editor(Editor {
            paid,
            currency,
            notes,
            ..Editor::new(item, Goal::Start)
        });
    }

    /// Open the editor for the item after several uses of an action.
    pub(super) fn edit_after(&mut self, action: usize, uses: u32) {
        let item = self.session.item.clone();
        self.open_editor(Editor::new(item, Goal::After { action, uses }));
    }

    /// Open the editor with the current item.
    pub(super) fn correct(&mut self) {
        let mut item = self.session.item.clone();
        if item.rarity == ItemRarity::Normal {
            item.rarity = self.bench.start_rarity();
        }
        self.editing = Some(Editor::new(item, Goal::Correct));
        self.paste_error = None;
    }

    fn open_editor(&mut self, editor: Editor) {
        self.view.pending = None;
        self.many = None;
        self.search.clear();
        self.paste_error = None;
        self.editing = Some(editor);
    }

    pub(super) fn edit(&mut self, ui: &mut Ui) {
        let Some(mut editor) = self.editing.take() else {
            return;
        };
        let (title, confirm) = if editor.goal == Goal::Start {
            (tr!("craft.start_with_item"), tr!("craft.start_craft"))
        } else {
            (tr!("craft.set_item_title"), tr!("craft.use_item"))
        };
        style::title(ui, title);
        for note in &editor.notes {
            ui.add(egui::Label::new(RichText::new(note).color(style::LOW)).wrap());
        }
        style::row(ui, |ui| {
            let all = [ItemRarity::Normal, ItemRarity::Magic, ItemRarity::Rare];
            let first = self.bench.start_rarity() as usize;
            for &r in &all[first..] {
                ui.selectable_value(&mut editor.item.rarity, r, format!("{r:?}"));
            }
        });
        mod_table(ui, &self.bench, &mut editor.item);
        let problem = item_problem(&self.bench, &editor.item);
        style::row(ui, |ui| {
            ui.label(tr!("craft.bought_for"));
            editor
                .currency
                .ui(ui, "paid", &self.prices, &mut editor.paid)
                .on_hover_text(tr!("craft.bought_for_tip"));
        });
        if problem.is_none() && editor.item.rarity != ItemRarity::Normal {
            self.compare(ui, &mut editor);
        }
        let (confirm, cancel) = ui
            .horizontal(|ui| {
                let confirm = style::main_button(ui, confirm, problem.is_none()).clicked();
                let cancel = ui.button(tr!("common.cancel")).clicked();
                if let Some(p) = &problem {
                    ui.label(RichText::new(p).color(style::LOW));
                }
                (confirm, cancel)
            })
            .inner;
        if confirm {
            self.confirm(editor);
            return;
        }
        if cancel {
            return;
        }
        ui.separator();
        ui.label(tr!("craft.add_mod"));
        self.add_mod(ui, &mut editor.item);
        self.editing = Some(editor);
    }

    /// Go on with the item from the editor.
    fn confirm(&mut self, editor: Editor) {
        let Editor {
            item, goal, paid, ..
        } = editor;
        if let Goal::After { action, uses } = goal {
            self.used_many(action, uses, item);
            return;
        }
        let before = std::mem::replace(&mut self.session.item, item);
        // It replaces an unused base, which is already counted.
        let kept_base = paid > 0.0 && before == Item::base();
        let (action, cost) = if paid > 0.0 {
            let bases = self.session.bases().saturating_sub(1);
            let base = self.bench.solution.after_bases(bases).next_base();
            (
                tr!("craft.bought_item", price = self.money(paid)),
                paid - if kept_base { base } else { 0.0 },
            )
        } else if goal == Goal::Start {
            (tr!("craft.started_with_item").into(), 0.0)
        } else {
            (tr!("craft.item_set").into(), 0.0)
        };
        self.session.history.push(Record {
            action,
            cost,
            // Then the last item is given up.
            fresh_base: goal == Goal::Start && !before.mods.is_empty(),
            before,
            kept_base,
            uses: None,
        });
        self.changed();
    }

    /// Is the item in the editor a better start than a new base?
    fn compare(&self, ui: &mut Ui, editor: &mut Editor) {
        let Editor { item, paid, .. } = editor;
        if editor.worth.as_ref().is_none_or(|w| w.0 != *item) {
            editor.worth = Some((item.clone(), self.bench.worth(item)));
        }
        let Some((_, worth)) = &editor.worth else {
            return;
        };
        let about = if worth.exact { "" } else { tr!("craft.about") };
        let new = self.bench.solution.from_new_base();
        egui::Grid::new("compare")
            .num_columns(2)
            .spacing([14.0, 4.0])
            .show(ui, |ui| {
                ui.label(tr!("craft.worth_cost"));
                let mut text = format!("{about}{}", self.money(worth.cost));
                if *paid > 0.0 {
                    let total = self.money(*paid + worth.cost);
                    text += &tr!("craft.worth_with_price", total = total);
                }
                ui.label(RichText::new(text).strong());
                ui.end_row();
                ui.label(tr!("craft.worth_new_base"));
                ui.label(self.money(new));
                ui.end_row();
            });
        let limit = self.money(worth.price);
        let (text, color) = if worth.price < 0.1 {
            (tr!("craft.worth_nothing").into(), style::LOW)
        } else if *paid > worth.price {
            let text = tr!("craft.worth_too_expensive", about = about, limit = limit);
            (text, style::LOW)
        } else {
            let text = tr!("craft.worth_below", about = about, limit = limit);
            (text, style::GOLD)
        };
        ui.label(RichText::new(text).color(color))
            .on_hover_text(tr!("craft.worth_tip"));
    }

    /// Everything that can be added to the item.
    fn add_mod(&mut self, ui: &mut Ui, item: &mut Item) {
        let b = &self.bench;
        for side in [Side::Prefix, Side::Suffix] {
            let new = style::row_wrapped(ui, |ui| add_buttons(ui, b, side));
            item.mods.extend(new);
        }
        search::field(ui, &mut self.search, tr!("craft.search_mods"), 280.0);
        let kinds = found_mods(b, &self.search).into_iter().take(120);
        let options: Vec<AddOption> = kinds.map(|k| as_added(b, k).into()).collect();
        let id = tr!("craft.all_mods");
        let chosen = mod_rows(ui, b, self.divine, id, options.iter());
        item.mods.extend(chosen);
        // The rarity the mods need at least.
        let fits = |r| {
            let sides = [Side::Prefix, Side::Suffix];
            let room = |s| b.capacity(r, s, item.runes, &item.mods);
            sides.iter().all(|&s| b.count(item, s) <= room(s))
        };
        if !fits(item.rarity) {
            item.rarity = if fits(ItemRarity::Magic) {
                ItemRarity::Magic
            } else {
                ItemRarity::Rare
            };
        }
    }
}

/// The mods of the item, to remove or to correct them.
fn mod_table(ui: &mut Ui, b: &Bench, item: &mut Item) {
    // Without rows it would still leave a gap.
    if item.mods.is_empty() {
        return;
    }
    let mut remove = None;
    // What the buttons and checkboxes leave.
    let width = (ui.available_width() - 370.0).max(160.0);
    style::table(ui, "edit", format!("{:?}", item.mods))
        .num_columns(5)
        .spacing([14.0, 4.0])
        .show(ui, |ui| {
            for (i, m) in item.mods.iter_mut().enumerate() {
                if ui.add(style::small_button("×")).clicked() {
                    remove = Some(i);
                }
                ui.scope(|ui| {
                    ui.set_max_width(width);
                    ui.add(egui::Label::new(mod_label(b, m)).wrap());
                });
                if matches!(m.kind, Kind::Regular { .. } | Kind::Other(_)) {
                    ui.checkbox(&mut m.fractured, tr!("common.fractured"));
                    ui.checkbox(&mut m.desecrated, tr!("common.desecrated"));
                    ui.checkbox(&mut m.crafted, tr!("common.crafted"))
                        .on_hover_text(tr!("craft.crafted_tip"));
                }
                ui.end_row();
            }
        });
    if let Some(i) = remove {
        item.mods.remove(i);
    }
}

/// Buttons for an unwanted mod, the Mark of the Abyss and Forgemarks on one side.
fn add_buttons(ui: &mut Ui, b: &Bench, side: Side) -> Option<ItemMod> {
    let mut new = None;
    let name = side_name(side);
    let button = ui.button(tr!("craft.add_unwanted", side = name));
    if button.on_hover_text(tr!("craft.blocking_tip")).clicked() {
        new = Some(ItemMod::new(Kind::Other(side.into())));
    }
    if ui.button(tr!("craft.add_mark", side = name)).clicked() {
        new = Some(ItemMod {
            crafted: true,
            ..ItemMod::new(Kind::Mark(side.into()))
        });
    }
    let problem = &b.solution.header.problem;
    if !problem.methods.forgemarks {
        return new;
    }
    for (item, min_level) in problem.forgemarks(&b.class) {
        let Some(grade) = MARK_GRADES.iter().position(|&x| x == min_level) else {
            continue;
        };
        let button = ui.button(tr!("craft.add_forgemark", side = name, item = item));
        let tip = tr!("craft.add_forgemark_tip");
        if button.on_hover_text(tip).clicked() {
            new = Some(ItemMod::new(Kind::Forgemark(side.into(), grade)));
        }
    }
    new
}

/// The mods that fit the search; without one, those that matter for the target.
fn found_mods(b: &Bench, search: &str) -> Vec<Kind> {
    let class = &b.class;
    let ilvl = b.solution.header.problem.ilvl;
    let mut kinds: Vec<Kind> = Vec::new();
    for (group, g) in class.pool.groups.iter().enumerate() {
        // Desecration-only mods are listed as `Kind::Special` below.
        if matches!(g.source, Source::Desecration(_) | Source::Transformed) {
            continue;
        }
        // An essence gives its mod at any item level.
        let given = |tier| {
            let gives = |e: &EssenceMod| e.group == group && e.tier == tier;
            class.essences.iter().any(gives)
        };
        let tiers = class.tiers(group, u32::MAX).into_iter().map(|t| t.0);
        let possible = tiers.filter(|&t| g.tiers[t].level <= ilvl || given(t));
        kinds.extend(possible.map(|tier| Kind::Regular { group, tier }));
    }
    kinds.extend((0..class.exclusives.len()).map(Kind::Special));
    kinds.retain(|&k| {
        if search.trim().is_empty() {
            b.wanted(k).is_some() || b.blocks(k)
        } else {
            search::matches(&b.mod_text(k), search)
        }
    });
    kinds
}

/// A mod as it usually gets on an item.
fn as_added(b: &Bench, kind: Kind) -> ItemMod {
    let g = b.group_data(kind);
    ItemMod {
        desecrated: matches!(kind, Kind::Special(_)),
        crafted: g.is_some_and(|g| g.source == Source::Essence),
        // Bloodforged mods, the Essence of the Breach and Potent Liquid Contempt.
        fractured: g.is_some_and(|g| g.always_fractured() || g.source == Source::Bloodforged),
        ..ItemMod::new(kind)
    }
}

/// Why an item can't exist, as far as the solver cares.
fn item_problem(bench: &Bench, it: &Item) -> Option<String> {
    for side in [Side::Prefix, Side::Suffix] {
        let cap = bench.capacity(it.rarity, side, it.runes, &it.mods);
        if bench.count(it, side) > cap {
            return Some(tr!(
                "craft.error_room",
                rarity = format!("{:?}", it.rarity),
                room = cap,
                side = if side == Side::Prefix {
                    tr!("common.prefixes")
                } else {
                    tr!("common.suffixes")
                }
            ));
        }
    }
    for (i, a) in it.mods.iter().enumerate() {
        let clash = |b: &ItemMod| {
            bench
                .group_data(a.kind)
                .zip(bench.group_data(b.kind))
                .is_some_and(|(x, y)| x.shares_family(&y.families))
        };
        if it.mods[..i].iter().any(clash) {
            return Some(tr!("craft.error_family", mod = bench.mod_text(a.kind)));
        }
        if a.fractured && a.desecrated {
            return Some(tr!("craft.error_desecrated_fractured").into());
        }
    }
    if it
        .mods
        .iter()
        .filter(|m| m.desecrated || matches!(m.kind, Kind::Mark(_)))
        .count()
        > 1
    {
        return Some(tr!("craft.error_two_desecrated").into());
    }
    if it.mods.iter().any(|m| m.fractured)
        && (it.mods.iter()).any(|m| matches!(m.kind, Kind::Forgemark(..)))
    {
        return Some(tr!("craft.error_fractured_forgemark").into());
    }
    if !it.rune && it.mods.iter().filter(|m| m.crafted).count() > 1 {
        return Some(tr!("craft.error_two_crafted").into());
    }
    None
}
