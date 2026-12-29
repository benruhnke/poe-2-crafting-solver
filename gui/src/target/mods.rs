//! The wanted mods: the lines of one side, and the lists to choose a mod and its tier from.

use super::TargetScreen;
use crate::icons::{self, labelled};
use crate::style::{self, muted};
use eframe::egui::{self, Color32, RichText, Ui};
use poe_calc::craft::side_name;
use poe_calc::data::{Group, Side, Source};
use poe_calc::problem::{ItemClass, Line, Problem, SUFFIX_RUNE_ITEM, Wanted, group_label, sockets};
use poe_calc::tr;

/// What the lists of one side need to know.
struct Offer<'a> {
    class: &'a ItemClass,
    /// The target as it was at the start of the frame.
    problem: Problem,
    side: Side,
    ilvl: u32,
    /// Groups that are wanted already.
    used: Vec<String>,
    /// Most mods of this side, with everything that makes room for more.
    room: usize,
    /// The rune that can turn mods into others.
    aldur: Option<&'a str>,
}

impl Offer<'_> {
    /// A normal mod that is not wanted yet and fits the other lines. `line`: where it goes, if that is
    /// not a new line.
    fn new_mod(&self, line: Option<usize>) -> Option<Wanted> {
        let class = self.class;
        let free = |g: &Group| {
            g.side == self.side && g.source == Source::Normal && !self.used.contains(&g.name)
        };
        let groups = class.pool.groups.iter().enumerate();
        groups
            .filter(|(i, g)| free(g) && !class.tiers(*i, self.ilvl).is_empty())
            .map(|(i, g)| best_tier(class, i, g, self.ilvl))
            .find(|w| self.problem.clash(class, line, w).is_none())
    }

    /// The wanted mods that rule this one out, if there are any.
    fn clash(&self, line: usize, w: &Wanted) -> Option<String> {
        let other = self.problem.clash(self.class, Some(line), w)?;
        let groups = &self.class.pool.groups;
        let name = |w: &Wanted| Some(group_label(groups.iter().find(|g| g.name == w.group)?));
        let names: Vec<String> = other.mods.iter().filter_map(name).collect();
        Some(names.join(" / "))
    }
}

impl TargetScreen {
    /// The target lines of one side.
    pub(super) fn lines(&mut self, ui: &mut Ui, class: &ItemClass, side: Side) {
        let group_of = |w: &Wanted| class.pool.groups.iter().find(|g| g.name == w.group);
        let on_side = |l: &Line| {
            let first = l.mods.first().and_then(group_of);
            first.is_some_and(|g| g.side == side)
        };
        let most = self.problem.max_affixes(class);
        let normal = most.unwrap_or(class.normal_affixes())[side as usize];
        // What can make room for one more.
        let more = if class.is_jewel() {
            Some(tr!("target.more_by_contempt"))
        } else {
            (side == Side::Suffix && sockets(&class.category, &class.id) > 0)
                .then_some(SUFFIX_RUNE_ITEM)
        };
        let mods = self.problem.lines.iter().flat_map(|l| &l.mods);
        let offer = Offer {
            class,
            problem: self.problem.clone(),
            side,
            ilvl: self.problem.ilvl,
            used: mods.map(|w| w.group.clone()).collect(),
            room: normal + usize::from(more.is_some()),
            aldur: self.problem.aldur_rune(class),
        };
        let most_per_line = self.problem.most_per_line(class);
        let here = self.problem.lines.iter().filter(|l| on_side(l));
        let wanted: usize = here.map(|l| l.count).sum();
        let needed = wanted + self.problem.open[side as usize];
        ui.horizontal(|ui| {
            style::title(
                ui,
                match side {
                    Side::Prefix => tr!("target.prefixes"),
                    Side::Suffix => tr!("target.suffixes"),
                },
            );
            muted(ui, format!("{needed} / {normal}"));
            if let Some(what) = more {
                style::info(ui, &tr!("target.one_more_fits", what = what));
            }
        });
        for (li, l) in self.problem.lines.iter_mut().enumerate() {
            if on_side(l) {
                ui.push_id(li, |ui| {
                    ui.separator();
                    line(
                        ui,
                        &offer,
                        li,
                        l,
                        most_per_line.get(li).copied().unwrap_or(1),
                    );
                });
            }
        }
        self.problem.lines.retain(|l| !l.mods.is_empty());
        let open = &mut self.problem.open[side as usize];
        if *open > 0 {
            ui.separator();
            open_slots(ui, side, open, offer.room.saturating_sub(wanted));
        }
        let more = needed < offer.room;
        if more || needed == 0 {
            ui.separator();
        }
        if !more {
            return;
        }
        let (add, keep_open) = ui
            .horizontal(|ui| {
                let add = ui.button(tr!("target.add", side = side_name(side)));
                let keep_open = *open == 0
                    && ui
                        .button(tr!("target.keep_open"))
                        .on_hover_text(tr!("target.keep_open_tip", side = side_name(side)))
                        .clicked();
                (add.clicked(), keep_open)
            })
            .inner;
        if keep_open {
            *open = 1;
        }
        if add && let Some(w) = offer.new_mod(None) {
            self.problem.lines.push(Line {
                count: 1,
                mods: vec![w],
            });
        }
    }
}

