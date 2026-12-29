//! The list on the left: solutions, and targets that have none yet.

use crate::icons;
use crate::style;
use eframe::egui::{self, Color32, RichText, Ui};
use poe_calc::data::{Side, Source};
use poe_calc::prices::PriceSet;
use poe_calc::problem::{GameData, ItemClass, NORMAL_QUALITY, Problem, Wanted, group_label};
use poe_calc::solution::{Cache, Entry, Status};
use poe_calc::tr;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct Solutions {
    cache: Arc<Cache>,
    solved: Vec<Entry>,
    /// Targets that were given to the solver, but have no solution.
    unsolved: Vec<(PathBuf, Problem)>,
    saved: Saved,
    /// The one to delete, if the player confirms it.
    deleting: Option<PathBuf>,
}

/// What the player has set in the list, by the file names without the extension.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    collapsed: BTreeSet<String>,
    /// Other bases than the ones that were solved.
    bases: BTreeMap<String, Option<String>>,
}

impl Saved {
    const FILE: &str = "list.json";

    fn load(dir: &Path) -> Saved {
        let text = std::fs::read_to_string(dir.join(Self::FILE)).ok();
        text.and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    fn save(&self, dir: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(dir.join(Self::FILE), text).map_err(|e| format!("{}: {e}", dir.display()))
    }
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into()
}

/// What the list needs to know about the rest of the app.
pub struct Context<'a> {
    pub data: &'a GameData,
    /// The solution on the other pages.
    pub open: Option<&'a Path>,
    pub solving: Option<&'a Problem>,
    pub league: &'a str,
}

/// What the player wants to do with an entry.
pub enum Chosen {
    Open(PathBuf),
    /// Show an unsolved target on the Target page.
    Edit(Problem),
    Delete(PathBuf),
}

impl Solutions {
    pub fn new(cache: Arc<Cache>) -> Solutions {
        Solutions {
            saved: Saved::load(&cache.dir),
            cache,
            solved: Vec::new(),
            unsolved: Vec::new(),
            deleting: None,
        }
    }

    pub fn refresh(&mut self, data: &GameData) {
        self.solved = self.cache.list(data);
        self.unsolved = self.cache.targets();
    }

    /// What was worked on last.
    pub fn newest(&self) -> Option<&Problem> {
        let time = |p: &Path| p.metadata().and_then(|m| m.modified()).ok();
        let solved = self.solved.first().map(|e| (&e.path, &e.header.problem));
        let unsolved = self.unsolved.first().map(|(path, p)| (path, p));
        let both = solved.into_iter().chain(unsolved);
        both.max_by_key(|x| time(x.0)).map(|x| x.1)
    }

    /// The base that the player has chosen for a solution.
    pub fn base(&self, path: &Path) -> Option<&Option<String>> {
        self.saved.bases.get(&stem(path))
    }

    pub fn choose_base(&mut self, path: &Path, base: Option<String>) -> Result<(), String> {
        self.saved.bases.insert(stem(path), base);
        self.save()
    }

    /// Back to the base that was solved. Not saved before the next change.
    pub fn forget_base(&mut self, path: &Path) {
        self.saved.bases.remove(&stem(path));
    }

    fn save(&self) -> Result<(), String> {
        self.saved.save(&self.cache.dir)
    }

    /// Deletes a solution with its craft, or a target.
    pub fn delete(&mut self, path: &Path) -> Result<(), String> {
        let gone = std::fs::remove_file(path);
        let _ = std::fs::remove_file(path.with_extension("craft.json"));
        if gone.is_ok() {
            self.saved.collapsed.remove(&stem(path));
            self.saved.bases.remove(&stem(path));
            let _ = self.save();
        }
        gone.map_err(|e| e.to_string())
    }

