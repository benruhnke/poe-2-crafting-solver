//! Craft along screen: shows the item and the best next action, and asks what the game did.

mod advice;
mod edit;
mod foresight;
mod history;
mod item;
mod mods;
mod question;
mod repeat;

use crate::paste;
use crate::price_field::PriceField;
use crate::style::{self, money};
use edit::Editor;
use eframe::egui::{self, RichText, Ui};
use history::{Record, Session};
use poe_calc::craft::{
    Advice, Answers, Bench, Foreseen, FracturedStart, Item, MagicStart, Outcome, Step,
};
use poe_calc::data::Prices;
use poe_calc::import::read_item;
use poe_calc::model::Op;
use poe_calc::problem::{GameData, Recipe};
use poe_calc::repeat::Repeat;
use poe_calc::solution::Solution;
use poe_calc::tr;
use question::Pending;
use repeat::Many;
use std::path::PathBuf;
use std::sync::Arc;

pub struct CraftScreen {
    bench: Bench,
    file: PathBuf,
    divine: f64,
    /// Those of the plan.
    prices: Prices,
    session: Session,
    view: View,
    /// The item being entered, instead of the current one.
    editing: Option<Editor>,
    /// Many uses of a currency being recorded.
    many: Option<Many>,
    /// Why the last text could not be pasted.
    paste_error: Option<String>,
    /// Magic items to buy instead of a Normal base, and the price limits.
    pub starts: Vec<MagicStart>,
    /// The same for Rare items with one fractured mod.
    pub fractured: Vec<FracturedStart>,
    search: String,
    error: Option<String>,
}

/// Everything that is computed from the item, once per change.
struct View {
    advice: Advice,
    /// Chance to finish the item with the advice, instead of giving it up.
    finish: Option<f64>,
    /// If the advice is to use a currency again and again.
    repeat: Option<Repeat>,
    outcomes: Vec<Outcome>,
    /// Which mods to put Forgemarks on, if the advice is a Reforge.
    marks: Vec<String>,
    /// With foresight on the item: the results worth taking.
    foreseen: Vec<Foreseen>,
    /// Costs of all usable actions; only computed when the list is open.
    alternatives: Option<Vec<(usize, f64)>>,
    /// Action being recorded, the answers so far, and the current question.
    pending: Option<Pending>,
}

impl View {
    fn new(b: &Bench, item: &Item) -> View {
        let advice = b.advise(item);
        let outcomes = advice.action.map_or(Vec::new(), |a| b.outcomes(item, a));
        let mut marks = Vec::new();
        if let Some(a) = advice
            .action
            .filter(|&a| matches!(b.recipes[a].action.op, Op::Reforge { .. }))
        {
            let mut answers = Answers::default();
            while let Step::Pick { question, from } = b.step(item, a, &answers)
                && question.contains("do you mark")
                && let Some(&best) = from.first()
            {
                answers.picked.push(best);
                marks.push(b.mod_text(item.mods[best].kind));
            }
        }
        View {
            foreseen: if item.foresight {
                b.foreseen(item)
            } else {
                vec![]
            },
            finish: b.chance(item),
            repeat: advice.action.and_then(|a| b.repeat(item, a)),
            advice,
            outcomes,
            marks,
            alternatives: None,
            pending: None,
        }
    }
}

/// Is there a price at which anyone would sell this item?
pub fn worth_buying(s: &MagicStart) -> bool {
    s.price.max(s.price_with_unwanted.unwrap_or(0.0)) >= 0.1
}

