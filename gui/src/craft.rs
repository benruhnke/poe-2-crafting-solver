//! Craft along screen: shows the item and the best next action, and asks what the game did.

use crate::icons;
use crate::style::{self, money, muted, number, percent};
use eframe::egui::{self, Color32, RichText, Ui};
use poe_calc::craft::{
    Advice, Answers, Bench, Foreseen, FracturedStart, Item, ItemMod, ItemRarity, Kind, MagicStart,
    Outcome, SideRef, Step, Worth, side_name,
};
use poe_calc::data::{Side, Source};
use poe_calc::import::{is_item, read_item};
use poe_calc::model::{ALDUR_RUNE, MARK_GRADES, Op, POOL_RUNE, SUFFIX_RUNE};
use poe_calc::problem::{EssenceMod, GameData, Recipe, group_label};
use poe_calc::repeat::Repeat;
use poe_calc::solution::Solution;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

mod repeat;

use repeat::Many;

/// Name of the action to discard an item.
const RESTART: &str = "Restart";

const FINISH: &str =
    "How often this item gets finished if you follow the advice. Otherwise it is discarded.";

/// One recorded action, with the item before it.
#[derive(Clone, Serialize, Deserialize)]
struct Record {
    action: String,
    cost: f64,
    before: Item,
    fresh_base: bool,
    /// An unused base was not needed, so it can still be bought later.
    #[serde(default)]
    kept_base: bool,
    /// How many times the action was used, if it was more than once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    uses: Option<u32>,
}

/// What is saved between two runs of the app.
#[derive(Clone, Serialize, Deserialize)]
struct Session {
    item: Item,
    history: Vec<Record>,
}

impl Session {
    /// Number of bases bought, with the first one.
    fn bases(&self) -> usize {
        let count = |f: &dyn Fn(&&Record) -> bool| self.history.iter().filter(f).count();
        (1 + count(&|r| r.action == RESTART)).saturating_sub(count(&|r| r.kept_base))
    }
}