    fn lines(&self) -> Vec<Line<'_>> {
        let unsolved = self.unsolved.iter().map(|(path, problem)| Line {
            path,
            problem,
            entry: None,
        });
        let solved = self.solved.iter().map(|e| Line {
            path: &e.path,
            problem: &e.header.problem,
            entry: Some(e),
        });
        unsolved.chain(solved).collect()
    }

    /// An error if what the player has set could not be saved.
    pub fn ui(&mut self, ui: &mut Ui, cx: &Context) -> (Option<Chosen>, Result<(), String>) {
        let mut saved = self.saved.clone();
        let mut deleting = self.deleting.clone();
        let mut chosen = None;
        let lines = self.lines();
        heading(ui, &lines, &mut saved.collapsed);
        if lines.is_empty() {
            style::muted(ui, tr!("app.nothing_yet"));
        }
        // Keep the scroll bar off the buttons.
        ui.spacing_mut().scroll.floating_allocated_width = 9.0;
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                for line in &lines {
                    let one = line.ui(ui, cx, &mut saved.collapsed, &mut deleting);
                    chosen = one.or(chosen.take());
                }
            });
        self.deleting = deleting;
        let mut result = Ok(());
        if saved != self.saved {
            self.saved = saved;
            result = self.save();
        }
        (chosen, result)
    }
}

/// The title, with a button to collapse or expand everything.
fn heading(ui: &mut Ui, lines: &[Line], collapsed: &mut BTreeSet<String>) {
    ui.horizontal(|ui| {
        style::title(ui, tr!("app.solved_items"));
        if lines.is_empty() {
            return;
        }
        style::from_right(ui, |ui| {
            let stems = || lines.iter().map(|l| stem(l.path));
            if stems().all(|s| collapsed.contains(&s)) {
                if ui.add(style::small_button(tr!("app.expand_all"))).clicked() {
                    collapsed.clear();
                }
            } else if ui
                .add(style::small_button(tr!("app.collapse_all")))
                .clicked()
            {
                *collapsed = stems().collect();
            }
        });
    });
}

/// One entry: a solution, or a target without one.
struct Line<'a> {
    path: &'a PathBuf,
    problem: &'a Problem,
    entry: Option<&'a Entry>,
}

/// What is special about an entry, in a word and in a sentence.
struct Tag {
    text: &'static str,
    color: Color32,
    why: &'static str,
}

