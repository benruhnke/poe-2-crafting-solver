//! The plan by progress: what to do with which item, one table per number of finished mods.

use crate::icons;
use crate::style::{self, money, muted, number};
use eframe::egui::{self, Color32, RichText, Ui};

use poe_calc::data::Side;
use poe_calc::problem::{Consumed, ItemClass, Problem, Recipe, group_label, label_with_side};
use poe_calc::solution::{Header, Situation, Stage};
use poe_calc::tr;

/// The name of the action that gives an item up.
const RESTART: &str = "Restart";
/// Rows per table at most, and the share of the costs they have to explain.
const ROWS: usize = 8;
const ENOUGH: f64 = 0.95;

/// Room for a picture of an item.
const PICTURE: f32 = icons::SMALL + 2.0;

/// A wanted mod on an item.
#[derive(Clone, Debug, PartialEq)]
struct Has {
    name: String,
    side: Side,
    low: bool,
    fractured: bool,
}

/// The least and the most mods of a kind, e.g. "other suffixes".
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Range(usize, usize);

/// An item, taken apart from its description in the solution.
#[derive(Clone, Debug, PartialEq)]
struct Look {
    rarity: String,
    wanted: Vec<Has>,
    /// By kind and side, see `kinds`.
    counts: [Range; 6],
    /// Everything else.
    notes: Vec<String>,
}

/// One row: similar items with the same next step.
#[derive(Clone, Debug)]
struct Row<'a> {
    look: Look,
    action: &'a str,
    uses: f64,
    spend: f64,
    /// Expected cost from here on.
    remaining: f64,
}

/// The kinds of mods that are only counted, as in the descriptions: each with its words for one and
/// for many.
fn kinds() -> [[String; 2]; 6] {
    let sides = [
        [tr!("common.prefix"), tr!("common.prefixes")],
        [tr!("common.suffix"), tr!("common.suffixes")],
    ];
    let kinds = [
        tr!("state.other"),
        tr!("state.useless_fractured"),
        tr!("state.forgemarked"),
    ];
    std::array::from_fn(|i| sides[i % 2].map(|side| format!("{} {side}", kinds[i / 2])))
}

impl Look {
    /// `names`: all mods of the item class. What isn't recognised ends up in the notes.
    fn parse(text: &str, names: &[(String, Side)]) -> Look {
        let (rarity, mut rest) = text.split_once(": ").unwrap_or(("", text));
        let mut look = Look {
            rarity: rarity.into(),
            wanted: Vec::new(),
            counts: Default::default(),
            notes: Vec::new(),
        };
        let kinds = kinds();
        while !rest.is_empty() {
            if let Some((has, len)) = Has::parse(rest, names) {
                look.wanted.push(has);
                rest = &rest[len..];
            } else {
                let part = rest.split(", ").next().unwrap_or(rest);
                rest = &rest[part.len()..];
                let count = part.split_once(' ').and_then(|(n, kind)| {
                    let kind = kinds.iter().position(|k| k.iter().any(|k| k == kind))?;
                    Some((n.parse().ok()?, kind))
                });
                match count {
                    Some((n, kind)) => look.counts[kind] = Range(n, n),
                    None if part == tr!("state.no_mods") => {}
                    None => look.notes.push(part.into()),
                }
            }
            rest = rest.strip_prefix(", ").unwrap_or(rest);
        }
        look
    }

    /// Do they differ in the numbers of mods at most?
    fn similar(&self, other: &Look) -> bool {
        self.rarity == other.rarity && self.wanted == other.wanted && self.notes == other.notes
    }

    fn join(&mut self, other: &Look) {
        for (a, b) in self.counts.iter_mut().zip(other.counts) {
            *a = Range(a.0.min(b.0), a.1.max(b.1));
        }
    }

    fn contains(&self, other: &Look) -> bool {
        let mut pairs = self.counts.iter().zip(other.counts);
        self.similar(other) && pairs.all(|(a, b)| a.0 <= b.0 && b.1 <= a.1)
    }

