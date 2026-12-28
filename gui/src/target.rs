//! Target screen: describe the item, choose the methods, start the solver.

use crate::Market;
use crate::icons::{self, labelled};
use crate::overview::trade_button;
use crate::paste;
use crate::style::{self, money, muted, number};
use eframe::egui::{self, RichText, Ui};
use poe_calc::craft::side_name;
use poe_calc::data::{Group, Side, Source};
use poe_calc::import::read_target;
use poe_calc::model::Rarity;
use poe_calc::prices::MIN_AGE;
use poe_calc::problem::{
    Detail, FLUXES, GameData, ItemClass, LOCK, Line, Methods, NORMAL_QUALITY, Problem,
    SUFFIX_RUNE_ITEM, Wanted, group_label, is_mixed_group, sockets, takes_catalysts,
};
use poe_calc::rising::{LOOK_UP, Rising};
use poe_calc::solution::Cache;
use poe_calc::solve::Progress;
use poe_calc::tr;
use poe_calc::trade;

pub struct TargetScreen {
    pub problem: Problem,
    pub memory_gb: f64,
    /// For which problem the fields below were computed.
    checked: Option<Problem>,
    error: Option<String>,
    solved: bool,
    /// Text in the search field of the base list.
    base_search: String,
    base_currency: Currency,
    /// The last values, for when the option is turned on again.
    rising: Option<Rising>,
    /// What to check about the pasted item.
    notes: Vec<String>,
    /// Why the last text could not be pasted.
    paste_error: Option<String>,
}

/// In what the player enters the price of the base. The solver counts in Exalted Orbs.
struct Currency {
    item: &'static str,
    /// Its price in Exalted Orbs.
    rate: f64,
}

pub enum Request {
    Solve(Problem),
    Open(Problem),
    Cancel,
    /// Download new prices.
    Prices,
    League(String),
}

/// The target before anything is chosen.
fn empty() -> Problem {
    Problem {
        class: "crossbow".into(),
        ilvl: 82,
        base: None,
        base_price: 1.0,
        rising: None,
        lines: Vec::new(),
        methods: Methods {
            essences: true,
            desecration: true,
            forgemarks: true,
            fracturing: false,
            rune: false,
            catalysts: true,
            lock: false,
            fluxes: true,
            aldur: false,
            extra_suffix: false,
        },
        detail: Detail::Fast,
    }
}

impl TargetScreen {
    pub fn new() -> Self {
        TargetScreen {
            problem: empty(),
            memory_gb: 8.0,
            checked: None,
            error: None,
            solved: false,
            base_search: String::new(),
            base_currency: Currency {
                item: "Exalted Orb",
                rate: 1.0,
            },
            rising: None,
            notes: Vec::new(),
            paste_error: None,
        }
    }

    /// Show another target.
    pub fn show(&mut self, problem: Problem) {
        self.problem = problem;
        self.notes.clear();
        self.paste_error = None;
    }

    fn paste(&mut self, text: &str, data: &GameData) {
        match read_target(text, data, &self.problem) {
            Ok((target, notes)) => {
                self.show(target);
                self.notes = notes;
            }
            Err(e) => self.paste_error = Some(e),
        }
    }

    /// What came of the last pasted text.
    fn paste_notes(&mut self, ui: &mut Ui) {
        if self.notes.is_empty() && self.paste_error.is_none() {
            return;
        }
        let mut hide = false;
        style::card(ui, |ui| {
            ui.horizontal_top(|ui| {
                hide = style::cross(ui)
                    .on_hover_text(tr!("target.hide_notes"))
                    .clicked();
                ui.vertical(|ui| {
                    ui.add_space(5.0); // next to the middle of the button
                    if let Some(e) = &self.paste_error {
                        ui.label(RichText::new(e).color(style::BAD));
                    }
                    for note in &self.notes {
                        ui.label(RichText::new(note).color(style::LOW));
                    }
                });
            });
        });
        if hide {
            self.notes.clear();
            self.paste_error = None;
        }
    }

    /// Look again whether the problem is in the cache.
    pub fn recheck(&mut self) {
        self.checked = None;
    }

    fn check(&mut self, data: &GameData, cache: &Cache) {
        if self.checked.as_ref() == Some(&self.problem) {
            return;
        }
        self.error = self.problem.check(data).err();
        self.solved = self.error.is_none() && cache.find(&self.problem, data).is_some();
        if self.error.is_none() {
            self.error = self.problem.recipes(data).err();
        }
        self.checked = Some(self.problem.clone());
    }

