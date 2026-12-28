//! Crafting solver with a window: choose a target item, solve it, look at the plan, craft along.
//!
//! Run from the repository:  cargo run --release -p poe_gui

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod craft;
mod finish;
mod icons;
mod market;
mod overview;
mod plan;
mod style;
mod target;

use craft::CraftScreen;
use eframe::egui::{self, RichText, Ui};
use market::Market;
use overview::Trade;
use poe_calc::data::{Side, Source};
use poe_calc::prices::PriceSet;
use poe_calc::problem::{GameData, ItemClass, NORMAL_QUALITY, Problem, Wanted, group_label, solve};
use poe_calc::solution::{Cache, Entry, Solution, Status};
use poe_calc::solve::{CANCELLED, Control};
use poe_calc::text::FILE as TEXTS;
use poe_calc::tr;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Instant;
use target::{Request, TargetScreen};

fn main() -> eframe::Result {
    // Leave one core to the window, so that it stays responsive while solving.
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(cores.saturating_sub(1).max(1))
        .build_global();
    let problems = project_dir().map_or(Vec::new(), |d| poe_calc::text::load(&d.join(TEXTS)));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 860.0])
            .with_min_inner_size([900.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native(
        tr!("app.window_title"),
        options,
        Box::new(|cc| {
            style::setup(&cc.egui_ctx);
            let mut app = App::new(&cc.egui_ctx);
            app.bad_texts = problems.join("\n");
            Ok(Box::new(app))
        }),
    )
}

const DATABASE: &str = "data/mods.sqlite";

/// The repository: where this was built, or above the program or the current folder if it was
/// moved.
fn project_dir() -> Option<PathBuf> {
    let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let from = [std::env::current_dir().ok(), std::env::current_exe().ok()];
    let above = from
        .iter()
        .flatten()
        .flat_map(|p| p.ancestors().map(Path::to_path_buf));
    std::iter::once(built)
        .chain(above)
        .find(|p| p.join(DATABASE).is_file())
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Target,
    Overview,
    Craft,
}

struct Job {
    problem: Problem,
    control: Arc<Control>,
    started: Instant,
    result: mpsc::Receiver<Result<PathBuf, String>>,
}

struct Open {
    path: PathBuf,
    solution: Arc<Solution>,
    /// The base to look for on the trade site. Equal ones share a solution.
    base: Option<String>,
    /// All of these.
    bases: Vec<Option<String>>,
    base_search: String,
    /// Error text if the model can't be rebuilt.
    craft: Result<CraftScreen, String>,
    finish: finish::FinishCard,
}

struct App {
    /// Error text if the game data can't be read.
    data: Result<Arc<GameData>, String>,
    market: Market,
    cache: Arc<Cache>,
    tab: Tab,
    target: TargetScreen,
    job: Option<Job>,
    open: Option<Open>,
    list: Vec<Entry>,
    /// Targets that were given to the solver, but have no solution.
    unsolved: Vec<(PathBuf, Problem)>,
    view: ListView,
    /// The solution to delete, if the player confirms it.
    deleting: Option<PathBuf>,
    message: Option<String>,
    /// What is wrong with the changed texts.
    bad_texts: String,
}

/// What the player has set in the list of solutions, by their file names without the extension.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct ListView {
    collapsed: BTreeSet<String>,
    /// Other bases than the ones that were solved.
    bases: BTreeMap<String, Option<String>>,
}

impl ListView {
    const FILE: &str = "list.json";

