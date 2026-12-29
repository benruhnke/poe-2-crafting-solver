//! Target screen: describe the item, choose the methods, start the solver.

mod base;
mod market;
mod methods;
mod mods;
mod price;

pub use base::base_picker;

use crate::job::Job;
use crate::market::Market;
use crate::paste;
use crate::price_field::PriceField;
use crate::style::{self, money, muted, number};
use eframe::egui::{self, RichText, Ui};
use poe_calc::data::Side;
use poe_calc::import::read_target;
use poe_calc::problem::{Detail, GameData, Methods, Problem};
use poe_calc::rising::Rising;
use poe_calc::solution::Cache;
use poe_calc::tr;

pub struct TargetScreen {
    pub problem: Problem,
    pub memory_gb: f64,
    /// For which problem the fields below were computed.
    checked: Option<Problem>,
    error: Option<String>,
    solved: bool,
    /// Text in the search field of the base list.
    base_search: String,
    base_currency: PriceField,
    /// For the price of a later base, if it rises.
    later_currency: PriceField,
    /// The last values, for when the option is turned on again.
    rising: Option<Rising>,
    /// What to check about the pasted item.
    notes: Vec<String>,
    /// Why the last text could not be pasted.
    paste_error: Option<String>,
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
        open: [0; 2],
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
            base_currency: PriceField::exalted(),
            later_currency: PriceField::exalted(),
            rising: None,
            notes: Vec::new(),
            paste_error: None,
        }
    }

    /// Show another target.
    pub fn show(&mut self, problem: Problem, data: &GameData) {
        self.problem = data
            .class(&problem.class)
            .map_or(problem.clone(), |c| problem.with_mods_apart(c));
        self.notes.clear();
        self.paste_error = None;
    }

    fn paste(&mut self, text: &str, data: &GameData) {
        match read_target(text, data, &self.problem) {
            Ok((target, notes)) => {
                self.show(target, data);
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
        job: Option<&Job>,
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
                style::card(ui, |ui| request = self.start(ui, data, job));
                style::card(ui, |ui| {
                    if let Some(r) = market::prices(ui, market) {
                        request = Some(r);
                    }
                });
            });
        request
    }

    /// The button to start with, or what the solver is doing.
    fn start(&self, ui: &mut Ui, data: &GameData, job: Option<&Job>) -> Option<Request> {
        if let Some(job) = job {
            return progress(ui, data, job).then_some(Request::Cancel);
        }
        let mut request = None;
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

/// How far the solver is. Returns whether to cancel it.
fn progress(ui: &mut Ui, data: &GameData, job: &Job) -> bool {
    let p = job.progress();
    let cancel = style::row(ui, |ui| {
        ui.spinner();
        // Before the texts, whose lengths change.
        let cancel = ui.button(tr!("common.cancel")).clicked();
        let phase = if p.phase.is_empty() {
            tr!("progress.starting")
        } else {
            &p.phase
        };
        ui.label(RichText::new(phase).strong());
        let seconds = format!("{:.0}", job.seconds());
        muted(ui, tr!("progress.seconds", seconds = seconds));
        cancel
    });
    let queued = if p.queued > 0 {
        tr!("progress.queued", count = number(p.queued as f64))
    } else {
        String::new()
    };
    let count = number(p.states as f64);
    muted(ui, tr!("progress.states", count = count, queued = queued));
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
    cancel
}