    pub fn ui(
        &mut self,
        ui: &mut Ui,
        data: &GameData,
        cache: &Cache,
        market: &Market,
        running: Option<(&Problem, Progress, f64)>,
    ) -> Option<Request> {
        // Always allowed, also for targets from when that was a choice.
        self.problem.methods.essences = true;
        self.problem.methods.desecration = true;
        if let Some(text) = paste::pasted(ui) {
            self.paste(&text, data);
        }
        self.check(data, cache);
        let mut request = None;
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                self.paste_notes(ui);
                style::card(ui, |ui| self.base(ui, data, &market.set.league));
                let Ok(class) = data.class(&self.problem.class) else {
                    return;
                };
                let sides = [Side::Prefix, Side::Suffix];
                // One above the other if there is no room side by side.
                if ui.available_width() < 520.0 {
                    for side in sides {
                        ui.push_id(side as usize, |ui| {
                            style::card(ui, |ui| self.lines(ui, class, side));
                        });
                    }
                } else {
                    ui.columns(2, |cols| {
                        for (ui, side) in cols.iter_mut().zip(sides) {
                            style::card(ui, |ui| self.lines(ui, class, side));
                        }
                    });
                }
                style::card(ui, |ui| self.methods(ui, data));
                style::card(ui, |ui| request = self.start(ui, data, running));
                style::card(ui, |ui| {
                    if let Some(r) = prices(ui, market) {
                        request = Some(r);
                    }
                });
            });
        request
    }

    fn base(&mut self, ui: &mut Ui, data: &GameData, league: &str) {
        style::row(ui, |ui| {
            style::title(ui, tr!("target.base_item"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                paste::button(ui, tr!("target.paste_item_tip"));
            });
        });
        style::row_wrapped(ui, |ui| {
            if let Some(class) = class_picker(ui, data, &self.problem.class) {
                self.problem.class = class;
                if data
                    .class(&self.problem.class)
                    .is_ok_and(ItemClass::is_jewel)
                {
                    // Not shown: every item level is enough.
                    self.problem.ilvl = empty().ilvl;
                }
                self.problem.base = None;
                self.problem.lines.clear();
                self.notes.clear();
            }
            if let Ok(class) = data.class(&self.problem.class)
                && !class.bases.is_empty()
                && !class.is_jewel()
            {
                let search = &mut self.base_search;
                base_picker(ui, class, None, search, &mut self.problem.base);
            }
        });
        let jewel = data
            .class(&self.problem.class)
            .is_ok_and(ItemClass::is_jewel);
        style::row_wrapped(ui, |ui| {
            if !jewel {
                ui.label(tr!("target.item_level"));
                ui.add(egui::DragValue::new(&mut self.problem.ilvl).range(65..=100));
            }
            if let Ok(class) = data.class(&self.problem.class)
                && !self.problem.lines.is_empty()
            {
                let min = self.problem.min_ilvl(class);
                let enough = self.problem.ilvl >= min;
                if !enough {
                    ui.label(RichText::new(tr!("target.needs_level", min = min)).color(style::BAD));
                    if ui.button(tr!("target.use_level", min = min)).clicked() {
                        self.problem.ilvl = min;
                    }
                }
            }
            if !jewel {
                ui.add_space(12.0);
            }
            let class = data.class(&self.problem.class).ok();
            let start = class.and_then(|c| self.problem.start_rarity(c).ok());
            let start = start.unwrap_or(Rarity::Normal);
            ui.label(tr!("target.base_price", rarity = format!("{:?}", start)));
            let p = &mut self.problem;
            let later = p.rising.as_mut().map(|r| &mut r.later);
            self.base_currency
                .refresh(data, [Some(&mut p.base_price), later]);
            self.base_currency.price(ui, &mut p.base_price);
            let later = p.rising.as_mut().map(|r| &mut r.later);
            self.base_currency
                .choose(ui, data, [Some(&mut p.base_price), later]);
            let special = match start {
                Rarity::Normal => "",
                Rarity::Magic => tr!("target.base_price_magic_tip"),
                Rarity::Rare => tr!("target.base_price_rare_tip"),
            };
            style::info(ui, &tr!("target.base_price_tip", special = special));
            if let Some(class) = class {
                trade_button(
                    ui,
                    false,
                    league,
                    trade::base_link(class, &self.problem, league),
                );
            }
        });
        self.rising(ui, data);
        let Ok(class) = data.class(&self.problem.class) else {
            return;
        };
        let base = class
            .bases
            .iter()
            .find(|b| Some(&b.name) == self.problem.base.as_ref());
        if let Some(b) = base {
            let mut facts = b.implicits.clone();
            if b.max_quality != NORMAL_QUALITY {
                facts.push(tr!("target.max_quality", percent = b.max_quality));
            }
            let [prefixes, suffixes] = b.max_affixes();
            if [prefixes, suffixes] != class.normal_affixes() {
                let [p, s] = [prefixes, suffixes].map(|n| n.saturating_sub(2));
                facts.push(if b.rare_only {
                    tr!(
                        "target.max_affixes_rare",
                        prefixes = prefixes,
                        suffixes = suffixes
                    )
                } else {
                    tr!(
                        "target.max_affixes",
                        magic_prefixes = p,
                        magic_suffixes = s,
                        prefixes = prefixes,
                        suffixes = suffixes
                    )
                });
            }
            if !facts.is_empty() {
                muted(ui, facts.join("; "));
            }
        }
        // Without a choice, warn if no base of the type is supported.
        let supported = class.bases.iter().any(|b| b.unsupported.is_none());
        let warning = match base {
            Some(b) => b.unsupported.as_ref(),
            None if supported => None,
            None => class.bases.first().and_then(|b| b.unsupported.as_ref()),
        };
        if let Some(why) = warning {
            let text = tr!("target.base_unsupported", reason = why);
            ui.label(RichText::new(text).color(style::BAD));
        }
    }

    /// Optional: how the base price rises.
    fn rising(&mut self, ui: &mut Ui, data: &GameData) {
        let p = &mut self.problem;
        let mut on = p.rising.is_some();
        let tip = tr!("target.rising_tip");
        ui.horizontal(|ui| {
            if ui.checkbox(&mut on, tr!("target.rising")).changed() {
                if on {
                    let first = p.base_price.max(0.1);
                    p.base_price = first;
                    p.rising = Some(self.rising.take().unwrap_or(Rising {
                        market: 100,
                        later: 5.0 * first,
                    }));
                } else {
                    self.rising = p.rising.take();
                }
            }
            style::info(ui, tip);
        });
        let Some(r) = &mut p.rising else {
            return;
        };
        ui.indent("rising", |ui| {
            style::row_wrapped(ui, |ui| {
                ui.label(tr!("target.rising_market"));
                ui.add(egui::DragValue::new(&mut r.market).range(2..=100_000));
                ui.add_space(12.0);
                ui.label(if r.market > LOOK_UP {
                    tr!("target.rising_price", number = LOOK_UP)
                } else {
                    tr!("target.rising_last_price").to_string()
                });
                self.base_currency.price(ui, &mut r.later);
                let item = self.base_currency.item;
                if icons::icon(ui, item, icons::SMALL).is_none() {
                    ui.label(item);
                }
            });
            if r.check(p.base_price).is_ok() {
                let divine = data.prices.get("Divine Orb").unwrap_or(1.0);
                curve(ui, &r.prices(p.base_price), r.place() as usize, divine);
            }
        });
    }

    fn lines(&mut self, ui: &mut Ui, class: &ItemClass, side: Side) {
        let group_of = |w: &Wanted| class.pool.groups.iter().find(|g| g.name == w.group);
        let on_side = |l: &Line| {
            l.mods
                .first()
                .and_then(group_of)
                .is_some_and(|g| g.side == side)
        };
        let used: Vec<String> = self
            .problem
            .lines
            .iter()
            .flat_map(|l| l.mods.iter().map(|w| w.group.clone()))
            .collect();
        let most = self.problem.max_affixes(class);
        let normal = most.unwrap_or(class.normal_affixes())[side as usize];
        // What can make room for one more.
        let more = if class.is_jewel() {
            Some(tr!("target.more_by_contempt"))
        } else {
            (side == Side::Suffix && sockets(&class.category, &class.id) > 0)
                .then_some(SUFFIX_RUNE_ITEM)
        };
        let room = normal + usize::from(more.is_some());
        let most_per_line = self.problem.most_per_line(class);
        let aldur = self.problem.aldur_rune(class);
        let needed: usize = self
            .problem
            .lines
            .iter()
            .filter(|l| on_side(l))
            .map(|l| l.count)
            .sum();
        ui.horizontal(|ui| {
            style::title(
                ui,
                if side == Side::Prefix {
                    tr!("target.prefixes")
                } else {
                    tr!("target.suffixes")
                },
            );
            muted(ui, format!("{needed} / {normal}"));
            if let Some(what) = more {
                style::info(ui, &tr!("target.one_more_fits", what = what));
            }
        });
        let ilvl = self.problem.ilvl;
        let new_mod = |used: &[String]| -> Option<Wanted> {
            let normal =
                |g: &Group| g.side == side && g.source == Source::Normal && !used.contains(&g.name);
            let (gi, g) = class
                .pool
                .groups
                .iter()
                .enumerate()
                .find(|(i, g)| normal(g) && !class.tiers(*i, ilvl).is_empty())?;
            Some(best_tier(class, gi, g, ilvl))
        };
        let mut remove = None;
        for (li, line) in self
            .problem
            .lines
            .iter_mut()
            .enumerate()
            .filter(|(_, l)| on_side(l))
        {
            ui.push_id(li, |ui| {
                ui.separator();
                let most = most_per_line.get(li).copied().unwrap_or(1);
                if line.mods.len() > 1 || most > 1 {
                    style::row(ui, |ui| {
                        ui.label(tr!("target.at_least"));
                        let most = most.max(line.mods.len()).min(room).max(1);
                        ui.add(
                            egui::DragValue::new(&mut line.count)
                                .range(1..=most)
                                .speed(0.05),
                        );
                        ui.label(tr!("target.of_these"));
                        if let Some(rune) = aldur.filter(|_| most > line.mods.len()) {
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
                                mod_picker(ui, class, side, ilvl, &used, w);
                            });
                            if style::cross(ui)
                                .on_hover_text(tr!("target.remove_mod"))
                                .clicked()
                            {
                                drop = Some(wi);
                            }
                        });
                        tier_picker(ui, class, ilvl, w);
                    });
                }
                if let Some(wi) = drop {
                    line.mods.remove(wi);
                    line.count = line.count.min(line.mods.len()).max(1);
                    if line.mods.is_empty() {
                        remove = Some(li);
                    }
                }
                if ui
                    .horizontal(|ui| ui.add(style::small_button(tr!("target.or_another"))))
                    .inner
                    .on_hover_text(tr!("target.or_another_tip"))
                    .clicked()
                    && let Some(w) = new_mod(&used)
                {
                    line.mods.push(w);
                }
            });
        }
        if let Some(li) = remove {
            self.problem.lines.remove(li);
        }
        let more = needed < room;
        if more || self.problem.lines.iter().all(|l| !on_side(l)) {
            ui.separator();
        }
        if more
            && ui
                .horizontal(|ui| ui.button(tr!("target.add", side = side_name(side))))
                .inner
                .clicked()
            && let Some(w) = new_mod(&used)
        {
            self.problem.lines.push(Line {
                count: 1,
                mods: vec![w],
            });
        }
    }

    fn methods(&mut self, ui: &mut Ui, data: &GameData) {
        let class = data.class(&self.problem.class).ok();
        style::title_info(
            ui,
            tr!("target.methods"),
            if class.is_some_and(ItemClass::is_jewel) {
                tr!("target.methods_jewel_tip")
            } else {
                tr!("target.methods_tip")
            },
        );
        let jewellery = takes_catalysts(&self.problem.class);
        let resistances = class.is_some_and(|c| c.pool.group_index(FLUXES[0].1).is_ok());
        let weapon = class.is_some_and(|c| c.category.ends_with("Weapons"));
        let sockets = class.map_or(0, |c| sockets(&c.category, &c.id));
        let material = class.and_then(|c| c.forgemarks.last()).map(String::as_str);
        let jewel = class.is_some_and(ItemClass::is_jewel);
        let m = &mut self.problem.methods;
        choices(ui, tr!("target.expensive"), |ui| {
            ui.checkbox(
                &mut m.fracturing,
                labelled(ui, Some("Fracturing Orb"), "Fracturing Orb"),
            )
            .on_hover_text(tr!("target.fracturing_tip"));
            ui.checkbox(&mut m.lock, labelled(ui, Some(LOCK), LOCK))
                .on_hover_text(tr!("target.lock_tip"));
        });
        choices(ui, tr!("target.temporary"), |ui| {
            ui.checkbox(
                &mut m.forgemarks,
                labelled(ui, material, tr!("target.forgemarks")),
            )
            .on_hover_text(if jewel {
                tr!("target.forgemarks_jewel_tip")
            } else {
                tr!("target.forgemarks_tip")
            });
        });
        if jewel {
            // Without sockets, hidden choices from the last item must not count.
            (m.rune, m.aldur, m.extra_suffix) = (false, false, false);
        } else {
            choices(ui, tr!("target.special_runes"), |ui| {
                if weapon {
                    ui.checkbox(
                        &mut m.aldur,
                        labelled(ui, Some("Breath of Aldur"), tr!("target.aldur")),
                    )
                    .on_hover_text(tr!("target.aldur_method_tip"));
                }
                if sockets > 0 {
                    ui.checkbox(
                        &mut m.extra_suffix,
                        labelled(ui, Some(SUFFIX_RUNE_ITEM), SUFFIX_RUNE_ITEM),
                    )
                    .on_hover_text(tr!("target.suffix_rune_tip"));
                }
                ui.checkbox(
                    &mut m.rune,
                    labelled(ui, Some("Astrid's Creativity"), "Astrid's Creativity"),
                )
                .on_hover_text(tr!("target.second_crafted_tip"));
            });
        }
        if jewellery || resistances {
            choices(ui, tr!("target.other"), |ui| {
                if jewellery {
                    ui.checkbox(
                        &mut m.catalysts,
                        labelled(ui, Some("Flesh Catalyst"), tr!("target.catalysts")),
                    )
                    .on_hover_text(tr!("target.catalysts_tip"));
                }
                if resistances {
                    ui.checkbox(
                        &mut m.fluxes,
                        labelled(ui, Some("Blazing Flux"), tr!("target.fluxes")),
                    )
                    .on_hover_text(tr!("target.fluxes_tip"));
                }
            });
        }
        choices(ui, tr!("target.solver"), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.selectable_value(&mut self.problem.detail, Detail::Fast, tr!("target.fast"))
                .on_hover_text(tr!("target.fast_tip"));
            ui.selectable_value(
                &mut self.problem.detail,
                Detail::Fine,
                tr!("target.detailed"),
            )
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
        });
    }

    fn start(
        &mut self,
        ui: &mut Ui,
        data: &GameData,
        running: Option<(&Problem, Progress, f64)>,
    ) -> Option<Request> {
        let mut request = None;
        if let Some((_, p, seconds)) = running {
            style::row(ui, |ui| {
                ui.spinner();
                // Before the texts, whose lengths change.
                if ui.button(tr!("common.cancel")).clicked() {
                    request = Some(Request::Cancel);
                }
                ui.label(
                    RichText::new(if p.phase.is_empty() {
                        tr!("progress.starting")
                    } else {
                        &p.phase
                    })
                    .strong(),
                );
                muted(
                    ui,
                    tr!("progress.seconds", seconds = format!("{:.0}", seconds)),
                );
            });
            let queued = if p.queued > 0 {
                tr!("progress.queued", count = number(p.queued as f64))
            } else {
                String::new()
            };
            muted(
                ui,
                tr!(
                    "progress.states",
                    count = number(p.states as f64),
                    queued = queued
                ),
            );
            if let (Some(cost), Ok(divine)) = (p.costs.last(), data.prices.get("Divine Orb")) {
                let round = if p.round > 1 {
                    tr!("progress.round", number = p.round)
                } else {
                    String::new()
                };
                ui.label(tr!(
                    "progress.best_so_far",
                    cost = money(*cost, divine),
                    round = round,
                    improvement = p.iteration
                ));
            }
            return request;
        }
        style::row(ui, |ui| {
            if self.solved {
                if style::main_button(ui, tr!("target.open_solution"), true).clicked() {
                    request = Some(Request::Open(self.problem.clone()));
                }
            } else {
                if style::main_button(ui, tr!("target.solve"), self.error.is_none()).clicked() {
                    request = Some(Request::Solve(self.problem.clone()));
                }
                if let Some(e) = &self.error {
                    ui.label(RichText::new(e).color(style::LOW));
                }
            }
        });
        request
    }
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