impl CraftScreen {
    pub fn new(data: &GameData, solution: Arc<Solution>, file: PathBuf) -> Result<Self, String> {
        let p = &solution.header.problem;
        // The plan and its costs belong to the prices of that time.
        let data = &solution.header.data(data);
        let mut bench = Bench {
            class: Arc::new(data.class(&p.class)?.clone()),
            model: solution.model(data)?,
            recipes: Arc::new(p.recipes(data)?),
            // Before the first base, to compare it with other items on the market.
            solution: Arc::new(solution.after_bases(0)),
        };
        if solution.header.actions.len() != bench.recipes.len()
            || solution
                .header
                .actions
                .iter()
                .zip(bench.recipes.iter())
                .any(|(a, r)| *a != r.action.name)
        {
            return Err(tr!("craft.outdated_error").into());
        }
        let saved = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| Session::read(&t, &bench.class));
        let session = saved.unwrap_or_else(Session::new);
        let starts = bench.magic_starts();
        let fractured = bench.fractured_starts();
        bench.solution = Arc::new(solution.after_bases(session.bases()));
        let view = View::new(&bench, &session.item);
        Ok(CraftScreen {
            bench,
            file,
            divine: solution.header.divine,
            prices: data.prices.clone(),
            session,
            view,
            editing: None,
            many: None,
            paste_error: None,
            starts,
            fractured,
            search: String::new(),
            error: None,
        })
    }

    fn changed(&mut self) {
        self.bench.solution = Arc::new(self.bench.solution.after_bases(self.session.bases()));
        self.view = View::new(&self.bench, &self.session.item);
        self.many = None;
        self.search.clear();
        self.paste_error = None;
        let text = serde_json::to_string(&self.session).expect("a session can be written as text");
        self.error = std::fs::write(&self.file, text)
            .err()
            .map(|e| tr!("craft.not_saved", reason = e));
    }

    pub fn recipes(&self) -> &[Recipe] {
        &self.bench.recipes
    }

    /// Open the editor with an item copied from the game or the trade site.
    fn paste(&mut self, text: &str, data: &GameData) {
        let class = &self.bench.class;
        let plan = &self.bench.solution.header.problem;
        let read = read_item(text, class, data).and_then(|i| {
            i.differences(plan, class)
                .map(|differences| (i, differences))
        });
        match read {
            Ok((read, differences)) => {
                let paid = read.price.and_then(|(amount, name)| {
                    let field = PriceField::of_trade_site(&name, &self.prices)?;
                    Some((field.worth(amount), field))
                });
                let paid = paid.unwrap_or((0.0, PriceField::exalted()));
                let notes = [differences, read.notes].concat();
                self.start_with_pasted(read.item, paid, notes);
            }
            Err(e) => self.paste_error = Some(e),
        }
    }

    fn money(&self, ex: f64) -> String {
        money(ex, self.divine)
    }

    /// Start recording an action.
    fn start(&mut self, action: usize) {
        let advised = self.view.repeat.as_ref().filter(|r| r.action == action);
        let repeat = advised.cloned();
        match repeat.or_else(|| self.bench.repeat(&self.session.item, action)) {
            Some(r) => self.many = Some(Many::new(r)),
            None => self.record(action, Answers::default()),
        }
    }

    /// Record that an action was used several times, with the item after the last one.
    fn used_many(&mut self, action: usize, uses: u32, item: Item) {
        let r = &self.bench.recipes[action].action;
        let before = std::mem::replace(&mut self.session.item, item);
        self.session.history.push(Record {
            action: r.name.clone(),
            cost: r.cost * f64::from(uses),
            before,
            fresh_base: false,
            kept_base: false,
            uses: (uses > 1).then_some(uses),
        });
        self.changed();
    }

    /// Record a single action, or go on after an answer.
    fn record(&mut self, action: usize, answers: Answers) {
        match self.bench.step(&self.session.item, action, &answers) {
            Step::Done(next) => {
                let r = &self.bench.recipes[action].action;
                let before = std::mem::replace(&mut self.session.item, next);
                let restart = self.bench.is_restart(action);
                self.session.history.push(Record {
                    action: r.name.clone(),
                    cost: if restart {
                        self.bench.solution.next_base()
                    } else {
                        r.cost
                    },
                    before,
                    fresh_base: restart,
                    kept_base: false,
                    uses: None,
                });
                self.changed();
            }
            step => self.ask(action, answers, step),
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, data: &GameData) {
        if let Some(text) = paste::pasted(ui) {
            self.paste(&text, data);
        }
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).color(style::BAD));
        }
        // The panel around both has a margin already.
        let margin = |left, right| egui::Margin {
            left,
            right,
            ..Default::default()
        };
        egui::Panel::right("history")
            .frame(egui::Frame::NONE.inner_margin(margin(8, 0)))
            .resizable(true)
            .default_size(250.0)
            .show(ui, |ui| self.history(ui));
        let frame = egui::Frame::NONE.inner_margin(margin(0, 8));
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    if let Some(e) = &self.paste_error {
                        style::card(ui, |ui| ui.label(RichText::new(e).color(style::BAD)));
                    }
                    if self.editing.is_some() {
                        style::card(ui, |ui| self.edit(ui));
                        return;
                    }
                    style::card(ui, |ui| self.item(ui));
                    if self.many.is_some() {
                        style::card(ui, |ui| self.many(ui));
                    } else if self.view.pending.is_some() {
                        style::card(ui, |ui| self.question(ui));
                    } else {
                        if self.session.item.foresight && self.view.advice.action.is_some() {
                            style::card(ui, |ui| self.foresight(ui));
                        } else {
                            style::card(ui, |ui| self.advice(ui));
                        }
                        style::card(ui, |ui| self.others(ui));
                    }
                });
        });
    }
}