    /// The mods besides the wanted ones, in words.
    fn others(&self) -> String {
        let counts = self.counts.iter().zip(kinds());
        let counts = counts.filter(|(r, _)| r.1 > 0).map(|(r, [one, many])| {
            let n = if r.0 == r.1 {
                r.0.to_string()
            } else {
                format!("{}–{}", r.0, r.1)
            };
            format!("{n} {}", if r.1 == 1 { one } else { many })
        });
        let mut parts: Vec<String> = counts.collect();
        parts.extend(self.notes.iter().cloned());
        parts.join(", ")
    }
}

impl Has {
    /// A wanted mod at the start of the text, and how long it is there.
    fn parse(text: &str, names: &[(String, Side)]) -> Option<(Has, usize)> {
        let mut best: Option<(Has, usize)> = None;
        for (name, side) in names.iter().filter(|n| text.contains(&n.0)) {
            for fractured in [false, true] {
                let lock = if fractured {
                    tr!("state.fractured")
                } else {
                    ""
                };
                for low in [false, true] {
                    let whole = if low {
                        tr!("state.low_tier", mod = name, lock = lock)
                    } else {
                        format!("{name}{lock}")
                    };
                    let after = text.strip_prefix(&whole);
                    if after.is_some_and(|a| a.is_empty() || a.starts_with(", "))
                        && best.as_ref().is_none_or(|b| whole.len() > b.1)
                    {
                        let has = Has {
                            name: name.clone(),
                            side: *side,
                            low,
                            fractured,
                        };
                        best = Some((has, whole.len()));
                    }
                }
            }
        }
        best
    }
}

/// Puts similar items with the same next step together, unless another step lies in between.
fn rows<'a>(situations: &'a [Situation], names: &[(String, Side)]) -> Vec<Row<'a>> {
    let all: Vec<Row> = situations
        .iter()
        .map(|s| Row {
            look: Look::parse(&s.item, names),
            action: &s.action,
            uses: s.uses,
            spend: s.spend,
            remaining: s.remaining,
        })
        .collect();
    let mut rows: Vec<Row> = Vec::new();
    for x in &all {
        let same = rows.iter_mut().find_map(|r| {
            if r.action != x.action || !r.look.similar(&x.look) {
                return None;
            }
            let mut look = r.look.clone();
            look.join(&x.look);
            let clash = |o: &Row| o.action != x.action && look.contains(&o.look);
            (!all.iter().any(clash)).then_some((r, look))
        });
        match same {
            Some((r, look)) => {
                let uses = r.uses + x.uses;
                r.remaining = (r.remaining * r.uses + x.remaining * x.uses) / uses;
                (r.uses, r.look) = (uses, look);
                r.spend += x.spend;
            }
            None => rows.push(x.clone()),
        }
    }
    rows
}

/// What a stage shows.
struct Table<'a> {
    /// From the first step to the last one.
    rows: Vec<Row<'a>>,
    /// Items to give up, most frequent first.
    discards: Vec<Row<'a>>,
    /// How many rows are left out, and their share of the costs.
    hidden: (usize, f64),
}

impl<'a> Table<'a> {
    fn new(stage: &'a Stage, names: &[(String, Side)]) -> Self {
        let (mut discards, mut rows): (Vec<_>, Vec<_>) = rows(&stage.situations, names)
            .into_iter()
            .partition(|r| r.action == RESTART);
        discards.sort_by(|a, b| b.uses.total_cmp(&a.uses));
        rows.sort_by(|a, b| b.spend.total_cmp(&a.spend));
        let total: f64 = rows.iter().map(|r| r.spend).sum();
        let mut sum = 0.0;
        let shown = rows.iter().take(ROWS).take_while(|r| {
            let more = sum < ENOUGH * total;
            sum += r.spend;
            more
        });
        let left_out = rows.split_off(shown.count());
        let cost: f64 = left_out.iter().map(|r| r.spend).sum();
        // The solver's names, in the order in which an item gets there.
        let rarity = |r: &Row| {
            let order = ["Normal", "Magic", "Rare"];
            order.iter().position(|&x| x == r.look.rarity)
        };
        rows.sort_by(|a, b| {
            let cost = b.remaining.total_cmp(&a.remaining);
            rarity(a).cmp(&rarity(b)).then(cost)
        });
        Table {
            rows,
            discards,
            hidden: (left_out.len(), cost / stage.spend.max(f64::MIN_POSITIVE)),
        }
    }
}