impl Currency {
    fn set(&mut self, data: &GameData, item: &'static str, prices: [Option<&mut f64>; 2]) {
        let rate = data.prices.get(item).unwrap_or(1.0);
        if self.rate != rate {
            let prices = prices.into_iter().flatten();
            prices.for_each(|p| *p *= rate / self.rate);
        }
        (self.item, self.rate) = (item, rate);
    }

    /// With new prices, the player still means the same number of orbs.
    fn refresh(&mut self, data: &GameData, prices: [Option<&mut f64>; 2]) {
        self.set(data, self.item, prices);
    }

    /// The field for a price, which is kept in Exalted Orbs.
    fn price(&self, ui: &mut Ui, price: &mut f64) {
        let mut amount = *price / self.rate;
        let field = egui::DragValue::new(&mut amount)
            .range(0.0..=100_000.0)
            .speed(0.1)
            .max_decimals(2);
        if ui.add(field).changed() {
            *price = amount * self.rate;
        }
    }

    /// The list of currencies. The numbers in the fields stay: "2" in another currency.
    fn choose(&mut self, ui: &mut Ui, data: &GameData, prices: [Option<&mut f64>; 2]) {
        let mut new = self.item;
        let name = if icons::exists(ui, self.item) {
            ""
        } else {
            self.item
        };
        egui::ComboBox::from_id_salt("currency")
            .selected_text(labelled(ui, Some(self.item), name))
            .width(30.0)
            .show_ui(ui, |ui| {
                for item in ["Exalted Orb", "Chaos Orb", "Divine Orb"] {
                    let text = labelled(ui, Some(item), item);
                    if ui.selectable_label(self.item == item, text).clicked() {
                        new = item;
                    }
                }
            })
            .response
            .on_hover_text(self.item);
        self.set(data, new, prices);
    }
}