/// "At least 1 open prefix". `most`: how many fit next to the wanted mods.
fn open_slots(ui: &mut Ui, side: Side, open: &mut usize, most: usize) {
    style::row(ui, |ui| {
        ui.label(tr!("target.at_least"));
        let most = most.max(*open);
        ui.add(egui::DragValue::new(open).range(1..=most).speed(0.05));
        ui.label(match side {
            Side::Prefix => tr!("target.open_prefixes"),
            Side::Suffix => tr!("target.open_suffixes"),
        })
        .on_hover_text(tr!("target.keep_open_tip", side = side_name(side)));
        if style::cross(ui)
            .on_hover_text(tr!("target.remove_open"))
            .clicked()
        {
            *open = 0;
        }
    });
}

/// "At least 1 of these mods". `li`: number of the line, `most`: how many of them can be wanted.
fn line(ui: &mut Ui, offer: &Offer, li: usize, line: &mut Line, most: usize) {
    if line.mods.len() > 1 || most > 1 {
        style::row(ui, |ui| {
            ui.label(tr!("target.at_least"));
            let most = most.max(line.mods.len()).min(offer.room).max(1);
            let count = egui::DragValue::new(&mut line.count);
            ui.add(count.range(1..=most).speed(0.05));
            ui.label(tr!("target.of_these"));
            if let Some(rune) = offer.aldur.filter(|_| most > line.mods.len()) {
                style::info(ui, &tr!("target.aldur_tip", rune = rune));
            }
        });
    }
    let mut drop = None;
    for (wi, w) in line.mods.iter_mut().enumerate() {
        ui.push_id(wi, |ui| {
            style::row(ui, |ui| {
                // Without a limit, a long name pushes the button out of the panel.
                let width = (ui.available_width() - style::CONTROL - 9.0).floor();
                ui.scope(|ui| {
                    ui.set_max_width(width);
                    mod_picker(ui, offer, li, w);
                });
                if style::cross(ui)
                    .on_hover_text(tr!("target.remove_mod"))
                    .clicked()
                {
                    drop = Some(wi);
                }
            });
            tier_picker(ui, offer.class, offer.ilvl, w);
        });
    }
    if let Some(wi) = drop {
        line.mods.remove(wi);
        line.count = line.count.min(line.mods.len()).max(1);
    }
    if ui
        .horizontal(|ui| ui.add(style::small_button(tr!("target.or_another"))))
        .inner
        .on_hover_text(tr!("target.or_another_tip"))
        .clicked()
        && let Some(w) = offer.new_mod(Some(li))
    {
        line.mods.push(w);
    }
}

