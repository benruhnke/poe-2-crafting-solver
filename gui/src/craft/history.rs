//! What was done so far, and what it cost.

use super::CraftScreen;
use crate::icons;
use crate::style::{self, muted, number_int};
use eframe::egui::{self, Ui};
use poe_calc::craft::{Item, Kind};
use poe_calc::problem::ItemClass;
use poe_calc::tr;
use serde::{Deserialize, Serialize};

/// Name of the action to discard an item.
const RESTART: &str = "Restart";

/// One recorded action, with the item before it.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Record {
    pub action: String,
    pub cost: f64,
    pub before: Item,
    pub fresh_base: bool,
    /// An unused base was not needed, so it can still be bought later.
    #[serde(default)]
    pub kept_base: bool,
    /// How many times the action was used, if it was more than once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uses: Option<u32>,
}

/// What is saved between two runs of the app.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Session {
    pub item: Item,
    pub history: Vec<Record>,
    /// Are the normal mods of a family groups of their own? Not in files from before 2026-12-28.
    #[serde(default)]
    mods_apart: bool,
}

impl Session {
    pub fn new() -> Self {
        Session {
            item: Item::base(),
            history: Vec::new(),
            mods_apart: true,
        }
    }

    /// What `text` holds.
    pub fn read(text: &str, class: &ItemClass) -> Option<Self> {
        let mut session: Session = serde_json::from_str(text).ok()?;
        if !session.mods_apart {
            let update = class.from_merged_groups();
            let before = session.history.iter_mut().map(|r| &mut r.before);
            let items = before.chain([&mut session.item]);
            for m in items.flat_map(|i| &mut i.mods) {
                if let Kind::Regular { group, tier } = &mut m.kind {
                    update(group, tier);
                }
            }
            session.mods_apart = true;
        }
        Some(session)
    }

    /// Number of bases bought, with the first one.
    pub fn bases(&self) -> usize {
        let count = |f: &dyn Fn(&&Record) -> bool| self.history.iter().filter(f).count();
        (1 + count(&|r| r.action == RESTART)).saturating_sub(count(&|r| r.kept_base))
    }
}

impl CraftScreen {
    pub(super) fn history(&mut self, ui: &mut Ui) {
        style::title(ui, tr!("craft.this_craft"));
        self.totals(ui);
        let (mut undo, mut reset) = (false, false);
        style::row(ui, |ui| {
            let button = egui::Button::new(tr!("craft.undo"));
            let any = !self.session.history.is_empty();
            undo = ui.add_enabled(any, button).clicked();
            ui.menu_button(tr!("craft.start_over"), |ui| {
                ui.label(tr!("craft.start_over_question"));
                if ui.button(tr!("craft.start_over_yes")).clicked() {
                    reset = true;
                    ui.close();
                }
            });
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                let last = self.session.history.iter().enumerate().rev();
                for (i, r) in last.take(200) {
                    ui.horizontal_wrapped(|ui| self.record_line(ui, i, r));
                }
            });
        if undo && let Some(r) = self.session.history.pop() {
            self.session.item = r.before;
            self.editing = None;
            self.changed();
        }
        if reset {
            self.session = Session::new();
            self.editing = None;
            self.changed();
        }
    }

    fn totals(&self, ui: &mut Ui) {
        let h = &self.session.history;
        let solution = &self.bench.solution;
        // Actions assume a base at hand, so add the first one.
        let first = if h.is_empty() {
            0.0
        } else {
            solution.header.problem.base_price
        };
        let spent: f64 = h.iter().map(|r| r.cost).fold(first, |a, b| a + b);
        icons::price(ui, tr!("craft.spent"), spent, self.divine, |t| t);
        let average = solution.header.overview.expected;
        icons::price(ui, tr!("craft.average"), average, self.divine, |t| t);
        muted(
            ui,
            tr!(
                "craft.counts",
                actions = number_int(h.iter().map(|r| r.uses.unwrap_or(1) as usize).sum()),
                discarded = number_int(h.iter().filter(|r| r.fresh_base).count())
            ),
        );
        if let Some(r) = &solution.header.problem.rising {
            let next = tr!(
                "craft.next_base_price",
                number = number_int(self.session.bases()),
                market = number_int(r.market as usize)
            );
            icons::price(ui, &next, solution.next_base(), self.divine, style::quiet);
        }
    }

    fn record_line(&self, ui: &mut Ui, i: usize, r: &Record) {
        muted(ui, format!("{}.", i + 1));
        ui.label(if r.action == RESTART {
            tr!("craft.started_over")
        } else {
            &r.action
        });
        if let Some(n) = r.uses {
            ui.label(format!("x {}", number_int(n as usize)));
        }
        let mut recipes = self.bench.recipes.iter();
        let recipe = recipes.find(|x| x.action.name == r.action);
        if let Some(x) = recipe.filter(|x| !x.items.is_empty()) {
            icons::items(ui, &x.items, 20.0);
        }
    }
}
