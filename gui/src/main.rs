//! Crafting solver with a window: choose a target item, solve it, look at the plan, craft along.
//!
//! Run from the repository:  cargo run --release -p poe_gui

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod craft;
mod finish;
mod icons;
mod market;
mod overview;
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
    message: Option<String>,
    /// What is wrong with the changed texts.
    bad_texts: String,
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
            message: None,
            bad_texts: String::new(),
        };
        app.refresh_list();
        // Go on with the last item.
        if let Some(last) = app.list.first() {
            app.target.problem = last.header.problem.clone();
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
        }
        self.target.recheck();
    }

    fn start(&mut self, data: &Arc<GameData>, problem: Problem, ctx: &egui::Context) {
        self.message = None;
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
                self.target.problem = solution.header.problem.clone();
                let craft =
                    CraftScreen::new(data, solution.clone(), path.with_extension("craft.json"));
                self.open = Some(Open {
                    path,
                    base: solution.header.problem.base.clone(),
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
        self.job = None;
        self.refresh_list();
        match result {
            // Don't pull the user out of a craft.
            Ok(path) if self.tab == Tab::Target => self.load(data, path, Tab::Overview),
            Ok(_) => self.message = Some(tr!("app.solution_ready").into()),
            Err(e) if e == CANCELLED => {}
            Err(e) => self.message = Some(tr!("app.not_solved", reason = e)),
        }
    }

    fn solved_list(&mut self, ui: &mut Ui, data: &GameData) {
        style::title(ui, tr!("app.solved_items"));
        if self.list.is_empty() {
            style::muted(ui, tr!("app.nothing_yet"));
        }
        let mut load = None;
        let mut delete = None;
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                for e in &self.list {
                    let h = &e.header;
                    let base = data.class(&h.problem.class);
                    let base = base.map_or(h.problem.class.clone(), |c| base_name(c, &h.problem));
                    let open = self.open.as_ref().is_some_and(|o| o.path == e.path);
                    let m = &h.problem.methods;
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
                    let status = match e.status {
                        Status::Current => None,
                        Status::OtherPrices
                            if PriceSet::league_of(&h.price_label)
                                .is_some_and(|l| l != self.market.set.league) =>
                        {
                            Some((
                                tr!("app.other_league"),
                                style::MUTED,
                                tr!("app.other_league_tip"),
                            ))
                        }
                        Status::OtherPrices => Some((
                            tr!("app.older_prices"),
                            style::MUTED,
                            tr!("app.older_prices_tip"),
                        )),
                        Status::Outdated => {
                            Some((tr!("app.outdated"), style::LOW, tr!("app.outdated_tip")))
                        }
                    };
                    let r = style::entry(ui, open, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(base).strong());
                            let right = egui::Layout::right_to_left(egui::Align::Center);
                            ui.with_layout(right, |ui| {
                                icons::price(ui, "", h.overview.expected, h.divine, |t| {
                                    t.strong().color(style::GOLD)
                                });
                            });
                        });
                        let wanted = wanted_mods(data, &h.problem);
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
                        level = h.problem.ilvl,
                        price = style::money(h.problem.base_price, h.divine)
                    );
                    if let Some(r) = &h.problem.rising {
                        let later = style::money(r.later, h.divine);
                        tip.insert_str(
                            tip.len() - 1,
                            &tr!("app.entry_tip_rising", later = later, number = r.place()),
                        );
                    }
                    if !methods.is_empty() {
                        tip += &tr!("app.entry_tip_with", methods = methods.join(", "));
                    }
                    tip += &tr!("common.prices_from", source = h.price_label);
                    if let Some((_, _, why)) = status {
                        tip += &format!("\n{why}");
                    }
                    let r = r.on_hover_text(tip);
                    if r.clicked() {
                        load = Some(e.path.clone());
                    }
                    r.context_menu(|ui| {
                        if ui.button(tr!("app.delete")).clicked() {
                            delete = Some(e.path.clone());
                            ui.close();
                        }
                    });
                }
            });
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
            .default_size(240.0)
            .show(ui, |ui| self.solved_list(ui, &data));
        egui::CentralPanel::default().show(ui, |ui| match (self.tab, &mut self.open) {
            (Tab::Overview, Some(o)) => {
                let craft = o.craft.as_ref().ok();
                let recipes = craft.map_or(&[][..], |c| c.recipes());
                let starts = craft.map_or(&[][..], |c| &c.starts);
                let fractured = craft.map_or(&[][..], |c| &c.fractured);
                let start = overview::ui(
                    ui,
                    &o.solution.header,
                    recipes,
                    starts,
                    fractured,
                    &mut o.finish,
                    &data,
                    &Trade {
                        league: &self.market.set.league,
                        base: o.base.as_ref(),
                    },
                );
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