impl Line<'_> {
    fn ui(
        &self,
        ui: &mut Ui,
        cx: &Context,
        collapsed: &mut BTreeSet<String>,
        deleting: &mut Option<PathBuf>,
    ) -> Option<Chosen> {
        let mut chosen = None;
        let tag = self.tag(cx);
        let open = cx.open == Some(self.path.as_path());
        let folded = collapsed.contains(&stem(self.path));
        let r = style::entry(ui, open, |ui| {
            self.head(ui, cx, collapsed, deleting);
            if deleting.as_ref() == Some(self.path) {
                match self.question(ui) {
                    Some(true) => chosen = deleting.take().map(Chosen::Delete),
                    Some(false) => *deleting = None,
                    None => {}
                }
            }
            let wanted = wanted_mods(cx.data, self.problem);
            if folded {
                names(ui, &wanted);
                return;
            }
            mods(ui, wanted);
            if let Some(t) = &tag {
                style::tag(ui, t.text, t.color);
            }
        });
        let r = r.on_hover_text(self.tip(cx, tag.as_ref()));
        if r.clicked() {
            chosen = Some(match self.entry {
                Some(_) => Chosen::Open(self.path.clone()),
                None => Chosen::Edit(self.problem.clone()),
            });
        }
        r.context_menu(|ui| {
            if ui.button(tr!("app.delete")).clicked() {
                *deleting = Some(self.path.clone());
                ui.close();
            }
        });
        chosen
    }

    /// The first line: a sign to fold the entry, its name, its cost and × to delete it.
    fn head(
        &self,
        ui: &mut Ui,
        cx: &Context,
        collapsed: &mut BTreeSet<String>,
        deleting: &mut Option<PathBuf>,
    ) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            fold(ui, collapsed, &stem(self.path));
            style::from_right(ui, |ui| {
                let cross = egui::Button::new(style::quiet(RichText::new("×")));
                if ui
                    .add(cross.small().frame(false))
                    .on_hover_text(tr!("app.delete"))
                    .clicked()
                {
                    *deleting = Some(self.path.clone());
                }
                if let Some(h) = self.entry.map(|e| &e.header) {
                    icons::price(ui, "", h.overview.expected, h.divine, |t| {
                        t.strong().color(style::GOLD)
                    });
                }
                // What is left of the line.
                let left = egui::Layout::left_to_right(egui::Align::Center);
                ui.with_layout(left, |ui| {
                    let class = cx.data.class(&self.problem.class);
                    let name =
                        class.map_or(self.problem.class.clone(), |c| base_name(c, self.problem));
                    ui.add(egui::Label::new(RichText::new(name).strong()).truncate());
                });
            });
        });
    }

    /// Asks before deleting: yes, no, or no answer yet.
    fn question(&self, ui: &mut Ui) -> Option<bool> {
        let question = if self.entry.is_some() {
            tr!("app.delete_question")
        } else {
            tr!("app.delete_target_question")
        };
        ui.add(egui::Label::new(question).wrap());
        ui.horizontal(|ui| {
            let yes = RichText::new(tr!("app.delete_yes")).color(style::BAD);
            let yes = ui.button(yes).clicked();
            let no = ui.button(tr!("common.cancel")).clicked();
            (yes || no).then_some(yes)
        })
        .inner
    }

    fn tag(&self, cx: &Context) -> Option<Tag> {
        let tag = |text, color, why| Some(Tag { text, color, why });
        let Some(e) = self.entry else {
            return if cx.solving == Some(self.problem) {
                tag(tr!("app.being_solved"), style::GOLD, "")
            } else {
                tag(
                    tr!("app.not_solved_yet"),
                    style::LOW,
                    tr!("app.not_solved_yet_tip"),
                )
            };
        };
        let other_league =
            || PriceSet::league_of(&e.header.price_label).is_some_and(|l| l != cx.league);
        match e.status {
            Status::Current => None,
            Status::OtherPrices if other_league() => tag(
                tr!("app.other_league"),
                style::MUTED,
                tr!("app.other_league_tip"),
            ),
            Status::OtherPrices => tag(
                tr!("app.older_prices"),
                style::MUTED,
                tr!("app.older_prices_tip"),
            ),
            Status::Outdated => tag(tr!("app.outdated"), style::LOW, tr!("app.outdated_tip")),
        }
    }

    /// How it was solved.
    fn tip(&self, cx: &Context, tag: Option<&Tag>) -> String {
        let p = self.problem;
        let divine = self.entry.map_or_else(
            || cx.data.prices.get("Divine Orb").unwrap_or(f64::MAX),
            |e| e.header.divine,
        );
        let mut tip = tr!(
            "app.entry_tip",
            level = p.ilvl,
            price = style::money(p.base_price, divine)
        );
        if let Some(r) = &p.rising {
            let later = style::money(r.later, divine);
            tip.insert_str(
                tip.len() - 1,
                &tr!("app.entry_tip_rising", later = later, number = r.place()),
            );
        }
        let methods = methods(p);
        if !methods.is_empty() {
            tip += &tr!("app.entry_tip_with", methods = methods.join(", "));
        }
        if let Some(e) = self.entry {
            tip += &tr!("common.prices_from", source = e.header.price_label);
        }
        if let Some(t) = tag {
            tip = format!("{}\n{}", tip.trim_end(), t.why);
        }
        tip
    }
}

/// The optional methods that a target allows.
fn methods(p: &Problem) -> Vec<&'static str> {
    let m = &p.methods;
    [
        (m.forgemarks, tr!("app.with_forgemarks")),
        (m.fracturing, tr!("app.with_fracturing")),
        (m.catalysts, tr!("app.with_catalysts")),
        (m.fluxes, tr!("app.with_fluxes")),
        (m.aldur, tr!("app.with_aldur")),
        (m.extra_suffix, "Serle's Triumph"),
        (m.rune, "Astrid's Creativity"),
        (m.lock, "Hinekora's Lock"),
    ]
    .iter()
    .filter(|x| x.0)
    .map(|x| x.1)
    .collect()
}