pub struct CraftScreen {
    bench: Bench,
    file: PathBuf,
    divine: f64,
    session: Session,
    view: View,
    editing: Option<Item>,
    /// The item in `editing` begins a new craft, instead of correcting the current item.
    starting: bool,
    /// It is the result of this many uses of an action.
    after: Option<(usize, u32)>,
    /// Many uses of a currency being recorded.
    many: Option<Many>,
    /// Price of the item in `editing`, if it was bought.
    paid: f64,
    /// The last item in `editing` with what it is worth.
    worth: Option<(Item, Worth)>,
    /// What to check about the item in `editing`, if it was pasted.
    notes: Vec<String>,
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

struct Pending {
    action: usize,
    answers: Answers,
    step: Step,
    /// Options of an Add question: (mod, chance, cost to finish afterwards if this is the last question).
    options: Vec<AddOption>,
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
            return Err("the mod data or the solver have changed since it was solved".into());
        }
        let saved = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str::<Session>(&t).ok());
        let session = saved.unwrap_or(Session {
            item: Item::base(),
            history: Vec::new(),
        });
        let starts = bench.magic_starts();
        let fractured = bench.fractured_starts();
        bench.solution = Arc::new(solution.after_bases(session.bases()));
        let view = View::new(&bench, &session.item);
        Ok(CraftScreen {
            bench,
            file,
            divine: solution.header.divine,
            session,
            view,
            editing: None,
            starting: false,
            after: None,
            many: None,
            paid: 0.0,
            worth: None,
            notes: Vec::new(),
            paste_error: None,
            starts,
            fractured,
            search: String::new(),
            error: None,
        })
    }

    fn changed(&mut self) {
        self.bench.solution = Arc::new(self.bench.solution.after_bases(self.session.bases()));
        self.worth = None;
        self.view = View::new(&self.bench, &self.session.item);
        self.many = None;
        self.after = None;
        self.search.clear();
        self.paste_error = None;
        let text = serde_json::to_string(&self.session).expect("a session can be written as text");
        self.error = std::fs::write(&self.file, text)
            .err()
            .map(|e| format!("Progress is not saved: {e}"));
    }

    pub fn recipes(&self) -> &[Recipe] {
        &self.bench.recipes
    }

    /// Open the editor with an item to start a new craft with. Nothing changes until the player
    /// confirms it, so a craft in progress is safe.
    pub fn start_with(&mut self, mut item: Item, unwanted: usize) {
        self.bench.add_unwanted(&mut item, unwanted);
        self.view.pending = None;
        self.search.clear();
        self.editing = Some(item);
        self.starting = true;
        self.after = None;
        self.many = None;
        self.paid = 0.0;
        self.notes.clear();
        self.paste_error = None;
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
                self.start_with(read.item, 0);
                self.notes = [differences, read.notes].concat();
                self.paid = match read.price {
                    Some((n, c)) if c == "divine" => n * self.divine,
                    Some((n, c)) if c == "exalted" => n,
                    _ => 0.0,
                };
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

    /// Open the editor for the item after several uses of an action.
    fn edit_after(&mut self, action: usize, uses: u32) {
        self.start_with(self.session.item.clone(), 0);
        self.starting = false;
        self.after = Some((action, uses));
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
            step => {
                let mut options = Vec::new();
                if let Step::Add {
                    options: list,
                    reveal,
                    ..
                } = &step
                {
                    for c in list {
                        let mut a = answers.clone();
                        a.added.push(c.new);
                        let cost = match self.bench.step(&self.session.item, action, &a) {
                            Step::Done(x) => Some(self.bench.advise(&x).cost),
                            _ => None,
                        };
                        options.push((c.new, c.chance, cost));
                    }
                    if reveal.is_some() {
                        // Best option first; of equally good ones a desecration-only mod, because
                        // that is what the solver assumes.
                        let key = |o: &(ItemMod, Option<f64>, Option<f64>)| {
                            o.2.unwrap_or(f64::INFINITY)
                                * if matches!(o.0.kind, Kind::Special(_)) {
                                    0.99
                                } else {
                                    1.0
                                }
                        };
                        options.sort_by(|a, b| key(a).total_cmp(&key(b)));
                    }
                }
                self.search.clear();
                self.view.pending = Some(Pending {
                    action,
                    answers,
                    step,
                    options,
                });
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, data: &GameData) {
        let pasted = ui.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Paste(text) => Some(text.clone()),
                _ => None,
            })
        });
        // Other texts can be meant for a text field.
        let typing = ui.ctx().egui_wants_keyboard_input();
        if let Some(text) = pasted.filter(|t| is_item(t) || !typing) {
            self.paste(&text, data);
        }
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).color(style::BAD));
        }
        egui::Panel::right("history")
            .resizable(true)
            .default_size(250.0)
            .show(ui, |ui| self.history(ui));
        egui::CentralPanel::default().show(ui, |ui| {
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

    // ----- item -----

    fn item(&mut self, ui: &mut Ui) {
        let item = self.session.item.clone();
        let color = match item.rarity {
            ItemRarity::Normal => Color32::WHITE,
            ItemRarity::Magic => style::MAGIC,
            ItemRarity::Rare => Color32::from_rgb(240, 226, 110),
        };
        let base = crate::base_name(&self.bench.class, &self.bench.solution.header.problem);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(
                    if item.rarity == ItemRarity::Normal
                        && self.bench.start_rarity() != ItemRarity::Normal {
                        format!("Next {base}")
                    } else {
                        format!("{:?} {base}", item.rarity)
                    },
                )
                .size(19.0)
                .strong()
                .color(color),
            );
            if !self.bench.class.is_jewel() {
                muted(
                    ui,
                    format!("item level {}", self.bench.solution.header.problem.ilvl),
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.view.pending.is_none()
                    && ui
                        .button("Set item...")
                        .on_hover_text("Enter an item you have or bought, or correct this one. It also shows what an item is worth paying for.\n\nMaking many bases at once? Skip the failures and enter the first one worth keeping.")
                        .clicked()
                {
                    self.editing = Some(item.clone());
                    if item.rarity == ItemRarity::Normal {
                        self.editing = Some(Item {
                            rarity: self.bench.start_rarity(),
                            ..item.clone()
                        });
                    }
                    self.starting = false;
                    self.after = None;
                    self.paid = 0.0;
                    self.notes.clear();
                    self.paste_error = None;
                }
                if self.view.pending.is_none()
                    && ui
                        .button("Paste item")
                        .on_hover_text("Is an item you found a better start than a new base? Copy it in the game with Ctrl+Alt+C, then press this button or Ctrl+V. The item in progress stays until you confirm.")
                        .clicked()
                {
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                }
            });
        });
        let pick = match &self.view.pending {
            Some(Pending {
                step: Step::Pick { from, .. },
                ..
            }) => Some(from.clone()),
            _ => None,
        };
        let picked = self
            .view
            .pending
            .as_ref()
            .map_or(Vec::new(), |p| p.answers.picked.clone());
        let mut clicked = None;
        for side in [Side::Prefix, Side::Suffix] {
            let cap = self
                .bench
                .capacity(item.rarity, side, item.runes, &item.mods);
            let here: Vec<usize> = (0..item.mods.len())
                .filter(|&i| self.bench.side(item.mods[i].kind) == side)
                .collect();
            for &i in &here {
                ui.horizontal(|ui| {
                    ui.add_sized([52.0, 20.0], egui::Label::new(RichText::new(side_name(side)).small().color(style::MUTED)));
                    let mut text = mod_label(&self.bench, &item.mods[i]);
                    if picked.contains(&i) {
                        text = text.strikethrough();
                    }
                    match &pick {
                        Some(from) if from.contains(&i) => {
                            let first = from[0] == i;
                            if ui.button(text).clicked() {
                                clicked = Some(i);
                            }
                            if first && self.view.pending.as_ref().is_some_and(|p| self.bench.recipes[p.action].action.name.starts_with("Reforge") && matches!(&p.step, Step::Pick { question, .. } if question.contains("do you mark"))) {
                                ui.label(RichText::new("mark this one").small().color(style::GOLD));
                            }
                        }
                        _ => {
                            ui.label(text);
                        }
                    }
                });
            }
            for _ in here.len()..cap {
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [52.0, 20.0],
                        egui::Label::new(
                            RichText::new(side_name(side)).small().color(style::MUTED),
                        ),
                    );
                    ui.label(
                        RichText::new("empty")
                            .italics()
                            .color(Color32::from_rgb(105, 100, 95)),
                    );
                });
            }
        }
        if item.rune {
            muted(ui, "Astrid's Creativity is socketed");
        }
        if item.foresight {
            muted(ui, "Foresees the result of the next currency");
        }
        for r in self.bench.recipes.iter() {
            let socketed = match r.action.op {
                Op::PoolRune => POOL_RUNE,
                Op::SuffixRune => SUFFIX_RUNE,
                Op::AldurRune => ALDUR_RUNE,
                _ => continue,
            };
            if item.runes & socketed != 0 {
                let done = if socketed == ALDUR_RUNE {
                    " and has transformed the mods above"
                } else {
                    ""
                };
                ui.horizontal(|ui| {
                    icons::items(ui, &r.items, icons::SMALL);
                    muted(ui, format!("{} is socketed{done}", r.action.name));
                });
            }
        }
        if let (Some(i), Some(p)) = (clicked, &self.view.pending) {
            let (action, mut answers) = (p.action, p.answers.clone());
            answers.picked.push(i);
            self.record(action, answers);
        }
    }

    // ----- advice -----

    fn advice(&mut self, ui: &mut Ui) {
        let Some(action) = self.view.advice.action else {
            style::title(ui, "Finished!");
            ui.label("The item has everything you asked for.");
            if ui.button("Start a new item").clicked() {
                let restart = (0..self.bench.recipes.len())
                    .find(|&a| self.bench.is_restart(a))
                    .expect("Restart is always offered");
                self.record(restart, Answers::default());
            }
            return;
        };
        let bench = self.bench.clone();
        let r = &bench.recipes[action];
        let restart = bench.is_restart(action);
        muted(ui, "Best next step");
        let name = if restart {
            "Discard it and start over"
        } else {
            &r.action.name
        };
        ui.horizontal(|ui| {
            // A base has no picture.
            if r.items.iter().any(|i| icons::exists(ui, &i.item)) {
                icons::items(ui, &r.items, 44.0);
            }
            let name = RichText::new(name).size(22.0).strong().color(style::GOLD);
            ui.add(egui::Label::new(name).wrap());
        });
        ui.horizontal_wrapped(|ui| {
            if r.items.is_empty() {
                let price = bench.solution.next_base();
                ui.label(format!("Costs {}, already counted", self.money(price)));
                return;
            }
            let items: Vec<String> = r
                .items
                .iter()
                .map(|i| {
                    if i.count > 1 {
                        format!("{} x {}", i.count, i.item)
                    } else {
                        i.item.clone()
                    }
                })
                .collect();
            ui.label(format!("Uses {}: ", items.join(" + ")));
            icons::price(ui, "", r.price(), self.divine, |t| t);
        });
        if !self.view.marks.is_empty() {
            ui.label(format!("Mark: {}", self.view.marks.join("; ")));
        }
        ui.horizontal_wrapped(|ui| {
            icons::price(ui, "Expected cost to finish: ", self.view.advice.cost, self.divine, |t| t.strong());
            let fresh = bench.solution.from_new_base();
            ui.add_space(8.0);
            icons::price(ui, "Starting over: ", fresh, self.divine, style::quiet);
            if let Some(chance) = self.view.finish.filter(|_| !restart) {
                ui.add_space(8.0);
                ui.label(format!("Chance to finish this item: {}", percent(chance)))
                    .on_hover_text(FINISH);
            } else if !bench.solution.header.finish {
                ui.add_space(8.0);
                muted(ui, "Solve it again to see the chance to finish this item");
            }
            if !self.view.advice.exact {
                ui.label(RichText::new("estimate").color(style::LOW)).on_hover_text("This item is outside the paths the solver looked at, so the advice only looks a step ahead.");
            }
        });
        ui.add_space(4.0);
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter))
            && ui.ctx().memory(|m| m.focused().is_none());
        if style::main_button(
            ui,
            if restart {
                "I discarded it"
            } else {
                "I did this"
            },
            true,
        )
        .clicked()
            || enter
        {
            self.start(action);
            return;
        }
        let lock = matches!(r.action.op, Op::Lock);
        if lock {
            ui.label("Then look at every currency and take the best result.");
            if bench.solution.header.problem.methods.catalysts {
                muted(ui, "Catalysts have to be on the item before the Lock.");
            }
        }
        let finish = self.view.finish;
        if let Some(r) = &self.view.repeat {
            ui.add_space(4.0);
            ui.label(format!(
                "Repeat it until one of these happens, {} times on average:",
                repeat::average(r)
            ));
            self.ends(ui, "until", &r.ends, false);
        } else if !restart && !lock {
            ui.add_space(4.0);
            egui::Grid::new("odds")
                .num_columns(5)
                .striped(true)
                .spacing([14.0, 5.0])
                .show(ui, |ui| {
                    for t in ["Chance", "What can happen", "Cost to finish then"] {
                        muted(ui, t);
                    }
                    if finish.is_some() {
                        muted(ui, "Finish this item").on_hover_text(FINISH);
                    }
                    muted(ui, "");
                    ui.end_row();
                    for o in self.view.outcomes.iter().take(9) {
                        ui.label(percent(o.chance));
                        ui.label(&o.text);
                        icons::price(ui, "", o.cost, self.divine, |t| t);
                        if finish.is_some() {
                            ui.label(o.finish.map_or(String::new(), percent));
                        }
                        let text = if o.discard > 0.999 {
                            "discard"
                        } else if o.discard > 0.5 {
                            "mostly discard"
                        } else if o.discard > 0.001 {
                            "sometimes discard"
                        } else {
                            ""
                        };
                        muted(ui, text);
                        ui.end_row();
                    }
                });
            if self.view.outcomes.len() > 9 {
                let rest: f64 = self.view.outcomes[9..].iter().map(|o| o.chance).sum();
                muted(
                    ui,
                    format!(
                        "... and {} rarer results ({} together)",
                        self.view.outcomes.len() - 9,
                        percent(rest)
                    ),
                );
            }
        }
    }

    /// What to do with an item that foresees the next result.
    fn foresight(&mut self, ui: &mut Ui) {
        style::title_info(
            ui,
            "What does the Lock show?",
            "Hold each currency over the item, with its omens active. A side omen only shows something new if it forces the change to the other side.",
        );
        ui.label("Use the first currency in this list whose result you see.");
        let mut chosen = None;
        // What the pictures and the numbers leave.
        let text = (ui.available_width() - 370.0).max(240.0);
        let (names, width) = (0.5 * text, 0.5 * text);
        egui::ScrollArea::vertical()
            .id_salt("foreseen")
            .max_height(360.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                egui::Grid::new("foreseen")
                    .num_columns(5)
                    .striped(true)
                    .spacing([14.0, 4.0])
                    .show(ui, |ui| {
                        for t in ["", "Currency", "Cost to finish", "Chance", "Shows"] {
                            muted(ui, t);
                        }
                        ui.end_row();
                        for f in self.view.foreseen.iter().take(150) {
                            let recipe = &self.bench.recipes[f.action];
                            let name = &recipe.action.name;
                            icons::items(ui, &recipe.items, icons::SMALL);
                            if action_button(ui, name, names) {
                                chosen = Some(f.action);
                            }
                            let text = if f.mixed {
                                format!("{} (only some)", f.text)
                            } else {
                                f.text.clone()
                            };
                            icons::price(ui, "", f.cost, self.divine, |t| t);
                            muted(ui, percent(f.chance));
                            let hint = if f.mixed {
                                "Some results like this leave a worse item than now"
                            } else {
                                "Click the currency to use it"
                            };
                            ui.scope(|ui| {
                                ui.set_width(width);
                                ui.add(egui::Label::new(text).wrap()).on_hover_text(hint);
                            });
                            ui.end_row();
                        }
                    });
            });
        ui.add_space(4.0);
        if let Some(clear) = self.bench.clear_action() {
            ui.horizontal(|ui| {
                ui.label("None of them?");
                if ui.button("I used a Divine Orb").on_hover_text("A harmless change such as a Divine Orb takes the foresight away, so that the next Lock shows new results.").clicked() {
                    chosen = Some(clear);
                }
            });
        }
        if let Some(a) = chosen {
            self.record(a, Answers::default());
        }
    }

    fn others(&mut self, ui: &mut Ui) {
        let open = egui::CollapsingHeader::new("I did something else").show(ui, |ui| {
            if self.view.alternatives.is_none() {
                self.view.alternatives = Some(self.bench.alternatives(&self.session.item));
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Search, e.g. chaos")
                    .desired_width(240.0),
            );
            let words = self.search.to_lowercase();
            let best = self.view.advice.cost;
            let mut chosen = None;
            let names = (ui.available_width() - 350.0).max(160.0);
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    egui::Grid::new("others")
                        .num_columns(4)
                        .striped(true)
                        .spacing([14.0, 4.0])
                        .show(ui, |ui| {
                            let list = self.view.alternatives.iter().flatten();
                            for &(a, cost) in list
                                .filter(|x| {
                                    words.split_whitespace().all(|w| {
                                        self.bench.recipes[x.0]
                                            .action
                                            .name
                                            .to_lowercase()
                                            .contains(w)
                                    })
                                })
                                .take(80)
                            {
                                icons::items(ui, &self.bench.recipes[a].items, icons::SMALL);
                                if action_button(ui, &self.bench.recipes[a].action.name, names) {
                                    chosen = Some(a);
                                }
                                icons::price(ui, "", cost, self.divine, |t| t);
                                let more = cost - best;
                                if more < 0.01 * best.max(1.0) {
                                    muted(ui, "as good");
                                } else {
                                    icons::price(ui, "+", more, self.divine, style::quiet);
                                }
                                ui.end_row();
                            }
                        });
                });
            chosen
        });
        open.header_response.on_hover_text(
            "Every action that can be used now, with the expected cost to finish after it",
        );
        if let Some(Some(a)) = open.body_returned {
            self.start(a);
        }
    }

    // ----- what happened? -----

    fn question(&mut self, ui: &mut Ui) {
        let Some(p) = &self.view.pending else { return };
        let action = p.action;
        ui.horizontal(|ui| {
            muted(
                ui,
                format!("After {}", self.bench.recipes[action].action.name),
            );
        });
        let mut chosen: Option<ItemMod> = None;
        let mut cancel = false;
        match &p.step {
            Step::Pick { question, from } => {
                style::title(ui, question);
                muted(
                    ui,
                    if from.is_empty() {
                        "No mod fits. Cancel and check the item."
                    } else {
                        "Click the mod on the item above."
                    },
                );
            }
            Step::Add {
                question, reveal, ..
            } => {
                style::title(ui, question);
                let (b, divine) = (&self.bench, self.divine);
                if let Some(r) = reveal {
                    ui.label("Take the highest one in this list that the Well of Souls offers.");
                    for (limit, side) in r.reroll_above.iter().zip(["prefixes", "suffixes"]) {
                        if let Some(x) = limit {
                            ui.label(format!("Abyssal Echoes, {side}: reroll if the best option costs more than {} to finish.", self.money(*x)));
                        }
                    }
                }
                let is_special = |m: &ItemMod| matches!(m.kind, Kind::Special(_) | Kind::Mark(_));
                let (listed, rest): (Vec<&AddOption>, Vec<&AddOption>) =
                    p.options.iter().partition(|o| {
                        let k = o.0.kind;
                        b.wanted(k).is_some() || b.blocks(k) || is_special(&o.0)
                    });
                // The rest is unwanted: which one hardly matters, so one click per side is enough.
                // Too low tiers of wanted mods are not among them, because they block those mods.
                let others = |ui: &mut Ui, chosen: &mut Option<ItemMod>| {
                    ui.horizontal_wrapped(|ui| {
                        for side in [Side::Prefix, Side::Suffix] {
                            let list: Vec<_> =
                                rest.iter().filter(|o| b.side(o.0.kind) == side).collect();
                            let Some(first) = list.first() else { continue };
                            let chance: f64 =
                                list.iter().filter_map(|o| o.1).fold(0.0, |a, b| a + b);
                            let odds = if chance > 0.0 {
                                format!(" ({})", percent(chance))
                            } else {
                                String::new()
                            };
                            if ui
                                .button(
                                    RichText::new(format!("Any other {}{odds}", side_name(side)))
                                        .strong(),
                                )
                                .on_hover_text(OTHER)
                                .clicked()
                            {
                                *chosen = Some(ItemMod {
                                    kind: Kind::Other(SideRef::from(side)),
                                    ..first.0
                                });
                            }
                        }
                    });
                };
                mod_rows(ui, b, divine, "wanted", listed.into_iter(), &mut chosen);
                others(ui, &mut chosen);
                if !rest.is_empty() {
                    let exact =
                        egui::CollapsingHeader::new("Enter the exact other mod").show(ui, |ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.search)
                                    .hint_text("Search, e.g. fire")
                                    .desired_width(240.0),
                            );
                            let words = self.search.to_lowercase();
                            let found = rest.iter().copied().filter(|o| {
                                words
                                    .split_whitespace()
                                    .all(|w| b.mod_text(o.0.kind).to_lowercase().contains(w))
                            });
                            mod_rows(ui, b, divine, "unwanted", found, &mut chosen);
                        });
                    exact.header_response.on_hover_text(
                        "Only needed if you want the item to look right, or for exact odds later",
                    );
                }
            }
            Step::Done(_) => {}
        }
        ui.add_space(4.0);
        if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            cancel = true;
        }
        if cancel {
            self.view.pending = None;
        } else if chosen.is_some() {
            let mut answers = self
                .view
                .pending
                .as_ref()
                .map_or(Answers::default(), |p| p.answers.clone());
            answers.added.extend(chosen);
            self.record(action, answers);
        }
    }

    // ----- history -----

    fn history(&mut self, ui: &mut Ui) {
        let h = &self.session.history;
        style::title(ui, "This craft");
        // Actions assume a base at hand, so add the first one.
        let first = if h.is_empty() {
            0.0
        } else {
            self.bench.solution.header.problem.base_price
        };
        let spent: f64 = h.iter().map(|r| r.cost).fold(first, |a, b| a + b);
        icons::price(ui, "Spent: ", spent, self.divine, |t| t);
        let average = self.bench.solution.header.overview.expected;
        icons::price(ui, "Average for this target: ", average, self.divine, |t| t);
        muted(
            ui,
            format!(
                "{} actions, {} items discarded",
                number_int(h.iter().map(|r| r.uses.unwrap_or(1) as usize).sum()),
                number_int(h.iter().filter(|r| r.fresh_base).count())
            ),
        );
        let solution = &self.bench.solution;
        if let Some(r) = &solution.header.problem.rising {
            let next = format!(
                "Base {} of {}, the next one costs about ",
                number_int(self.session.bases()),
                number_int(r.market as usize)
            );
            icons::price(ui, &next, solution.next_base(), self.divine, style::quiet);
        }
        let mut undo = false;
        let mut reset = false;
        ui.horizontal(|ui| {
            undo = ui
                .add_enabled(!h.is_empty(), egui::Button::new("Undo"))
                .clicked();
            ui.menu_button("Start over...", |ui| {
                ui.label("Forget this craft and its costs?");
                if ui.button("Yes, start over").clicked() {
                    reset = true;
                    ui.close();
                }
            });
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                for (i, r) in h.iter().enumerate().rev().take(200) {
                    ui.horizontal_wrapped(|ui| {
                        muted(ui, format!("{}.", i + 1));
                        ui.label(if r.action == RESTART {
                            "Start over"
                        } else {
                            &r.action
                        });
                        if let Some(n) = r.uses {
                            ui.label(format!("x {}", number_int(n as usize)));
                        }
                        let recipe = self
                            .bench
                            .recipes
                            .iter()
                            .find(|x| x.action.name == r.action);
                        if let Some(x) = recipe.filter(|x| !x.items.is_empty()) {
                            icons::items(ui, &x.items, 20.0);
                        }
                    });
                }
            });
        if undo && let Some(r) = self.session.history.pop() {
            self.session.item = r.before;
            self.editing = None;
            self.changed();
        }
        if reset {
            self.session = Session {
                item: Item::base(),
                history: Vec::new(),
            };
            self.editing = None;
            self.changed();
        }
    }

    // ----- set item -----

    fn edit(&mut self, ui: &mut Ui) {
        let Some(mut item) = self.editing.take() else {
            return;
        };
        let (title, confirm) = if self.starting {
            ("Start with this item", "Start the craft")
        } else {
            ("Set item", "Use this item")
        };
        style::title(ui, title);
        for note in &self.notes {
            ui.add(egui::Label::new(RichText::new(note).color(style::LOW)).wrap());
        }
        ui.horizontal(|ui| {
            let all = [ItemRarity::Normal, ItemRarity::Magic, ItemRarity::Rare];
            let first = self.bench.start_rarity() as usize;
            for &r in &all[first..] {
                ui.selectable_value(&mut item.rarity, r, format!("{r:?}"));
            }
        });
        let mut remove = None;
        // What the buttons and checkboxes leave.
        let width = (ui.available_width() - 370.0).max(160.0);
        egui::Grid::new("edit")
            .num_columns(5)
            .spacing([14.0, 4.0])
            .show(ui, |ui| {
                for i in 0..item.mods.len() {
                    let m = &mut item.mods[i];
                    if ui.small_button("×").clicked() {
                        remove = Some(i);
                    }
                    ui.scope(|ui| {
                        ui.set_max_width(width);
                        ui.add(egui::Label::new(mod_label(&self.bench, m)).wrap());
                    });
                    let regular = matches!(m.kind, Kind::Regular { .. } | Kind::Other(_));
                    if regular {
                        ui.checkbox(&mut m.fractured, "fractured");
                        ui.checkbox(&mut m.desecrated, "desecrated");
                        ui.checkbox(&mut m.crafted, "crafted")
                            .on_hover_text("It came from an essence or a liquid emotion");
                    }
                    ui.end_row();
                }
            });
        if let Some(i) = remove {
            item.mods.remove(i);
        }
        let problem = self.item_problem(&item);
        ui.horizontal(|ui| {
            ui.label("Bought for");
            ui.add(
                egui::DragValue::new(&mut self.paid)
                    .range(0.0..=1_000_000.0)
                    .speed(0.5)
                    .max_decimals(1)
                    .suffix(" Ex"),
            )
            .on_hover_text("Counts as spent. Leave it at 0 if you didn't buy the item.");
        });
        if problem.is_none() && item.rarity != ItemRarity::Normal {
            self.compare(ui, &item);
        }
        ui.horizontal(|ui| {
            if style::main_button(ui, confirm, problem.is_none()).clicked() {
                if let Some((action, uses)) = self.after {
                    self.used_many(action, uses, item.clone());
                    return;
                }
                let before = std::mem::replace(&mut self.session.item, item.clone());
                // It replaces an unused base, which is already counted.
                let kept_base = self.paid > 0.0 && before == Item::base();
                let (action, cost) = if self.paid > 0.0 {
                    let bases = self.session.bases().saturating_sub(1);
                    let base = self.bench.solution.after_bases(bases).next_base();
                    (
                        format!("Bought an item for {}", self.money(self.paid)),
                        self.paid - if kept_base { base } else { 0.0 },
                    )
                } else if self.starting {
                    ("Started with another item".into(), 0.0)
                } else {
                    ("Item set by hand".into(), 0.0)
                };
                // Then the last item is given up.
                let fresh_base = self.starting && !before.mods.is_empty();
                self.session.history.push(Record {
                    action,
                    cost,
                    before,
                    fresh_base,
                    kept_base,
                    uses: None,
                });
                self.changed();
                return;
            }
            if ui.button("Cancel").clicked() {
                return;
            }
            if let Some(p) = &problem {
                ui.label(RichText::new(p).color(style::LOW));
            }
            self.editing = Some(item);
        });
        let Some(item) = &mut self.editing else {
            return;
        };
        ui.separator();
        ui.label("Add a mod:");
        let b = &self.bench;
        for side in [Side::Prefix, Side::Suffix] {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button(format!("An unwanted {}", side_name(side)))
                    .on_hover_text(OTHER)
                    .clicked()
                {
                    item.mods.push(ItemMod::new(Kind::Other(side.into())));
                }
                if ui
                    .button(format!("Abyssal Mark ({})", side_name(side)))
                    .clicked()
                {
                    item.mods.push(ItemMod {
                        crafted: true,
                        ..ItemMod::new(Kind::Mark(side.into()))
                    });
                }
                let problem = &b.solution.header.problem;
                let used = problem.forgemarks(&b.class).into_iter();
                for (name, min_level) in used.filter(|_| problem.methods.forgemarks) {
                    let grade = MARK_GRADES.iter().position(|&x| x == min_level);
                    let Some(grade) = grade else { continue };
                    if ui
                        .button(format!("Forgemark ({}, {name})", side_name(side)))
                        .on_hover_text("Put on a mod, but not reforged yet")
                        .clicked()
                    {
                        let kind = Kind::Forgemark(side.into(), grade);
                        item.mods.push(ItemMod::new(kind));
                    }
                }
            });
        }
        ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text("Search all mods, e.g. attack speed")
                .desired_width(280.0),
        );
        let words = self.search.to_lowercase();
        let mut kinds: Vec<Kind> = Vec::new();
        // Desecration-only mods are listed as `Kind::Special` below.
        for (group, _) in b
            .class
            .pool
            .groups
            .iter()
            .enumerate()
            .filter(|(_, g)| !matches!(g.source, Source::Desecration(_) | Source::Transformed))
        {
            let ilvl = b.solution.header.problem.ilvl;
            kinds.extend(
                b.class
                    .tiers(group, u32::MAX)
                    .into_iter()
                    .filter(|(t, _)| {
                        // An essence gives its mod at any item level.
                        let given = |e: &EssenceMod| e.group == group && e.tier == *t;
                        b.class.pool.groups[group].tiers[*t].level <= ilvl
                            || b.class.essences.iter().any(given)
                    })
                    .map(|(tier, _)| Kind::Regular { group, tier }),
            );
        }
        kinds.extend((0..b.class.exclusives.len()).map(Kind::Special));
        // Without a search, show the wanted mods.
        kinds.retain(|&k| {
            if words.trim().is_empty() {
                b.wanted(k).is_some() || b.blocks(k)
            } else {
                words
                    .split_whitespace()
                    .all(|w| b.mod_text(k).to_lowercase().contains(w))
            }
        });
        let from_essence = |k: Kind| b.group_data(k).is_some_and(|g| g.source == Source::Essence);
        let options: Vec<AddOption> = kinds
            .into_iter()
            .take(120)
            .map(|k| {
                (
                    ItemMod {
                        desecrated: matches!(k, Kind::Special(_)),
                        crafted: from_essence(k),
                        // Bloodforged mods, the Essence of the Breach and Potent Liquid Contempt.
                        fractured: b.group_data(k).is_some_and(|g| {
                            g.always_fractured() || g.source == Source::Bloodforged
                        }),
                        ..ItemMod::new(k)
                    },
                    None,
                    None,
                )
            })
            .collect();
        let mut chosen = None;
        mod_rows(ui, b, self.divine, "all mods", options.iter(), &mut chosen);
        item.mods.extend(chosen);
        // The rarity the mods need at least.
        let fits = |r| {
            [Side::Prefix, Side::Suffix]
                .iter()
                .all(|&s| b.count(item, s) <= b.capacity(r, s, item.runes, &item.mods))
        };
        if !fits(item.rarity) {
            item.rarity = if fits(ItemRarity::Magic) {
                ItemRarity::Magic
            } else {
                ItemRarity::Rare
            };
        }
    }

    /// Why an item can't exist, as far as the solver cares.
    /// Is the item in the editor a better start than a new base?
    fn compare(&mut self, ui: &mut Ui, item: &Item) {
        if self.worth.as_ref().is_none_or(|w| w.0 != *item) {
            self.worth = Some((item.clone(), self.bench.worth(item)));
        }
        let Some((_, worth)) = self.worth else {
            return;
        };
        let about = if worth.exact { "" } else { "about " };
        let new = self.bench.solution.from_new_base();
        egui::Grid::new("compare")
            .num_columns(2)
            .spacing([14.0, 4.0])
            .show(ui, |ui| {
                ui.label("Cost to finish it");
                let mut text = format!("{about}{}", self.money(worth.cost));
                if self.paid > 0.0 {
                    let total = self.money(self.paid + worth.cost);
                    text += &format!(", {total} with its price");
                }
                ui.label(RichText::new(text).strong());
                ui.end_row();
                ui.label("From a new base");
                ui.label(self.money(new));
                ui.end_row();
            });
        let (text, color) = if worth.price < 0.1 {
            ("Not worth it: a new base is as cheap".into(), style::LOW)
        } else if self.paid > worth.price {
            let limit = self.money(worth.price);
            (
                format!("Too expensive: only worth buying below {about}{limit}"),
                style::LOW,
            )
        } else {
            let limit = self.money(worth.price);
            (format!("Worth buying below {about}{limit}"), style::GOLD)
        };
        ui.label(RichText::new(text).color(color)).on_hover_text(
            "At this price, going on from this item costs as much on average as starting from a new base.",
        );
    }

    fn item_problem(&self, it: &Item) -> Option<String> {
        for side in [Side::Prefix, Side::Suffix] {
            let cap = self.bench.capacity(it.rarity, side, it.runes, &it.mods);
            if self.bench.count(it, side) > cap {
                return Some(format!(
                    "This {:?} item has room for {cap} {}.",
                    it.rarity,
                    if side == Side::Prefix {
                        "prefixes"
                    } else {
                        "suffixes"
                    }
                ));
            }
        }
        for (i, a) in it.mods.iter().enumerate() {
            let clash = |b: &ItemMod| {
                self.bench
                    .group_data(a.kind)
                    .zip(self.bench.group_data(b.kind))
                    .is_some_and(|(x, y)| x.shares_family(&y.families))
            };
            if it.mods[..i].iter().any(clash) {
                return Some(format!(
                    "Two mods of one family: {}",
                    self.bench.mod_text(a.kind)
                ));
            }
            if a.fractured && a.desecrated {
                return Some("A desecrated mod can't be fractured.".into());
            }
        }
        if it
            .mods
            .iter()
            .filter(|m| m.desecrated || matches!(m.kind, Kind::Mark(_)))
            .count()
            > 1
        {
            return Some("Only one mod can be desecrated (the Abyssal Mark counts).".into());
        }
        if it.mods.iter().any(|m| m.fractured)
            && (it.mods.iter()).any(|m| matches!(m.kind, Kind::Forgemark(..)))
        {
            return Some("An item with a fractured mod can't have Forgemarks.".into());
        }
        if !it.rune && it.mods.iter().filter(|m| m.crafted).count() > 1 {
            return Some("Only one mod can be crafted.".into());
        }
        None
    }
}