/// The price of every base on the market as a line; the pointer shows single ones.
fn curve(ui: &mut Ui, prices: &[f64], known: usize, divine: f64) {
    let size = egui::vec2(ui.available_width().min(420.0), 64.0);
    let (area, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(area, 4.0, ui.visuals().extreme_bg_color);
    let inner = area.shrink(7.0);
    let last = prices.len() - 1;
    let at = |i: usize| {
        let x = i as f32 / last as f32;
        let y = (prices[i] / prices[last]) as f32;
        egui::pos2(
            inner.left() + x * inner.width(),
            inner.bottom() - y * inner.height(),
        )
    };
    // One point per pixel is enough.
    let points = (inner.width() as usize).min(last);
    let line = (0..=points).map(|i| at(i * last / points)).collect();
    painter.add(egui::Shape::line(line, egui::Stroke::new(2.0, style::GOLD)));
    for i in [0, known - 1] {
        painter.circle_filled(at(i), 3.5, style::GOLD);
    }
    let Some(pointer) = response.hover_pos() else {
        return;
    };
    let share = ((pointer.x - inner.left()) / inner.width()).clamp(0.0, 1.0);
    let i = (share * last as f32).round() as usize;
    painter.circle_filled(at(i), 4.5, egui::Color32::WHITE);
    let total: f64 = prices[..=i].iter().sum();
    response.on_hover_text_at_pointer(tr!(
        "target.curve_tip",
        number = i + 1,
        price = money(prices[i], divine),
        total = money(total, divine)
    ));
}

/// The league, and where its prices come from.
fn prices(ui: &mut Ui, market: &Market) -> Option<Request> {
    let set = &market.set;
    let mut request = None;
    style::row_wrapped(ui, |ui| {
        style::title(ui, tr!("prices.title"));
        let hours = set.age().as_secs() / 3600;
        let age = match hours {
            0 => tr!("prices.age_new").to_string(),
            1 => tr!("prices.age_hour").to_string(),
            2..48 => tr!("prices.age_hours", hours = hours),
            _ => tr!("prices.age_days", days = hours / 24),
        };
        ui.add_enabled_ui(market.downloading().is_none(), |ui| {
            let list = egui::ComboBox::from_id_salt("league")
                .selected_text(&set.league)
                .width(230.0)
                .show_ui(ui, |ui| {
                    for (i, league) in market.leagues.iter().enumerate() {
                        let name = if i == 0 {
                            RichText::new(tr!("prices.league_current", league = league))
                        } else {
                            RichText::new(league)
                        };
                        let selected = *league == set.league;
                        if ui.selectable_label(selected, name).clicked() && !selected {
                            request = Some(Request::League(league.clone()));
                        }
                    }
                });
            list.response.on_hover_text(tr!("prices.league_tip"));
        });
        ui.label(age).on_hover_text(set.label());
        if let Some(league) = market.downloading() {
            ui.spinner();
            muted(ui, tr!("prices.asking", league = league));
        } else {
            let button = egui::Button::new(tr!("prices.get_new"));
            let button = ui
                .add_enabled(set.age() >= MIN_AGE, button)
                .on_disabled_hover_text(tr!("prices.get_new_disabled_tip"));
            if button.clicked() {
                request = Some(Request::Prices);
            }
        }
        if !set.old.is_empty() {
            style::info(ui, &tr!("prices.old_tip", items = set.old.join(", ")));
        }
    });
    if let Some(e) = &market.error {
        ui.label(RichText::new(tr!("prices.not_saved", reason = e)).color(style::LOW));
    }
    request
}

/// The category, then the item types in it. Returns a newly chosen type.
fn class_picker(ui: &mut Ui, data: &GameData, current: &str) -> Option<String> {
    let class = data.class(current).ok();
    let category = class.map_or("", |c| c.category.as_str());
    let mut chosen = None;
    egui::ComboBox::from_id_salt("category")
        .selected_text(category)
        .width(170.0)
        .height(520.0)
        .show_ui(ui, |ui| {
            // Classes of one category are next to each other. A category starts with its first one.
            for group in data.classes.chunk_by(|a, b| a.category == b.category) {
                let first = &group[0];
                let selected = first.category == category;
                if ui.selectable_label(selected, &first.category).clicked() && !selected {
                    chosen = Some(first.id.clone());
                }
            }
        });
    egui::ComboBox::from_id_salt("class")
        .selected_text(class.map_or("", |c| c.name.as_str()))
        .width(250.0)
        .height(520.0)
        .show_ui(ui, |ui| {
            for c in data.classes.iter().filter(|c| c.category == category) {
                let selected = c.id == current;
                if ui.selectable_label(selected, &c.name).clicked() && !selected {
                    chosen = Some(c.id.clone());
                }
            }
        });
    chosen
}

/// The base items of a type, or `only` some of them, with a search field.
pub fn base_picker(
    ui: &mut Ui,
    class: &ItemClass,
    only: Option<&[Option<String>]>,
    search: &mut String,
    base: &mut Option<String>,
) {
    let offered =
        |base: Option<&String>| only.is_none_or(|only| only.iter().any(|b| b.as_ref() == base));
    let any = tr!("target.any_base");
    let list = egui::ComboBox::from_id_salt("base")
        .selected_text(base.as_deref().unwrap_or(any))
        .width(230.0)
        .height(520.0)
        .truncate()
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            search_field(ui, search, tr!("target.search_base"));
            let mut done = false;
            if offered(None)
                && search.trim().is_empty()
                && ui.selectable_label(base.is_none(), any).clicked()
            {
                *base = None;
                done = true;
            }
            for b in class.bases.iter().filter(|b| offered(Some(&b.name))) {
                if !matches(&format!("{} {}", b.name, b.implicits.join(" ")), search) {
                    continue;
                }
                // A few names are very long, because they hold the implicits.
                let short: String = b.name.chars().take(60).collect();
                let cut = short.len() < b.name.len();
                let mut label = RichText::new(if cut { short + "..." } else { short });
                if b.unsupported.is_some() {
                    label = label.color(style::LOW);
                }
                let selected = base.as_deref() == Some(&b.name);
                let clicked = ui.horizontal(|ui| {
                    let r = ui.selectable_label(selected, label);
                    let mut notes = vec![tr!("target.base_level", level = b.level)];
                    if b.max_quality != NORMAL_QUALITY {
                        notes.push(tr!("target.base_quality", percent = b.max_quality));
                    }
                    if b.max_affixes() != class.normal_affixes() {
                        let [prefixes, suffixes] = b.max_affixes();
                        notes.push(tr!(
                            "target.base_affixes",
                            prefixes = prefixes,
                            suffixes = suffixes
                        ));
                    }
                    if b.rare_only {
                        notes.push(tr!("target.base_rare_only").into());
                    }
                    if b.unsupported.is_some() {
                        notes.push(tr!("target.base_not_supported").into());
                    }
                    muted(ui, notes.join(", "));
                    let r = if b.implicits.is_empty() {
                        r
                    } else {
                        r.on_hover_text(format!("{}\n{}", b.name, b.implicits.join("\n")))
                    };
                    r.clicked()
                });
                if clicked.inner {
                    *base = Some(b.name.clone());
                    done = true;
                }
            }
            if done {
                ui.close();
            }
        });
    if list.inner.is_none() {
        search.clear();
    }
}