/// The whole card.
pub fn ui(ui: &mut Ui, h: &Header, recipes: &[Recipe], class: Option<&ItemClass>) {
    let o = &h.overview;
    let names = class.map_or(Vec::new(), |c| names(c, &h.problem));
    style::card(ui, |ui| {
        style::title_info(ui, tr!("overview.progress"), tr!("overview.progress_tip"));
        let total: usize = h.problem.lines.iter().map(|l| l.count).sum();
        for s in &o.stages {
            let share = 100.0 * s.spend / o.expected;
            let head = tr!(
                "overview.progress_stage",
                done = s.done,
                total = total,
                spent = money(s.spend, h.divine),
                share = format!("{:.0}", share),
                discarded = number(s.discards)
            );
            egui::CollapsingHeader::new(RichText::new(head).strong())
                .id_salt(s.done)
                .default_open(share >= 25.0)
                .show(ui, |ui| stage(ui, h, recipes, s, &Table::new(s, &names)));
        }
    });
}

/// All mods of a class. Some exist as a prefix and as a suffix with one name, so the wanted ones come
/// first: the first mod with the name counts.
fn names(class: &ItemClass, target: &Problem) -> Vec<(String, Side)> {
    let wanted = |name: &str| {
        let mut mods = target.lines.iter().flat_map(|l| &l.mods);
        mods.any(|w| w.group == name)
    };
    let mut groups: Vec<_> = class.pool.groups.iter().collect();
    groups.sort_by_key(|g| !wanted(&g.name));
    let names = groups.iter().map(|g| (group_label(g), g.side));
    // As they are called if both are wanted.
    let with_side = groups.iter().map(|g| (label_with_side(g), g.side));
    names.chain(with_side).collect()
}

fn stage(ui: &mut Ui, h: &Header, recipes: &[Recipe], s: &Stage, table: &Table) {
    let items = |action: &str| {
        let recipe = recipes.iter().find(|r| r.action.name == action);
        recipe.map_or(&[][..], |r| &r.items)
    };
    // All names of the steps start at the same place.
    let pictures = table.rows.iter().map(|r| items(r.action).len()).max();
    let pictures = pictures.unwrap_or(0) as f32 * PICTURE;
    let w = ui.available_width() - pictures - 210.0;
    style::table(ui, ("stage", s.done), h.overview.expected.to_bits())
        .num_columns(4)
        .striped(true)
        .spacing([18.0, 8.0])
        .show(ui, |ui| {
            for (head, tip) in [
                (tr!("overview.item"), ""),
                (tr!("overview.do_this"), ""),
                (
                    tr!("overview.progress_times"),
                    tr!("overview.progress_times_tip"),
                ),
                (
                    tr!("overview.progress_spent"),
                    tr!("overview.progress_spent_tip"),
                ),
            ] {
                let r = muted(ui, head);
                if !tip.is_empty() {
                    r.on_hover_text(tip);
                }
            }
            ui.end_row();
            let discard = style::quiet(RichText::new(style::action_name(RESTART)));
            let end = |ui: &mut Ui, uses: f64, spend: f64| {
                ui.label(number(uses));
                icons::price(ui, "", spend, h.divine, |t| t);
                ui.end_row();
            };
            for r in &table.rows {
                item(ui, &r.look, 0.62 * w);
                step(
                    ui,
                    items(r.action),
                    pictures,
                    0.38 * w,
                    style::action_name(r.action).into(),
                );
                end(ui, r.uses, r.spend);
            }
            match &table.discards[..] {
                [] => {}
                [one] => {
                    item(ui, &one.look, 0.62 * w);
                    step(ui, &[], pictures, 0.38 * w, discard.clone());
                    end(ui, one.uses, one.spend);
                }
                many => {
                    ui.horizontal(|ui| {
                        muted(ui, tr!("overview.progress_useless"));
                        style::info(ui, &examples(many));
                    });
                    step(ui, &[], pictures, 0.38 * w, discard.clone());
                    let sum = |f: fn(&Row) -> f64| many.iter().map(f).sum();
                    end(ui, sum(|r| r.uses), sum(|r| r.spend));
                }
            }
        });
    if table.hidden.0 > 0 {
        let text = tr!(
            "overview.progress_rare",
            count = table.hidden.0,
            share = format!("{:.0}", (100.0 * table.hidden.1).max(1.0))
        );
        ui.label(style::quiet(RichText::new(text)));
    }
}