    fn load(dir: &Path) -> ListView {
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
fn wanted_mods(data: &GameData, p: &Problem) -> Vec<(usize, Vec<WantedMod>)> {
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
    let lines = p.lines.iter();
    let mut lines: Vec<(usize, Vec<WantedMod>)> = lines
        .map(|l| (l.count, l.mods.iter().filter_map(wanted).collect()))
        .collect();
    lines.sort_by_key(|(_, mods)| mods.first().is_some_and(|m| m.side == Side::Suffix));
    lines
}

/// The item type, or the base where it makes a difference to the solver. Ordinary bases of a type
/// share their solutions.
fn base_name(class: &ItemClass, p: &Problem) -> String {
    let differs = class.bases.iter().find(|b| {
        Some(&b.name) == p.base.as_ref()
            && (b.max_quality != NORMAL_QUALITY || b.max_affixes() != class.normal_affixes())
    });
    differs.map_or(&class.name, |b| &b.name).clone()
}

impl App {
    fn new(ctx: &egui::Context) -> App {
        let dir = project_dir();
        if let Some(d) = &dir {
            icons::setup(ctx, &d.join("data/assets"));
        }
        let cache_dir = dir.clone().unwrap_or_default().join("cache");
        let mut market = Market::new(cache_dir.clone());
        let data = dir
            .as_ref()
            .ok_or(tr!("app.no_database", database = DATABASE))
            .and_then(|d| GameData::load(&d.join(DATABASE), &market.set))
            .map(Arc::new);
        if data.is_ok() && market.stale {
            market.refresh(ctx);
        }
        let view = ListView::load(&cache_dir);
        let cache = Arc::new(Cache { dir: cache_dir });
        let mut app = App {
            data,
            market,
            cache,
            tab: Tab::Target,
            target: TargetScreen::new(),
            job: None,
            open: None,
            list: Vec::new(),
            unsolved: Vec::new(),
            view,
            deleting: None,
            message: None,
            bad_texts: String::new(),
        };
        app.refresh_list();
        // Go on with the last item.
        let time = |p: &Path| p.metadata().and_then(|m| m.modified()).ok();
        let solved = app.list.first().map(|e| (time(&e.path), &e.header.problem));
        let unsolved = app.unsolved.first().map(|(path, p)| (time(path), p));
        if let Some((_, last)) = solved.into_iter().chain(unsolved).max_by_key(|x| x.0) {
            app.target.problem = last.clone();
        }
        app
    }

    /// After a change of the prices.
    fn use_prices(&mut self) {
        if let Ok(d) = &self.data {
            let set = &self.market.set;
            self.data = Ok(Arc::new(d.with_prices(set.prices.clone(), set.label())));
            self.refresh_list();
        }
    }

    fn refresh_list(&mut self) {
        if let Ok(d) = &self.data {
            self.list = self.cache.list(d);
            self.unsolved = self.cache.targets();
        }
        self.target.recheck();
    }

    fn start(&mut self, data: &Arc<GameData>, problem: Problem, ctx: &egui::Context) {
        self.message = self.cache.save_target(&problem).err();
        self.refresh_list();
        let control = Arc::new(Control::default());
        control.max_bytes.store(
            (self.target.memory_gb * 1e9) as usize,
            std::sync::atomic::Ordering::Relaxed,
        );
        let (send, result) = mpsc::channel();
        let (d, c, p, cache, ctx) = (
            data.clone(),
            control.clone(),
            problem.clone(),
            self.cache.clone(),
            ctx.clone(),
        );
        let started = Instant::now();
        std::thread::spawn(move || {
            let run = || {
                let solved = solve(&d, &p, c.clone())?;
                c.update(|p| p.phase = tr!("progress.simulating").into());
                let solution = Solution::new(&solved, &d, started.elapsed().as_secs_f64())?;
                c.check()?;
                cache.store(&solution, &d)
            };
            let _ = send.send(run());
            ctx.request_repaint();
        });
        self.job = Some(Job {
            problem,
            control,
            started,
            result,
        });
    }

    fn load(&mut self, data: &GameData, path: PathBuf, tab: Tab) {
        match Solution::load(&path) {
            Ok(s) => {
                let solution = Arc::new(s);
                let mut problem = solution.header.problem.clone();
                // Without data for the comparison, only its own one.
                let own = || vec![problem.base.clone()];
                let bases = problem.equal_bases(data).unwrap_or_else(|_| own());
                if let Some(chosen) = self.view.bases.get(&stem(&path))
                    && bases.contains(chosen)
                {
                    problem.base = chosen.clone();
                }
                self.target.problem = problem.clone();
                let craft =
                    CraftScreen::new(data, solution.clone(), path.with_extension("craft.json"));
                self.open = Some(Open {
                    path,
                    base: problem.base,
                    bases,
                    base_search: String::new(),
                    solution,
                    craft,
                    finish: Default::default(),
                });
                self.tab = tab;
                self.message = None;
            }
            Err(e) => self.message = Some(e),
        }
    }

    fn poll(&mut self, data: &GameData, ctx: &egui::Context) {
        let Some(job) = &self.job else { return };
        let result = match job.result.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err(tr!("app.solver_stopped").into()),
        };
        if result.is_ok() {
            self.cache.remove_target(&job.problem);
        }
        self.job = None;
        self.refresh_list();
        match result {
            // Don't pull the user out of a craft.
            Ok(path) if self.tab == Tab::Target => {
                self.view.bases.remove(&stem(&path));
                self.load(data, path, Tab::Overview);
            }
            Ok(_) => self.message = Some(tr!("app.solution_ready").into()),
            Err(e) if e == CANCELLED => {}
            Err(e) => self.message = Some(tr!("app.not_solved", reason = e)),
        }
    }

    fn solved_list(&mut self, ui: &mut Ui, data: &GameData) {
        let mut view = self.view.clone();
        ui.horizontal(|ui| {
            style::title(ui, tr!("app.solved_items"));
            if self.list.is_empty() && self.unsolved.is_empty() {
                return;
            }
            let right = egui::Layout::right_to_left(egui::Align::Center);
            ui.with_layout(right, |ui| {
                let paths = || self.list.iter().map(|e| &e.path);
                let unsolved = || self.unsolved.iter().map(|u| &u.0);
                let stems = || paths().chain(unsolved()).map(|p| stem(p));
                if stems().all(|s| view.collapsed.contains(&s)) {
                    if ui.add(style::small_button(tr!("app.expand_all"))).clicked() {
                        view.collapsed.clear();
                    }
                } else if ui
                    .add(style::small_button(tr!("app.collapse_all")))
                    .clicked()
                {
                    view.collapsed = stems().collect();
                }
            });
        });
        if self.list.is_empty() && self.unsolved.is_empty() {
            style::muted(ui, tr!("app.nothing_yet"));
        }
        let mut load = None;
        let mut edit = None;
        let mut delete = None;
        let mut deleting = self.deleting.clone();
        // Keep the scroll bar off the buttons.
        ui.spacing_mut().scroll.floating_allocated_width = 9.0;
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                let unsolved = self.unsolved.iter().map(|(path, p)| (path, p, None));
                let solved = self.list.iter();
                let solved = solved.map(|e| (&e.path, &e.header.problem, Some(e)));
                for (path, problem, entry) in unsolved.chain(solved) {
                    let base = data.class(&problem.class);
                    let base = base.map_or(problem.class.clone(), |c| base_name(c, problem));
                    let open = self.open.as_ref().is_some_and(|o| o.path == *path);
                    let m = &problem.methods;
                    let methods: Vec<&str> = [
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
                    .collect();
                    let status = match entry.map(|e| (&e.header, e.status)) {
                        None if self.job.as_ref().is_some_and(|j| j.problem == *problem) => {
                            Some((tr!("app.being_solved"), style::GOLD, ""))
                        }
                        None => Some((
                            tr!("app.not_solved_yet"),
                            style::LOW,
                            tr!("app.not_solved_yet_tip"),
                        )),
                        Some((_, Status::Current)) => None,
                        Some((h, Status::OtherPrices))
                            if PriceSet::league_of(&h.price_label)
                                .is_some_and(|l| l != self.market.set.league) =>
                        {
                            Some((
                                tr!("app.other_league"),
                                style::MUTED,
                                tr!("app.other_league_tip"),
                            ))
                        }
                        Some((_, Status::OtherPrices)) => Some((
                            tr!("app.older_prices"),
                            style::MUTED,
                            tr!("app.older_prices_tip"),
                        )),
                        Some((_, Status::Outdated)) => {
                            Some((tr!("app.outdated"), style::LOW, tr!("app.outdated_tip")))
                        }
                    };
                    let divine = entry.map_or_else(
                        || data.prices.get("Divine Orb").unwrap_or(f64::MAX),
                        |e| e.header.divine,
                    );
                    let name = stem(path);
                    let collapsed = view.collapsed.contains(&name);
                    let r = style::entry(ui, open, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let size = egui::vec2(10.0, 16.0);
                            let (_, fold) = ui.allocate_exact_size(size, egui::Sense::click());
                            let openness = if collapsed { 0.0 } else { 1.0 };
                            egui::collapsing_header::paint_default_icon(ui, openness, &fold);
                            let tip = if collapsed {
                                tr!("app.expand_tip")
                            } else {
                                tr!("app.collapse_tip")
                            };
                            if fold.on_hover_text(tip).clicked() {
                                if collapsed {
                                    view.collapsed.remove(&name);
                                } else {
                                    view.collapsed.insert(name.clone());
                                }
                            }
                            let right = egui::Layout::right_to_left(egui::Align::Center);
                            ui.with_layout(right, |ui| {
                                let cross = egui::Button::new(style::quiet(RichText::new("×")));
                                if ui
                                    .add(cross.small().frame(false))
                                    .on_hover_text(tr!("app.delete"))
                                    .clicked()
                                {
                                    deleting = Some(path.clone());
                                }
                                if let Some(h) = entry.map(|e| &e.header) {
                                    icons::price(ui, "", h.overview.expected, h.divine, |t| {
                                        t.strong().color(style::GOLD)
                                    });
                                }
                                // What is left of the line.
                                let left = egui::Layout::left_to_right(egui::Align::Center);
                                ui.with_layout(left, |ui| {
                                    let name = RichText::new(base).strong();
                                    ui.add(egui::Label::new(name).truncate());
                                });
                            });
                        });
                        if deleting.as_ref() == Some(path) {
                            let question = if entry.is_some() {
                                tr!("app.delete_question")
                            } else {
                                tr!("app.delete_target_question")
                            };
                            ui.add(egui::Label::new(question).wrap());
                            ui.horizontal(|ui| {
                                let yes = RichText::new(tr!("app.delete_yes")).color(style::BAD);
                                if ui.button(yes).clicked() {
                                    delete = deleting.take();
                                }
                                if ui.button(tr!("common.cancel")).clicked() {
                                    deleting = None;
                                }
                            });
                        }
                        let wanted = wanted_mods(data, problem);
                        if collapsed {
                            let names = wanted.iter().flat_map(|l| &l.1);
                            let names: Vec<&str> = names.map(|m| m.name.as_str()).collect();
                            let names = RichText::new(names.join(", ")).size(12.5);
                            ui.add(egui::Label::new(style::quiet(names)).truncate());
                            return;
                        }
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
                        if let Some((text, color, _)) = status {
                            style::tag(ui, text, color);
                        }
                    });
                    let mut tip = tr!(
                        "app.entry_tip",
                        level = problem.ilvl,
                        price = style::money(problem.base_price, divine)
                    );
                    if let Some(r) = &problem.rising {
                        let later = style::money(r.later, divine);
                        tip.insert_str(
                            tip.len() - 1,
                            &tr!("app.entry_tip_rising", later = later, number = r.place()),
                        );
                    }
                    if !methods.is_empty() {
                        tip += &tr!("app.entry_tip_with", methods = methods.join(", "));
                    }
                    if let Some(e) = entry {
                        tip += &tr!("common.prices_from", source = e.header.price_label);
                    }
                    if let Some((_, _, why)) = status {
                        tip = format!("{}\n{why}", tip.trim_end());
                    }
                    let r = r.on_hover_text(tip);
                    if r.clicked() {
                        if entry.is_some() {
                            load = Some(path.clone());
                        } else {
                            edit = Some(problem.clone());
                        }
                    }
                    r.context_menu(|ui| {
                        if ui.button(tr!("app.delete")).clicked() {
                            deleting = Some(path.clone());
                            ui.close();
                        }
                    });
                }
            });
        self.deleting = deleting;
        if view != self.view {
            self.view = view;
            self.message = self.view.save(&self.cache.dir).err();
        }
        if let Some(p) = edit {
            self.target.problem = p;
            self.tab = Tab::Target;
        }
        if let Some(p) = load {
            let tab = if self.tab == Tab::Target {
                Tab::Overview
            } else {
                self.tab
            };
            self.load(data, p, tab);
        }
        if let Some(p) = delete {
            let gone = std::fs::remove_file(&p);
            let _ = std::fs::remove_file(p.with_extension("craft.json"));
            if gone.is_ok() {
                self.view.collapsed.remove(&stem(&p));
                self.view.bases.remove(&stem(&p));
                let _ = self.view.save(&self.cache.dir);
            }
            self.message = gone.err().map(|e| e.to_string());
            if self.open.as_ref().is_some_and(|o| o.path == p) {
                self.open = None;
                self.tab = Tab::Target;
            }
            self.refresh_list();
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        if self.market.poll() {
            self.use_prices();
        }
        let data = match &self.data {
            Ok(d) => d.clone(),
            Err(e) => {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.label(RichText::new(tr!("app.no_data", reason = e)).color(style::BAD))
                });
                return;
            }
        };
        let ctx = ui.ctx().clone();
        self.poll(&data, &ctx);
        egui::Panel::top("tabs").show(ui, |ui| {
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                for (tab, text) in [
                    (Tab::Target, tr!("app.tab_target")),
                    (Tab::Overview, tr!("app.tab_overview")),
                    (Tab::Craft, tr!("app.tab_craft")),
                ] {
                    let enabled = tab == Tab::Target || self.open.is_some();
                    let b =
                        egui::Button::new(RichText::new(text).size(17.0)).selected(self.tab == tab);
                    if ui
                        .add_enabled(enabled, b)
                        .on_disabled_hover_text(tr!("app.tab_disabled_tip"))
                        .clicked()
                    {
                        self.tab = tab;
                    }
                }
                if let (Some(j), true) = (&self.job, self.tab != Tab::Target) {
                    ui.spinner();
                    style::muted(
                        ui,
                        tr!(
                            "app.solving",
                            seconds = format!("{:.0}", j.started.elapsed().as_secs_f64())
                        ),
                    );
                }
                if let Some(m) = &self.message {
                    ui.label(RichText::new(m).color(style::LOW));
                }
            });
            if !self.bad_texts.is_empty() {
                let text = tr!("app.bad_texts", file = TEXTS, problems = self.bad_texts);
                ui.label(RichText::new(text).color(style::LOW));
            }
            ui.add_space(3.0);
        });
        egui::Panel::left("solved")
            .resizable(true)
            .default_size(260.0)
            .show(ui, |ui| self.solved_list(ui, &data));
        egui::CentralPanel::default().show(ui, |ui| match (self.tab, &mut self.open) {
            (Tab::Overview, Some(o)) => {
                let craft = o.craft.as_ref().ok();
                let recipes = craft.map_or(&[][..], |c| c.recipes());
                let starts = craft.map_or(&[][..], |c| &c.starts);
                let fractured = craft.map_or(&[][..], |c| &c.fractured);
                let before = o.base.clone();
                let start = overview::ui(
                    ui,
                    &o.solution.header,
                    recipes,
                    starts,
                    fractured,
                    &mut o.finish,
                    &data,
                    Trade {
                        league: &self.market.set.league,
                        base: &mut o.base,
                        bases: &o.bases,
                        typed: &mut o.base_search,
                    },
                );
                if o.base != before {
                    // The Target page shows the same item, unless it was changed there.
                    let shown = Problem {
                        base: before,
                        ..o.solution.header.problem.clone()
                    };
                    if self.target.problem == shown {
                        self.target.problem.base = o.base.clone();
                    }
                    self.view.bases.insert(stem(&o.path), o.base.clone());
                    self.message = self.view.save(&self.cache.dir).err();
                }
                if let (Some(s), Ok(c)) = (start, &mut o.craft) {
                    c.start_with(s.item, s.unwanted);
                    self.tab = Tab::Craft;
                }
            }
            (Tab::Craft, Some(o)) => match &mut o.craft {
                Ok(c) => c.ui(ui, &data),
                Err(e) => {
                    ui.label(RichText::new(tr!("app.cant_craft", reason = e)).color(style::BAD));
                }
            },
            _ => {
                let running = self.job.as_ref().map(|j| {
                    (
                        &j.problem,
                        j.control.progress.lock().unwrap().clone(),
                        j.started.elapsed().as_secs_f64(),
                    )
                });
                match self
                    .target
                    .ui(ui, &data, &self.cache, &self.market, running)
                {
                    Some(Request::Solve(p)) => self.start(&data, p, &ctx),
                    Some(Request::Cancel) => self.job.iter().for_each(|j| j.control.cancel()),
                    Some(Request::Open(p)) => {
                        if let Some(path) = self.cache.find(&p, &data) {
                            self.load(&data, path, Tab::Overview);
                            // Keep the chosen base: equal ones share a solution.
                            if let Some(o) = &mut self.open {
                                o.base = p.base.clone();
                                self.view.bases.insert(stem(&o.path), p.base.clone());
                                self.message = self.view.save(&self.cache.dir).err();
                            }
                            self.target.problem = p;
                        }
                    }
                    Some(Request::Prices) => self.market.refresh(&ctx),
                    Some(Request::League(league)) => {
                        if self.market.choose(league, &ctx) {
                            self.use_prices();
                        }
                    }
                    None => {}
                }
            }
        });
    }

    /// Stop the solver with the window.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.job.iter().for_each(|j| j.control.cancel());
    }
}