pub fn number_int(n: usize) -> String {
    if n < 1000 {
        n.to_string()
    } else {
        number(n as f64)
    }
}

const OTHER: &str = "A wanted mod at a too low tier doesn't belong here: it blocks the wanted tier, so choose it from the list.";

type AddOption = (ItemMod, Option<f64>, Option<f64>);

/// Possible new mods, one row per group with a button for each tier. Wanted and too low tiers get
/// their own rows. The order of the options is kept.
fn mod_rows<'a>(
    ui: &mut Ui,
    b: &Bench,
    divine: f64,
    id: &str,
    options: impl Iterator<Item = &'a AddOption>,
    chosen: &mut Option<ItemMod>,
) {
    let mut rows: Vec<Vec<&AddOption>> = Vec::new();
    for o in options {
        let same = |r: &&mut Vec<&AddOption>| match (r[0].0.kind, o.0.kind) {
            (Kind::Regular { group: x, .. }, Kind::Regular { group: y, .. }) => {
                x == y && b.wanted(r[0].0.kind) == b.wanted(o.0.kind)
            }
            _ => false,
        };
        match rows.iter_mut().find(same) {
            Some(r) => r.push(o),
            None => rows.push(vec![o]),
        }
    }
    egui::Grid::new(id)
        .num_columns(5)
        .striped(true)
        .spacing([14.0, 4.0])
        .show(ui, |ui| {
            for row in &rows {
                let first = row[0];
                muted(ui, side_name(b.side(first.0.kind)));
                if let Kind::Regular { group, .. } = first.0.kind {
                    ui.scope(|ui| {
                        ui.set_width(235.0);
                        ui.add(
                            egui::Label::new(mod_color(
                                b,
                                first.0.kind,
                                group_label(&b.class.pool.groups[group]),
                            ))
                            .wrap(),
                        );
                    });
                    ui.scope(|ui| {
                        ui.spacing_mut().button_padding.x = 5.0;
                        ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
                        ui.vertical(|ui| {
                            for line in row.chunks(8) {
                                ui.horizontal(|ui| {
                                    for o in line {
                                        let tier = b.tier_text(o.0.kind);
                                        if ui
                                            .button(mod_color(
                                                b,
                                                o.0.kind,
                                                if tier.is_empty() {
                                                    "This one".into()
                                                } else {
                                                    tier
                                                },
                                            ))
                                            .on_hover_text(b.mod_text(o.0.kind))
                                            .clicked()
                                        {
                                            *chosen = Some(o.0);
                                        }
                                    }
                                });
                            }
                        });
                    });
                } else {
                    ui.scope(|ui| {
                        ui.set_width(235.0);
                        ui.add(
                            egui::Label::new(mod_color(b, first.0.kind, b.mod_text(first.0.kind)))
                                .wrap(),
                        );
                    });
                    if ui.button("This one").clicked() {
                        *chosen = Some(first.0);
                    }
                }
                let chance: f64 = row.iter().filter_map(|o| o.1).fold(0.0, |a, b| a + b);
                ui.label(if chance > 0.0 {
                    percent(chance)
                } else {
                    String::new()
                });
                let cost = row.iter().filter_map(|o| o.2).fold(f64::INFINITY, f64::min);
                if cost.is_finite() {
                    icons::price(ui, "to finish: ", cost, divine, |t| t);
                } else {
                    ui.label("");
                }
                ui.end_row();
            }
        });
}

/// Button to use an action. Long names wrap at this width. True if clicked.
fn action_button(ui: &mut Ui, name: &str, width: f32) -> bool {
    ui.scope(|ui| {
        ui.set_max_width(width);
        ui.add(egui::Button::new(style::action_name(name)).wrap())
            .clicked()
    })
    .inner
}

/// Text of a mod: green if wanted, orange if it blocks a wanted one, e.g. at a too low tier.
fn mod_label(b: &Bench, m: &ItemMod) -> RichText {
    let tier = b.tier_text(m.kind);
    let mut text = if tier.is_empty() {
        b.mod_text(m.kind)
    } else {
        format!("{tier}  {}", b.mod_text(m.kind))
    };
    for (on, note) in [
        (m.fractured, "fractured"),
        (m.desecrated, "desecrated"),
        (m.crafted, "crafted"),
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