/// Search field at the top of an open list, always ready for typing.
fn search_field(ui: &mut Ui, search: &mut String, hint: &str) {
    let r = ui.add(
        egui::TextEdit::singleline(search)
            .hint_text(hint)
            .desired_width(320.0),
    );
    if !r.has_focus() {
        r.request_focus();
    }
}

/// Does the text contain every word of the search?
fn matches(text: &str, search: &str) -> bool {
    let (text, search) = (text.to_lowercase(), search.to_lowercase());
    search.split_whitespace().all(|w| text.contains(w))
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

fn mod_picker(
    ui: &mut Ui,
    class: &ItemClass,
    side: Side,
    ilvl: u32,
    used: &[String],
    w: &mut Wanted,
) {
    let label = |family: &str| {
        class
            .pool
            .groups
            .iter()
            .find(|g| g.name == family)
            .map_or(family.to_string(), group_label)
    };
    egui::ComboBox::from_id_salt("mod")
        .selected_text(label(&w.group))
        .width(ui.available_width())
        .height(460.0)
        .truncate()
        .show_ui(ui, |ui| {
            let mut groups: Vec<(usize, &Group)> = class
                .pool
                .groups
                .iter()
                .enumerate()
                .filter(|(_, g)| g.side == side)
                .collect();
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
                if used.contains(&g.name) && g.name != w.group {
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
                let r = {
                    let text = labelled(ui, icons::mod_item(class, gi), group_label(g));
                    ui.selectable_label(g.name == w.group, text)
                };
                let r = match (class.only_essence(gi), vial_names(class, gi)) {
                    (Some(e), _) => r.on_hover_text(&e.currency),
                    (_, vials) if !vials.is_empty() => r.on_hover_text(vials),
                    _ => r,
                };
                if r.clicked() && g.name != w.group {
                    *w = best_tier(class, gi, g, ilvl);
                }
            }
        });
}

fn tier_picker(ui: &mut Ui, class: &ItemClass, ilvl: u32, w: &mut Wanted) {
    let Some((gi, g)) = class
        .pool
        .groups
        .iter()
        .enumerate()
        .find(|(_, g)| g.name == w.group)
    else {
        return;
    };
    // All tiers, also those that need a higher item level.
    let tiers = class.tiers(gi, u32::MAX);
    let level_color = |level: u32| {
        if level <= ilvl {
            style::MUTED
        } else {
            style::BAD
        }
    };
    // The worst tier that still counts.
    let current = tiers
        .iter()
        .rev()
        .find(|(i, _)| g.tiers[*i].level >= w.min_level)
        .copied();
    if g.source != Source::Normal && g.tiers.len() == 1 {
        ui.horizontal_wrapped(|ui| {
            let from = match (class.only_essence(gi), vial_names(class, gi)) {
                (Some(e), _) => e.currency.clone(),
                (_, vials) if !vials.is_empty() => vials,
                _ => source_text(class, g.source),
            };
            if let Some(item) = icons::mod_item(class, gi) {
                icons::icon(ui, item, icons::SMALL);
            }
            muted(ui, from).on_hover_text(&g.tiers[0].stat);
            if g.source == Source::Bloodforged {
                style::warning(ui, tr!("target.no_weights_tip"));
            }
            // An essence gives its mod at any item level.
            if g.source == Source::Essence {
                return;
            }
            ui.label(
                RichText::new(tr!("target.ilvl", level = g.tiers[0].level))
                    .color(level_color(g.tiers[0].level)),
            );
        });
        return;
    }
    if class.is_jewel() {
        // One tier only. Say so if there is another way to get the mod.
        let emotion = class.essences.iter().find(|e| e.group == gi);
        let also = emotion.map_or(String::new(), |e| {
            tr!("target.also_from", item = e.currency)
        });
        muted(ui, format!("{}{also}", g.tiers[0].stat));
        return;
    }
    let text = |i: usize, n: usize| {
        format!(
            "T{n}{}: {}",
            if n > 1 { tr!("target.or_better") } else { "" },
            g.tiers[i].stat
        )
    };
    style::row(ui, |ui| {
        let shown = current.map_or(tr!("target.choose_tier").to_string(), |(i, n)| text(i, n));
        let width = ui.available_width() - 75.0;
        ui.scope(|ui| {
            ui.set_max_width(width);
            egui::ComboBox::from_id_salt("tier")
                .selected_text(shown)
                .width(width)
                .height(460.0)
                .truncate()
                .show_ui(ui, |ui| {
                    egui::Grid::new("tiers")
                        .num_columns(2)
                        .spacing([14.0, 3.0])
                        .show(ui, |ui| {
                            for &(i, n) in &tiers {
                                if ui
                                    .selectable_label(current.is_some_and(|c| c.0 == i), text(i, n))
                                    .clicked()
                                {
                                    w.min_level = g.tiers[i].level;
                                }
                                let level = g.tiers[i].level;
                                ui.label(
                                    RichText::new(tr!("target.ilvl", level = level))
                                        .color(level_color(level)),
                                );
                                ui.end_row();
                            }
                        });
                });
        });
        if let Some((i, _)) = current {
            let level = g.tiers[i].level;
            ui.label(RichText::new(tr!("target.ilvl", level = level)).color(level_color(level)));
        }
    });
    if is_mixed_group(g) {
        ui.label(
            RichText::new(tr!("target.mixed_group"))
                .small()
                .color(style::LOW),
        );
    }
}