/// A heading inside a list.
fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).small().strong().color(style::GOLD));
}

/// The best tier of a group that this item level allows.
fn best_tier(class: &ItemClass, gi: usize, g: &Group, ilvl: u32) -> Wanted {
    let tier = class.tiers(gi, ilvl).first().map_or(0, |t| t.0);
    Wanted {
        group: g.name.clone(),
        min_level: g.tiers[tier].level,
    }
}

fn source_text(class: &ItemClass, s: Source) -> String {
    match s {
        Source::Normal => tr!("target.source_base").into(),
        Source::Desecration(None) => tr!("target.source_desecrated").into(),
        Source::Desecration(Some(lich)) => {
            tr!(
                "target.source_lich",
                lich = ["Amanamu", "Ulaman", "Kurgal"][lich]
            )
        }
        Source::Essence if class.is_jewel() => tr!("target.source_emotion").into(),
        Source::Essence => tr!("target.source_essence").into(),
        Source::Bloodforged => tr!("target.source_bloodforged").into(),
        Source::Rune(r) => class.pool_runes[r].clone(),
        Source::Transformed => "Betrayal of Aldur".into(),
    }
}

/// The Bloodvials that can give a bloodforged mod.
fn vial_names(class: &ItemClass, group: usize) -> String {
    let names: Vec<&str> = class
        .bloodvials_for(group)
        .map(|v| v.name.as_str())
        .collect();
    names.join(tr!("common.or"))
}

/// What gives a mod that is not in the normal pool, e.g. an essence.
fn given_by(class: &ItemClass, group: usize) -> Option<String> {
    let vials = || Some(vial_names(class, group)).filter(|v| !v.is_empty());
    let essence = class.only_essence(group).map(|e| e.currency.clone());
    essence.or_else(vials)
}

fn mod_picker(ui: &mut Ui, offer: &Offer, li: usize, w: &mut Wanted) {
    let groups = &offer.class.pool.groups;
    let current = groups.iter().find(|g| g.name == w.group);
    egui::ComboBox::from_id_salt("mod")
        .selected_text(current.map_or(w.group.clone(), group_label))
        .width(ui.available_width())
        .height(460.0)
        .truncate()
        .show_ui(ui, |ui| mod_list(ui, offer, li, w));
}

/// All mods of a side, by where they come from. Those that can't be on one item with another line are
/// crossed out.
fn mod_list(ui: &mut Ui, offer: &Offer, li: usize, w: &mut Wanted) {
    let class = offer.class;
    let groups = class.pool.groups.iter().enumerate();
    let mut groups: Vec<(usize, &Group)> = groups.filter(|(_, g)| g.side == offer.side).collect();
    groups.sort_by_key(|(_, g)| match g.source {
        Source::Normal => 0,
        Source::Essence => 1,
        Source::Desecration(lich) => 2 + lich.unwrap_or(0),
        Source::Bloodforged => 5,
        Source::Rune(r) => 6 + r,
        Source::Transformed => usize::MAX,
    });
    let mut section = None;
    for (gi, g) in groups {
        if offer.used.contains(&g.name) && g.name != w.group {
            continue;
        }
        if section != Some(g.source) {
            section = Some(g.source);
            ui.horizontal(|ui| {
                heading(ui, &source_text(class, g.source));
                if g.source == Source::Bloodforged {
                    style::warning(ui, tr!("target.no_weights_tip"));
                }
            });
        }
        let new = best_tier(class, gi, g, offer.ilvl);
        let clash = offer.clash(li, &new);
        let mut name = RichText::new(group_label(g));
        if clash.is_some() {
            name = name.strikethrough();
        }
        let text = labelled(ui, icons::mod_item(class, gi), name);
        let entry = egui::Button::selectable(g.name == w.group, text);
        let mut r = ui.add_enabled(clash.is_none(), entry);
        if let Some(other) = clash {
            r = r.on_disabled_hover_text(tr!("target.clash_tip", mod = other));
        }
        if let Some(item) = given_by(class, gi) {
            r = r.on_hover_text(item);
        }
        if r.clicked() && g.name != w.group {
            *w = new;
        }
    }
}

