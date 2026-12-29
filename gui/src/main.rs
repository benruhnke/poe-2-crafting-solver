//! Crafting solver with a window: choose a target item, solve it, look at the plan, craft along.
//!
//! Run from the repository:  cargo run --release -p poe_gui

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod craft;
mod icons;
mod job;
mod market;
mod overview;
mod paste;
mod price_field;
mod search;
mod solutions;
mod style;
mod target;

use craft::CraftScreen;
use eframe::egui::{self, RichText, Ui};
use job::Job;
use market::Market;
use overview::Trade;
use poe_calc::problem::{GameData, Problem};
use poe_calc::solution::{Cache, Solution};
use poe_calc::solve::CANCELLED;
use poe_calc::text::FILE as TEXTS;
use poe_calc::tr;
use solutions::{Chosen, Solutions};
use std::path::{Path, PathBuf};
use std::sync::Arc;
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

/// The solution on the Overview and Craft along pages.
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
    finish: crate::overview::finish::FinishCard,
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
    list: Solutions,
    message: Option<String>,
    /// What is wrong with the changed texts.
    bad_texts: String,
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
            list: Solutions::new(cache.clone()),
            cache,
            tab: Tab::Target,
            target: TargetScreen::new(),
            job: None,
            open: None,
            message: None,
            bad_texts: String::new(),
        };
        app.refresh_list();
        // Go on with the last item.
        if let (Some(last), Ok(data)) = (app.list.newest(), &app.data) {
            app.target.show(last.clone(), data);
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
            self.list.refresh(d);
        }
        self.target.recheck();
    }

    fn start(&mut self, data: &Arc<GameData>, problem: Problem, ctx: &egui::Context) {
        self.message = self.cache.save_target(&problem).err();
        self.refresh_list();
        self.job = Some(Job::start(
            data.clone(),
            self.cache.clone(),
            problem,
            self.target.memory_gb,
            ctx.clone(),
        ));
    }

    /// Opens a solution.
    fn load(&mut self, data: &GameData, path: PathBuf, tab: Tab) {
        match Solution::load(&path) {
            Ok(s) => {
                let solution = Arc::new(s);
                let mut problem = solution.header.problem.clone();
                // Without data for the comparison, only its own one.
                let own = || vec![problem.base.clone()];
                let bases = problem.equal_bases(data).unwrap_or_else(|_| own());
                if let Some(chosen) = self.list.base(&path)
                    && bases.contains(chosen)
                {
                    problem.base = chosen.clone();
                }
                self.target.show(problem.clone(), data);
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

    /// Is the solver done?
    fn poll(&mut self, data: &GameData, ctx: &egui::Context) {
        let Some(job) = &self.job else { return };
        let Some(result) = job.poll(ctx) else { return };
        if result.is_ok() {
            self.cache.remove_target(&job.problem);
        }
        self.job = None;
        self.refresh_list();
        match result {
            // Don't pull the user out of a craft.
            Ok(path) if self.tab == Tab::Target => {
                self.list.forget_base(&path);
                self.load(data, path, Tab::Overview);
            }
            Ok(_) => self.message = Some(tr!("app.solution_ready").into()),
            Err(e) if e == CANCELLED => {}
            Err(e) => self.message = Some(tr!("app.not_solved", reason = e)),
        }
    }

    fn solutions(&mut self, ui: &mut Ui, data: &GameData) {
        let context = solutions::Context {
            data,
            open: self.open.as_ref().map(|o| o.path.as_path()),
            solving: self.job.as_ref().map(|j| &j.problem),
            league: &self.market.set.league,
        };
        let (chosen, saved) = self.list.ui(ui, &context);
        if let Err(e) = saved {
            self.message = Some(e);
        }
        match chosen {
            Some(Chosen::Edit(p)) => {
                self.target.show(p, data);
                self.tab = Tab::Target;
            }
            Some(Chosen::Open(path)) => {
                let tab = if self.tab == Tab::Target {
                    Tab::Overview
                } else {
                    self.tab
                };
                self.load(data, path, tab);
            }
            Some(Chosen::Delete(path)) => {
                self.message = self.list.delete(&path).err();
                if self.open.as_ref().is_some_and(|o| o.path == path) {
                    self.open = None;
                    self.tab = Tab::Target;
                }
                self.refresh_list();
            }
            None => {}
        }
    }

    /// The pages to choose from, and what is going on.
    fn tabs(&mut self, ui: &mut Ui) {
        ui.add_space(5.0);
        ui.horizontal(|ui| {
            for (tab, text) in [
                (Tab::Target, tr!("app.tab_target")),
                (Tab::Overview, tr!("app.tab_overview")),
                (Tab::Craft, tr!("app.tab_craft")),
            ] {
                let enabled = tab == Tab::Target || self.open.is_some();
                let text = RichText::new(text).size(17.0);
                let b = egui::Button::new(text).selected(self.tab == tab);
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
                let seconds = format!("{:.0}", j.seconds());
                style::muted(ui, tr!("app.solving", seconds = seconds));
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
    }

    fn overview(&mut self, ui: &mut Ui, data: &GameData) {
        let Some(o) = &mut self.open else { return };
        let craft = o.craft.as_ref().ok();
        let before = o.base.clone();
        let start = overview::ui(
            ui,
            &o.solution.header,
            craft,
            &mut o.finish,
            data,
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
            self.message = self.list.choose_base(&o.path, o.base.clone()).err();
        }
        if let (Some(s), Ok(c)) = (start, &mut o.craft) {
            c.start_with(s.item, s.unwanted);
            self.tab = Tab::Craft;
        }
    }

    fn target(&mut self, ui: &mut Ui, data: &Arc<GameData>) {
        let ctx = ui.ctx().clone();
        let job = self.job.as_ref();
        match self.target.ui(ui, data, &self.cache, &self.market, job) {
            Some(Request::Solve(p)) => self.start(data, p, &ctx),
            Some(Request::Cancel) => self.job.iter().for_each(Job::cancel),
            Some(Request::Open(p)) => {
                if let Some(path) = self.cache.find(&p, data) {
                    self.load(data, path, Tab::Overview);
                    // Keep the chosen base: equal ones share a solution.
                    if let Some(o) = &mut self.open {
                        o.base = p.base.clone();
                        self.message = self.list.choose_base(&o.path, p.base.clone()).err();
                    }
                    self.target.show(p, data);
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
        self.poll(&data, ui.ctx());
        egui::Panel::top("tabs").show(ui, |ui| self.tabs(ui));
        egui::Panel::left("solved")
            .resizable(true)
            .default_size(260.0)
            .show(ui, |ui| self.solutions(ui, &data));
        egui::CentralPanel::default().show(ui, |ui| match (self.tab, &mut self.open) {
            (Tab::Overview, Some(_)) => self.overview(ui, &data),
            (Tab::Craft, Some(o)) => match &mut o.craft {
                Ok(c) => c.ui(ui, &data),
                Err(e) => {
                    ui.label(RichText::new(tr!("app.cant_craft", reason = e)).color(style::BAD));
                }
            },
            _ => self.target(ui, &data),
        });
    }

    /// Stop the solver with the window.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.job.iter().for_each(Job::cancel);
    }
}