/// What to do, with pictures of what it uses. `pictures`: room for them, `width`: for the name.
fn step(ui: &mut Ui, items: &[Consumed], pictures: f32, width: f32, name: RichText) {
    // With the height of the whole text from the start, everything is centred on it.
    let text = egui::WidgetText::from(name).into_galley(
        ui,
        Some(egui::TextWrapMode::Wrap),
        width,
        egui::TextStyle::Body,
    );
    let height = text.size().y.max(icons::SMALL);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    let size = egui::vec2(pictures + 6.0 + text.size().x, height);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.set_min_height(height);
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.allocate_ui_with_layout(egui::vec2(pictures, icons::SMALL), layout, |ui| {
            ui.set_min_width(pictures);
            // Next to the name.
            ui.add_space(pictures - items.len() as f32 * PICTURE);
            icons::items(ui, items, icons::SMALL);
        });
        ui.label(text);
    });
}

/// The items that are given up most, for a tooltip.
fn examples(rows: &[Row]) -> String {
    let lines = rows.iter().take(8).map(|r| {
        let names = r.look.wanted.iter().map(|m| {
            let lock = if m.fractured {
                tr!("state.fractured")
            } else {
                ""
            };
            if m.low {
                tr!("state.low_tier", mod = m.name, lock = lock)
            } else {
                format!("{}{lock}", m.name)
            }
        });
        let mut parts: Vec<String> = names.collect();
        parts.push(r.look.others());
        parts.retain(|p| !p.is_empty());
        format!(
            "{} × {}: {}",
            number(r.uses),
            r.look.rarity,
            parts.join(", ")
        )
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// The wanted mods as coloured labels, and the rest in one quiet line below.
fn item(ui: &mut Ui, look: &Look, width: f32) {
    ui.vertical(|ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing = egui::vec2(5.0, 3.0);
        let color = match look.rarity.as_str() {
            "Magic" => style::MAGIC,
            "Rare" => style::RARE,
            _ => Color32::WHITE,
        };
        let others = look.others();
        ui.horizontal_wrapped(|ui| {
            if !look.rarity.is_empty() {
                ui.label(RichText::new(&look.rarity).color(color));
            }
            for m in &look.wanted {
                mod_label(ui, m);
            }
            if look.wanted.is_empty() {
                let text = if others.is_empty() {
                    tr!("state.no_mods")
                } else {
                    &others
                };
                ui.label(style::quiet(RichText::new(text)));
            }
        });
        if !look.wanted.is_empty() && !others.is_empty() {
            let text = RichText::new(format!("+ {others}")).size(13.0);
            ui.add(egui::Label::new(style::quiet(text)).wrap());
        }
    });
}

fn mod_label(ui: &mut Ui, m: &Has) {
    let lock = if m.fractured {
        tr!("state.fractured")
    } else {
        ""
    };
    let (text, color) = if m.low {
        (tr!("state.low_tier", mod = m.name, lock = lock), style::LOW)
    } else {
        (format!("{}{lock}", m.name), style::GOOD)
    };
    style::mod_tag(ui, m.side, RichText::new(text).size(13.0).color(color));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Vec<(String, Side)> {
        [
            ("Physical Damage", Side::Prefix),
            ("Physical Damage, Accuracy Rating", Side::Prefix),
            ("Strength", Side::Suffix),
        ]
        .map(|(n, s)| (n.to_string(), s))
        .into()
    }

    /// The description of an item with these numbers of other mods.
    fn text(mods: &str, prefixes: usize, suffixes: usize) -> String {
        let [p, _, _, _, _, _] = kinds();
        let [_, s, _, _, _, _] = kinds();
        let count = |n: usize, [one, many]: [String; 2]| match n {
            0 => String::new(),
            1 => format!(", 1 {one}"),
            n => format!(", {n} {many}"),
        };
        format!("Rare: {mods}{}{}", count(prefixes, p), count(suffixes, s))
    }

    fn situation(item: String, action: &str, spend: f64) -> Situation {
        Situation {
            item,
            action: action.into(),
            uses: 1.0,
            spend,
            remaining: 1.0,
        }
    }

    #[test]
    fn descriptions_are_taken_apart() {
        let low = tr!("state.low_tier", mod = "Strength", lock = "");
        let mods = format!(
            "Physical Damage, Accuracy Rating{}, Physical Damage, {low}",
            tr!("state.fractured")
        );
        let desecrated = tr!("state.desecrated");
        let look = Look::parse(&format!("{}, {desecrated}", text(&mods, 1, 2)), &names());
        assert_eq!(look.rarity, "Rare");
        let found: Vec<_> = (look.wanted.iter())
            .map(|m| (m.name.as_str(), m.side, m.low, m.fractured))
            .collect();
        assert_eq!(
            found,
            [
                (
                    "Physical Damage, Accuracy Rating",
                    Side::Prefix,
                    false,
                    true
                ),
                ("Physical Damage", Side::Prefix, false, false),
                ("Strength", Side::Suffix, true, false),
            ]
        );
        assert_eq!(look.counts[..2], [Range(1, 1), Range(2, 2)]);
        assert_eq!(look.notes, [desecrated]);
    }

    #[test]
    fn similar_items_share_a_row() {
        let at = |n: usize, action: &str| situation(text("Strength", 0, n), action, 1.0);
        let list = [at(1, "Exalt"), at(3, "Exalt"), at(2, "Exalt")];
        let found = rows(&list, &names());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].look.counts[1], Range(1, 3));
        assert_eq!((found[0].uses, found[0].spend), (3.0, 3.0));
        // Not if something else is to be done in between.
        let list = [at(1, "Exalt"), at(3, "Exalt"), at(2, "Chaos")];
        assert_eq!(rows(&list, &names()).len(), 3);
    }

    #[test]
    fn rare_items_are_left_out() {
        let item = |i: usize| text("Strength", i % 4, i / 4);
        let costs = [50.0, 30.0, 17.0, 2.0, 1.0];
        let situations = (costs.iter().enumerate())
            .map(|(i, c)| situation(item(i), &format!("Step {i}"), *c))
            .chain([situation(item(9), RESTART, 0.1)])
            .collect();
        let stage = Stage {
            done: 0,
            spend: 100.0,
            discards: 1.0,
            situations,
        };
        let table = Table::new(&stage, &names());
        assert_eq!((table.rows.len(), table.discards.len()), (3, 1));
        assert_eq!(table.hidden.0, 2);
        assert!((table.hidden.1 - 0.03).abs() < 1e-9);
    }
}