/// The item level that a tier needs, red if the item's is too low.
fn level_label(ui: &mut Ui, level: u32, ilvl: u32) {
    let color: Color32 = if level <= ilvl {
        style::MUTED
    } else {
        style::BAD
    };
    ui.label(RichText::new(tr!("target.ilvl", level = level)).color(color));
}

fn tier_picker(ui: &mut Ui, class: &ItemClass, ilvl: u32, w: &mut Wanted) {
    let mut groups = class.pool.groups.iter().enumerate();
    let Some((gi, g)) = groups.find(|(_, g)| g.name == w.group) else {
        return;
    };
    if g.source != Source::Normal && g.tiers.len() == 1 {
        ui.horizontal_wrapped(|ui| only_tier(ui, class, gi, ilvl));
    } else if class.is_jewel() {
        // One tier only. Say so if there is another way to get the mod.
        let emotion = class.essences.iter().find(|e| e.group == gi);
        let also = emotion.map_or(String::new(), |e| {
            tr!("target.also_from", item = e.currency)
        });
        muted(ui, format!("{}{also}", g.tiers[0].stat));
    } else {
        style::row(ui, |ui| tier_list(ui, class, gi, ilvl, w));
    }
}

/// Where a mod with a single tier comes from.
fn only_tier(ui: &mut Ui, class: &ItemClass, gi: usize, ilvl: u32) {
    let g = &class.pool.groups[gi];
    if let Some(item) = icons::mod_item(class, gi) {
        icons::icon(ui, item, icons::SMALL);
    }
    let from = given_by(class, gi).unwrap_or_else(|| source_text(class, g.source));
    muted(ui, from).on_hover_text(&g.tiers[0].stat);
    if g.source == Source::Bloodforged {
        style::warning(ui, tr!("target.no_weights_tip"));
    }
    // An essence gives its mod at any item level.
    if g.source != Source::Essence {
        level_label(ui, g.tiers[0].level, ilvl);
    }
}

fn tier_list(ui: &mut Ui, class: &ItemClass, gi: usize, ilvl: u32, w: &mut Wanted) {
    let g = &class.pool.groups[gi];
    // All tiers, also those that need a higher item level.
    let tiers = class.tiers(gi, u32::MAX);
    // The worst tier that still counts.
    let mut worst_first = tiers.iter().rev();
    let current = worst_first.find(|(i, _)| g.tiers[*i].level >= w.min_level);
    let text = |&(i, n): &(usize, usize)| {
        format!(
            "T{n}{}: {}",
            if n > 1 { tr!("target.or_better") } else { "" },
            g.tiers[i].stat
        )
    };
    let width = ui.available_width() - 75.0;
    ui.scope(|ui| {
        ui.set_max_width(width);
        egui::ComboBox::from_id_salt("tier")
            .selected_text(current.map_or(tr!("target.choose_tier").to_string(), text))
            .width(width)
            .height(460.0)
            .truncate()
            .show_ui(ui, |ui| {
                egui::Grid::new("tiers")
                    .num_columns(2)
                    .spacing([14.0, 3.0])
                    .show(ui, |ui| {
                        for t in &tiers {
                            let level = g.tiers[t.0].level;
                            let selected = current.is_some_and(|c| c.0 == t.0);
                            if ui.selectable_label(selected, text(t)).clicked() {
                                w.min_level = level;
                            }
                            level_label(ui, level, ilvl);
                            ui.end_row();
                        }
                    });
            });
    });
    if let Some((i, _)) = current {
        level_label(ui, g.tiers[*i].level, ilvl);
    }
}