/// The sign that collapses an entry or expands it again.
fn fold(ui: &mut Ui, collapsed: &mut BTreeSet<String>, name: &str) {
    let folded = collapsed.contains(name);
    let (_, r) = ui.allocate_exact_size(egui::vec2(10.0, 16.0), egui::Sense::click());
    let openness = if folded { 0.0 } else { 1.0 };
    egui::collapsing_header::paint_default_icon(ui, openness, &r);
    let tip = if folded {
        tr!("app.expand_tip")
    } else {
        tr!("app.collapse_tip")
    };
    if r.on_hover_text(tip).clicked() && !collapsed.remove(name) {
        collapsed.insert(name.into());
    }
}

/// A wanted mod of a solved item.
struct WantedMod {
    side: Side,
    /// E.g. "T3+"; empty for mods that have no tiers.
    tier: String,
    /// What gives a mod that has no tiers.
    item: Option<String>,
    name: String,
}

/// The target lines, prefixes first: how many of which mods.
type WantedLines = Vec<(usize, Vec<WantedMod>)>;

fn wanted_mods(data: &GameData, p: &Problem) -> WantedLines {
    let Ok(class) = data.class(&p.class) else {
        return Vec::new();
    };
    let wanted = |w: &Wanted| {
        let gi = class.pool.groups.iter().position(|g| g.name == w.group)?;
        let g = &class.pool.groups[gi];
        let tier = if g.source == Source::Normal && !class.is_jewel() {
            let first = g.tiers.iter().position(|t| t.level >= w.min_level)?;
            let n = g.tiers.len() - first;
            format!("T{n}{}", if n > 1 { "+" } else { "" })
        } else {
            String::new()
        };
        Some(WantedMod {
            side: g.side,
            tier,
            item: icons::mod_item(class, gi).map(str::to_string),
            name: group_label(g),
        })
    };
    let p = p.with_mods_apart(class);
    let lines = p.lines.iter();
    let mut lines: WantedLines = lines
        .map(|l| (l.count, l.mods.iter().filter_map(wanted).collect()))
        .collect();
    for (side, open) in [Side::Prefix, Side::Suffix].into_iter().zip(p.open) {
        if open > 0 {
            let name = match side {
                Side::Prefix => tr!("app.open_prefixes", count = open),
                Side::Suffix => tr!("app.open_suffixes", count = open),
            };
            let (tier, item) = (String::new(), None);
            lines.push((
                1,
                vec![WantedMod {
                    side,
                    tier,
                    item,
                    name,
                }],
            ));
        }
    }
    lines.sort_by_key(|(_, mods)| mods.first().is_some_and(|m| m.side == Side::Suffix));
    lines
}

/// The wanted mods of a collapsed entry, in one line.
fn names(ui: &mut Ui, wanted: &WantedLines) {
    let names = wanted.iter().flat_map(|l| &l.1);
    let names: Vec<&str> = names.map(|m| m.name.as_str()).collect();
    let names = RichText::new(names.join(", ")).size(12.5);
    ui.add(egui::Label::new(style::quiet(names)).truncate());
}

fn mods(ui: &mut Ui, wanted: WantedLines) {
    // Most jewels have nothing to show in front of the mods.
    let mut all = wanted.iter().flat_map(|l| &l.1);
    let front = all.any(|m| !m.tier.is_empty() || m.item.is_some());
    for (count, mods) in wanted {
        let rows = |ui: &mut Ui| {
            for m in &mods {
                let tier = front.then_some(m.tier.as_str());
                style::mod_row(ui, m.side, tier, m.item.as_deref(), &m.name);
            }
        };
        if mods.len() > 1 {
            style::group(ui, &tr!("app.of_these", count = count), rows);
        } else {
            rows(ui);
        }
    }
}

/// The item type, or the base where it makes a difference to the solver. Ordinary bases of a type
/// share their solutions.
pub fn base_name(class: &ItemClass, p: &Problem) -> String {
    let differs = class.bases.iter().find(|b| {
        Some(&b.name) == p.base.as_ref()
            && (b.max_quality != NORMAL_QUALITY || b.max_affixes() != class.normal_affixes())
    });
    differs.map_or(&class.name, |b| &b.name).clone()
}
