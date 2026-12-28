//! Solved problems as compact files: the cache of the GUI.
//!
//! A `Solution` keeps the best action and the expected remaining cost of *every* item state, not
//! only of those the best plan visits, so that a crafter can leave the plan and still get advice.
//! Transitions are not stored: `Model::apply` recomputes them for one item at a time.

use crate::data::Prices;
use crate::lock::Foresight;
use crate::model::{Fractured, GOOD, Model, Op, Rarity, State};
use crate::prices::PriceSet;
use crate::problem::{
    CLEAR_FORESIGHT, Detail, GameData, LOCK, Problem, SETS_RULE, SIDE_RULE, SIMILAR_RULE, Solved,
    base_item, start_rarity,
};
use crate::rising::{Chain, Need, StartLine};
use crate::solve::Policy;
use crate::tr;
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAGIC: &[u8; 8] = b"POECRFT1";
const EXTENSION: &str = "solution";
/// A problem without a solution yet.
const TARGET: &str = "target";

/// Numbers for the overview page. All counts are averages per finished item.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Overview {
    /// Expected cost in Exalted Orbs (exact), with the first base; the rest comes from simulated
    /// crafts.
    pub expected: f64,
    pub runs: usize,
    pub p10: f64,
    pub median: f64,
    pub p90: f64,
    pub p99: f64,
    pub shopping: Vec<Purchase>,
    /// One per number of finished target mods.
    pub stages: Vec<Stage>,
    /// (what the discarded item looked like, how many), most frequent first.
    pub discards: Vec<(String, f64)>,
    pub total_discards: f64,
    /// How the finished item of a typical run was made, without the detours.
    pub example: Vec<Step>,
    /// What Hinekora's Lock is worth. Missing in files from before it existed.
    #[serde(default)]
    pub lock: Option<LockValue>,
}

/// Up to which price Hinekora's Lock helps, if it is not part of the plan.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LockValue {
    pub price: f64,
    /// Highest price at which it helps.
    pub limit: f64,
    /// The item where that is so, and the currency whose preview saves the most.
    pub item: String,
    pub action: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Purchase {
    pub item: String,
    pub count: f64,
    pub price: f64,
}

/// Everything that happens while the item has `done` of the wanted mods.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Stage {
    pub done: usize,
    pub spend: f64,
    pub discards: f64,
    /// Most expensive situations first.
    pub situations: Vec<Situation>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Situation {
    pub item: String,
    pub action: String,
    pub uses: f64,
    pub spend: f64,
    /// Expected cost from here to the finished item.
    pub remaining: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Step {
    pub item: String,
    pub action: String,
    /// Chance that the action leads straight to the next step (for the last one: to the finished
    /// item).
    pub chance: f64,
    pub remaining: f64,
}

/// First part of a solution file, readable without the rest.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Header {
    /// With a rising base price: the plans, seen from a new base.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plans: Vec<StartLine>,
    /// See `Problem::key`.
    pub key: String,
    pub problem: Problem,
    #[serde(alias = "price_file")]
    pub price_label: String,
    /// The prices it was solved with, to craft along after they have changed. Without them, it was
    /// solved with the built-in ones: files from before 2026-12-24 don't say.
    #[serde(default)]
    pub prices: Option<Prices>,
    pub divine: f64,
    pub states: usize,
    pub solve_seconds: f64,
    /// Does the file say how likely each item gets finished? Files from before 2026-12-27 don't.
    #[serde(default)]
    pub finish: bool,
    pub actions: Vec<String>,
    pub overview: Overview,
}

#[derive(Clone)]
pub struct Solution {
    pub header: Arc<Header>,
    table: Arc<Table>,
    /// With a rising base price: the costs by the number of bases bought, and that number.
    chain: Option<(Arc<Chain>, usize)>,
}

struct Table {
    /// Bytes per packed state.
    width: usize,
    /// Packed states, sorted.
    keys: Vec<u8>,
    /// With a rising base price, for the first base.
    costs: Vec<f32>,
    /// Index into `Header::actions`; `DONE` for finished items.
    best: Vec<u16>,
    /// Chance to finish the item instead of giving it up. Empty if unknown.
    finish: Vec<f32>,
    /// One for each of `Header::plans`.
    plans: Vec<PlanTable>,
}

/// See the module `rising`.
struct PlanTable {
    x: Vec<f32>,
    y: Vec<f32>,
    best: Vec<u16>,
}

pub const DONE: u16 = u16::MAX;

/// Marks bytes that hold the Forgemarks of one side. The codes of fractured mods are smaller.
const MARKS: u8 = 1 << 7;

/// Fixed-width form of a state. The levels of junk mods are left out: they only repeat the junk counts
/// without level cuts, which the general setup never uses.
fn pack(model: &Model, s: &State, out: &mut Vec<u8>) {
    debug_assert!(model.options.level_cuts.is_empty());
    // Runes and level buckets are 0 without the newer methods, so older files stay readable.
    out.extend([s.rarity as u8 | s.runes << 2, s.frac, s.abyss, s.crafted]);
    out.extend((s.tgt.iter().zip(&s.tgt_lvl)).map(|(t, level)| t | level << 2));
    out.extend_from_slice(&s.junk);
    let n = s.tgt.len() + s.junk.len();
    let frac = out.len() - n - 3;
    let locked = out.len();
    (0..n).for_each(|i| out.push(s.locked.get(i).copied().unwrap_or(0)));
    if s.has_marks() {
        // An item with Forgemarks has no fractured mod, so these two bytes are 0.
        out[frac] = MARKS | s.pending[0];
        out[locked] = MARKS | s.pending[1];
    }
}

impl Header {
    /// How many bases a craft needs.
    pub fn need(&self) -> Need {
        match self.chain() {
            Some(c) => c.need(),
            None => {
                let given_up = self.overview.total_discards;
                Need::constant(given_up / (1.0 + given_up))
            }
        }
    }

    fn chain(&self) -> Option<Chain> {
        let rising = self.problem.rising.as_ref()?;
        let prices = rising.prices(self.problem.base_price);
        (!self.plans.is_empty()).then(|| Chain::new(&prices, &self.plans))
    }

    /// The game data with the prices this was solved with.
    pub fn data(&self, data: &GameData) -> GameData {
        let prices = self.prices.clone();
        data.with_prices(
            prices.unwrap_or_else(|| PriceSet::built_in().prices),
            self.price_label.clone(),
        )
    }
}

impl Solution {
    pub fn new(solved: &Solved, data: &GameData, solve_seconds: f64) -> Result<Solution, String> {
        let (m, mdp) = (&solved.model, &solved.mdp);
        let width = 4 + 2 * (m.targets.len() + m.classes.len());
        let mut keys = Vec::with_capacity(width * mdp.states.len());
        mdp.states.iter().for_each(|s| pack(m, s, &mut keys));
        let mut order: Vec<usize> = (0..mdp.states.len()).collect();
        let key = |i: usize| &keys[i * width..(i + 1) * width];
        order.sort_unstable_by(|&a, &b| key(a).cmp(key(b)));
        let best = |policy: &Policy| {
            let action = |&s: &usize| {
                if mdp.terminal[s] {
                    DONE
                } else {
                    mdp.choices[s][policy[s]].action as u16
                }
            };
            order.iter().map(action).collect()
        };
        let sorted = |v: &[f64]| order.iter().map(|&s| v[s] as f32).collect();
        let plans = solved.plans.iter().flat_map(|p| &p.best);
        let table = Table {
            width,
            keys: order.iter().flat_map(|&i| key(i).iter().copied()).collect(),
            costs: sorted(&solved.values),
            best: best(&solved.policy),
            finish: sorted(&solved.finish),
            plans: plans
                .map(|b| PlanTable {
                    x: sorted(&b.cycle.x),
                    y: sorted(&b.cycle.y),
                    best: best(&b.policy),
                })
                .collect(),
        };
        Ok(Solution::with_table(
            Header {
                plans: solved.plans.iter().flat_map(|p| p.lines.clone()).collect(),
                key: solved.problem.key(data)?,
                problem: solved.problem.clone(),
                price_label: data.price_label.clone(),
                prices: Some(data.prices.clone()),
                divine: data.prices.get("Divine Orb")?,
                states: mdp.states.len(),
                solve_seconds,
                finish: true,
                actions: mdp.action_names.clone(),
                overview: Overview {
                    lock: lock_value(solved, data)?,
                    ..overview(solved)
                },
            },
            table,
        ))
    }

    fn with_table(header: Header, table: Table) -> Solution {
        Solution {
            chain: header.chain().map(|c| (Arc::new(c), 1)),
            header: Arc::new(header),
            table: Arc::new(table),
        }
    }

    /// The same solution for a player who has bought this many bases. 0 = before the first one, which
    /// is the time to compare it with other items on the market.
    pub fn after_bases(&self, bases: usize) -> Solution {
        let chain = self.chain.as_ref().map(|(c, _)| (c.clone(), bases));
        Solution {
            chain,
            ..self.clone()
        }
    }

    /// Price of the next base.
    pub fn next_base(&self) -> f64 {
        match &self.chain {
            Some((c, bases)) => c.next_price(*bases),
            None => self.header.problem.base_price,
        }
    }

    /// Expected cost to finish from a new base, with its price.
    pub fn from_new_base(&self) -> f64 {
        match &self.chain {
            Some((c, bases)) => c.back(*bases) + self.header.problem.base_price,
            None => self.header.overview.expected,
        }
    }

    /// Where a state is in the table.
    fn position(&self, model: &Model, s: &State) -> Option<usize> {
        let t = &*self.table;
        let mut key = Vec::with_capacity(t.width);
        pack(model, s, &mut key);
        if key.len() != t.width {
            return None;
        }
        let (mut lo, mut hi) = (0, t.costs.len());
        while lo < hi {
            let mid = (lo + hi) / 2;
            match t.keys[mid * t.width..(mid + 1) * t.width].cmp(&key) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Some(mid),
            }
        }
        None
    }

    /// With a rising base price: the best plan for the number of bases bought, and its cost.
    fn plan(&self, at: usize) -> Option<(&PlanTable, f64)> {
        let (c, bases) = self.chain.as_ref()?;
        let back = c.back(*bases);
        let cost = |p: &PlanTable| f64::from(p.x[at]) + f64::from(p.y[at]) * back;
        let all = self.table.plans.iter().map(|p| (p, cost(p)));
        all.min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Expected remaining cost and best action of a state (`None` = finished).
    pub fn lookup(&self, model: &Model, s: &State) -> Option<(f64, Option<usize>)> {
        let at = self.position(model, s)?;
        let (cost, best) = match self.plan(at) {
            Some((p, cost)) => (cost, p.best[at]),
            None => (f64::from(self.table.costs[at]), self.table.best[at]),
        };
        Some((cost, (best != DONE).then_some(best as usize)))
    }

    /// Chance to finish an item in this state instead of giving it up. `None` if the state or its
    /// chance is unknown.
    pub fn finish(&self, model: &Model, s: &State) -> Option<f64> {
        let at = self.position(model, s)?;
        match self.plan(at) {
            Some((p, _)) => Some(1.0 - f64::from(p.y[at])),
            None => self.table.finish.get(at).map(|&f| f64::from(f)),
        }
    }

    /// The model this solution belongs to, with the same choices at the Well of Souls. `data` needs
    /// the prices of the solution, see `Header::data`.
    pub fn model(self: &Arc<Self>, data: &GameData) -> Result<Arc<Model>, String> {
        let p = &self.header.problem;
        let mut tuning = p.tuning(data.class(&p.class)?);
        if !self.header.key.contains(SIMILAR_RULE) {
            tuning.max_kinds = None;
        }
        tuning.split_by_side = self.header.key.contains(SIDE_RULE);
        if !self.header.key.contains(SETS_RULE) {
            (tuning.all_families, tuning.prefix_sets) = (p.detail == Detail::Fine, None);
        }
        let build = || p.build_model(data, &tuning);
        let mut model = build()?;
        if model.uses_pick_values() {
            let (solution, plain) = (self.clone(), build()?);
            model.set_pick_lookup(Arc::new(move |s| solution.lookup(&plain, s).map(|x| x.0)));
        }
        Ok(Arc::new(model))
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let err = |e: std::io::Error| format!("{}: {e}", path.display());
        let header = serde_json::to_vec(&*self.header).map_err(|e| e.to_string())?;
        let mut out = MAGIC.to_vec();
        out.extend((header.len() as u64).to_le_bytes());
        out.extend(header);
        let t = &*self.table;
        out.extend((t.width as u64).to_le_bytes());
        let mut z = DeflateEncoder::new(out, Compression::fast());
        let floats = |v: &[f32]| -> Vec<u8> { v.iter().flat_map(|c| c.to_le_bytes()).collect() };
        let actions = |v: &[u16]| -> Vec<u8> { v.iter().flat_map(|c| c.to_le_bytes()).collect() };
        z.write_all(&t.keys).map_err(err)?;
        z.write_all(&floats(&t.costs)).map_err(err)?;
        z.write_all(&actions(&t.best)).map_err(err)?;
        z.write_all(&floats(&t.finish)).map_err(err)?;
        for p in &t.plans {
            z.write_all(&floats(&p.x)).map_err(err)?;
            z.write_all(&floats(&p.y)).map_err(err)?;
            z.write_all(&actions(&p.best)).map_err(err)?;
        }
        let out = z.finish().map_err(err)?;
        // Write next to it first: an interrupted save must not leave half a file.
        let part = path.with_extension("part");
        std::fs::write(&part, out).map_err(err)?;
        std::fs::rename(&part, path).map_err(err)
    }

    pub fn load(path: &Path) -> Result<Solution, String> {
        let broken = || tr!("error.solution_file", file = path.display());
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let (header, at) = parse_header(&bytes).ok_or_else(broken)?;
        let width = u64::from_le_bytes(
            bytes
                .get(at..at + 8)
                .ok_or_else(broken)?
                .try_into()
                .unwrap(),
        ) as usize;
        let mut body = Vec::new();
        DeflateDecoder::new(&bytes[at + 8..])
            .read_to_end(&mut body)
            .map_err(|_| broken())?;
        let (n, plans) = (header.states, header.plans.len());
        let finish = if header.finish { 4 } else { 0 };
        if width > 1024
            || plans > 1024
            || body.len()
                != n.checked_mul(width + 6 + finish + 10 * plans)
                    .ok_or_else(broken)?
        {
            return Err(broken());
        }
        let mut rest = &body[..];
        let mut take = |bytes: usize| {
            let part;
            (part, rest) = rest.split_at(n * bytes);
            part
        };
        let floats = |b: &[u8]| -> Vec<f32> {
            let all = b.as_chunks::<4>().0.iter();
            all.map(|&c| f32::from_le_bytes(c)).collect()
        };
        let actions = |b: &[u8]| -> Vec<u16> {
            let all = b.as_chunks::<2>().0.iter();
            all.map(|&c| u16::from_le_bytes(c)).collect()
        };
        let table = Table {
            width,
            keys: take(width).to_vec(),
            costs: floats(take(4)),
            best: actions(take(2)),
            finish: floats(take(finish)),
            plans: (0..plans)
                .map(|_| PlanTable {
                    x: floats(take(4)),
                    y: floats(take(4)),
                    best: actions(take(2)),
                })
                .collect(),
        };
        Ok(Solution::with_table(header, table))
    }
}

/// The header and where the rest starts.
fn parse_header(bytes: &[u8]) -> Option<(Header, usize)> {
    let len = u64::from_le_bytes(bytes.strip_prefix(MAGIC)?.get(..8)?.try_into().ok()?) as usize;
    let end = len.checked_add(16)?;
    Some((serde_json::from_slice(bytes.get(16..end)?).ok()?, end))
}

fn load_header(path: &Path) -> Option<Header> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut start = [0; 16];
    f.read_exact(&mut start).ok()?;
    let len = u64::from_le_bytes(start[8..].try_into().ok()?);
    let mut json = Vec::new();
    f.take(len).read_to_end(&mut json).ok()?;
    (start.starts_with(MAGIC)).then(|| serde_json::from_slice(&json).ok())?
}

// ----- cache folder -----

pub struct Cache {
    pub dir: PathBuf,
}

pub struct Entry {
    pub path: PathBuf,
    pub header: Header,
    pub status: Status,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Current,
    /// Only the prices have changed since: still a good plan, but the costs differ.
    OtherPrices,
    /// The mod data or the solver have changed since.
    Outdated,
}

impl Cache {
    pub fn path(&self, problem: &Problem, data: &GameData) -> Result<PathBuf, String> {
        Ok(self.dir.join(format!(
            "{}.{EXTENSION}",
            problem.file_stem(&problem.key(data)?)
        )))
    }

    /// The solution of exactly this problem, if it was solved with the same data and prices and
    /// isn't an old one with less in it. Solving again replaces that, and keeps the craft progress.
    pub fn find(&self, problem: &Problem, data: &GameData) -> Option<PathBuf> {
        let path = self.path(problem, data).ok()?;
        let header = load_header(&path)?;
        (header.finish && header.key == problem.key(data).ok()?).then_some(path)
    }

    pub fn store(&self, s: &Solution, data: &GameData) -> Result<PathBuf, String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| format!("{}: {e}", self.dir.display()))?;
        let path = self.path(&s.header.problem, data)?;
        s.save(&path)?;
        Ok(path)
    }

    fn target_path(&self, problem: &Problem) -> Result<PathBuf, String> {
        let text = serde_json::to_string(&problem.normalized()).map_err(|e| e.to_string())?;
        let name = format!("{}.{TARGET}", problem.file_stem(&text));
        Ok(self.dir.join(name))
    }

    /// Keep a problem before it is solved, so that it isn't lost if that doesn't work out.
    pub fn save_target(&self, problem: &Problem) -> Result<PathBuf, String> {
        let path = self.target_path(problem)?;
        let err = |e: std::io::Error| format!("{}: {e}", path.display());
        std::fs::create_dir_all(&self.dir).map_err(err)?;
        let text = serde_json::to_string_pretty(problem).map_err(|e| e.to_string())?;
        std::fs::write(&path, text).map_err(err)?;
        Ok(path)
    }

    /// After it was solved.
    pub fn remove_target(&self, problem: &Problem) {
        if let Ok(path) = self.target_path(problem) {
            let _ = std::fs::remove_file(path);
        }
    }

    /// The problems saved by `save_target`, newest first.
    pub fn targets(&self) -> Vec<(PathBuf, Problem)> {
        let files = std::fs::read_dir(&self.dir).into_iter().flatten().flatten();
        let mut out: Vec<_> = files
            .filter_map(|f| {
                let path = f.path();
                if path.extension()? != TARGET {
                    return None;
                }
                let problem = serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
                Some((f.metadata().ok()?.modified().ok()?, (path, problem)))
            })
            .collect();
        out.sort_by_key(|x| std::cmp::Reverse(x.0));
        out.into_iter().map(|x| x.1).collect()
    }

    /// All solutions, newest first.
    pub fn list(&self, data: &GameData) -> Vec<Entry> {
        let Ok(files) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut out: Vec<(std::time::SystemTime, Entry)> = files
            .filter_map(|f| {
                let f = f.ok()?;
                let path = f.path();
                if path.extension()? != EXTENSION {
                    return None;
                }
                let header = load_header(&path)?;
                // An older solution that tells more mods apart is as good.
                let same = |d: &GameData| {
                    let plain = |k: &str| {
                        let rules = [SIMILAR_RULE, SIDE_RULE, SETS_RULE];
                        rules.iter().fold(k.to_string(), |k, r| k.replace(r, ""))
                    };
                    let key = header.problem.key(d);
                    key.is_ok_and(|k| k == header.key || plain(&k) == plain(&header.key))
                };
                let status = if same(data) {
                    Status::Current
                } else if same(&header.data(data)) {
                    Status::OtherPrices
                } else {
                    Status::Outdated
                };
                Some((
                    f.metadata().ok()?.modified().ok()?,
                    Entry {
                        path,
                        header,
                        status,
                    },
                ))
            })
            .collect();
        out.sort_by_key(|x| std::cmp::Reverse(x.0));
        out.into_iter().map(|x| x.1).collect()
    }
}

// ----- overview -----

/// Number of wanted mods on the item; extra ones of a line don't count.
pub fn done_count(m: &Model, s: &State) -> usize {
    m.requirements
        .iter()
        .map(|r| m.good_count(s, r).min(r.count))
        .sum()
}

/// `None` if the plan already uses Locks, or if none would ever help.
fn lock_value(solved: &Solved, data: &GameData) -> Result<Option<LockValue>, String> {
    let (m, mdp) = (&solved.model, &solved.mdp);
    let used = |p: &Policy| mdp.locks.keys().any(|&(s, choice)| p[s] == choice);
    if used(&solved.policy) {
        return Ok(None);
    }
    let actions: Vec<_> = solved.recipes.iter().map(|r| r.action.clone()).collect();
    let f = Foresight::new(&actions, data.prices.get(CLEAR_FORESIGHT)?);
    let limit = mdp.lock_limit(&solved.policy, &solved.values, &f, m);
    let (Some((limit, s, main)), Ok(price)) = (limit, data.prices.get(LOCK)) else {
        return Ok(None);
    };
    Ok(Some(LockValue {
        price,
        limit,
        item: describe(m, &mdp.states[s]),
        action: actions[main].name.clone(),
    }))
}

/// Simulated crafts from the first base to the finished item, with the price of all bases.
struct Runs {
    /// Sorted.
    costs: Vec<f64>,
    /// Uses of each action per finished item.
    uses: Vec<f64>,
    /// Average price of a base.
    base_price: f64,
    /// Everything done in a state, by the action.
    done: Vec<Done>,
}

struct Done {
    state: usize,
    choice: usize,
    /// Per finished item.
    visits: f64,
    spent: f64,
    /// Sum of the expected cost to finish.
    remaining: f64,
}

fn simulate(solved: &Solved) -> Runs {
    let (mdp, base) = (&solved.mdp, solved.problem.base_price);
    let (max_runs, max_steps, seed) = (20_000, 200_000_000, 777);
    // Average cost of what to do in a state (a Lock with what follows it).
    let cost = |s: usize, choice: usize| {
        let c = &mdp.choices[s][choice];
        match mdp.locks.get(&(s, choice)) {
            Some(_) => c.cost,
            None => solved.recipes[c.action].price(),
        }
    };
    let Some(plans) = &solved.plans else {
        let sim = mdp.simulate(&solved.policy, max_runs, max_steps, seed);
        let seen = (0..mdp.states.len()).filter(|&s| sim.visits[s] > 0.0 && !mdp.terminal[s]);
        return Runs {
            base_price: base,
            done: seen
                .map(|s| {
                    let (choice, visits) = (solved.policy[s], sim.visits[s]);
                    Done {
                        state: s,
                        choice,
                        visits,
                        spent: visits * cost(s, choice),
                        remaining: visits * solved.values[s],
                    }
                })
                .collect(),
            costs: sim.costs.iter().map(|c| c + base).collect(),
            uses: sim.action_uses,
        };
    };
    let chain = &plans.chain;
    // How much more than the first base the next one costs, and the cost of a new start.
    let (runs, visits) = mdp.simulate_returns(
        |returns| &plans.best[chain.plan(returns + 1)].policy,
        |returns| {
            let bases = returns + 1;
            let more = chain.next_price(bases) - base;
            (chain.plan(bases), [more, chain.back(bases)])
        },
        max_runs,
        max_steps,
        seed,
    );
    let most = runs.iter().map(|r| r.1).max().unwrap_or(0);
    let mut paid = vec![base]; // for the first n + 1 bases
    for n in 1..=most {
        paid.push(paid[n - 1] + chain.next_price(n));
    }
    let mut costs: Vec<f64> = (runs.iter())
        .map(|&(cost, n)| cost - n as f64 * base + paid[n])
        .collect();
    costs.sort_by(f64::total_cmp);
    let mut uses = vec![0.0; mdp.action_names.len()];
    let mut done = Vec::new();
    let mut visits: Vec<_> = visits.into_iter().collect();
    visits.sort_unstable_by_key(|v| v.0);
    for ((plan, state), [visits, more, back]) in visits {
        let b = &plans.best[plan];
        let choice = b.policy[state];
        let action = mdp.choices[state][choice].action;
        match mdp.locks.get(&(state, choice)) {
            Some(l) => (l.uses.iter()).for_each(|(a, n)| uses[*a] += visits * n),
            None => uses[action] += visits,
        }
        let restart = matches!(solved.recipes[action].action.op, Op::Restart);
        done.push(Done {
            state,
            choice,
            visits,
            spent: visits * cost(state, choice) + if restart { more } else { 0.0 },
            remaining: visits * b.cycle.x[state] + b.cycle.y[state] * back,
        });
    }
    let all_paid: f64 = runs.iter().map(|r| paid[r.1]).sum();
    let all_bases: usize = runs.iter().map(|r| r.1 + 1).sum();
    Runs {
        base_price: all_paid / all_bases as f64,
        costs,
        uses,
        done,
    }
}

fn overview(solved: &Solved) -> Overview {
    let Solved {
        model,
        recipes,
        mdp,
        policy,
        values,
        ..
    } = solved;
    let sim = simulate(solved);
    // For a base that is never Normal, that state means that the next one isn't bought yet.
    let start = start_rarity(recipes.iter().map(|r| r.action.name.as_str()));
    let describe = |m: &Model, s: &State| {
        if start != Rarity::Normal && s.rarity == Rarity::Normal {
            tr!("state.no_item").to_string()
        } else {
            describe(m, s)
        }
    };
    let recipe = |s: usize, choice: usize| &recipes[mdp.choices[s][choice].action].action;

    let mut shopping: BTreeMap<&str, (f64, f64)> = BTreeMap::new();
    for (r, uses) in recipes.iter().zip(&sim.uses).filter(|x| *x.1 > 0.0) {
        for i in &r.items {
            let e = shopping.entry(&i.item).or_insert((0.0, i.price));
            e.0 += uses * f64::from(i.count);
        }
    }
    // The first base, which the solver takes for granted.
    let base = solved.problem.base_price;
    let bases = shopping.entry(base_item(start)).or_default();
    *bases = (bases.0 + 1.0, sim.base_price);
    shopping.retain(|_, x| x.0 > 0.0);
    let mut shopping: Vec<Purchase> = shopping
        .into_iter()
        .map(|(i, (count, price))| Purchase {
            item: i.to_string(),
            count,
            price,
        })
        .collect();
    shopping.sort_by(|a, b| (b.count * b.price).total_cmp(&(a.count * a.price)));

    let total = model.requirements.iter().map(|r| r.count).sum::<usize>();
    let mut stages: Vec<Stage> = (0..total)
        .map(|done| Stage {
            done,
            spend: 0.0,
            discards: 0.0,
            situations: Vec::new(),
        })
        .collect();
    let mut groups: BTreeMap<(usize, String, String), [f64; 3]> = BTreeMap::new();
    let mut discards: BTreeMap<String, f64> = BTreeMap::new();
    for d in &sim.done {
        let (state, visits) = (&mdp.states[d.state], d.visits);
        let action = recipe(d.state, d.choice);
        // Complete but for a rune of Aldur counts as the last stage.
        let stage = &mut stages[done_count(model, state).min(total - 1)];
        stage.spend += d.spent;
        if matches!(action.op, Op::Restart) {
            stage.discards += visits;
            *discards.entry(describe_discard(model, state)).or_default() += visits;
        }
        let g = groups
            .entry((stage.done, describe(model, state), action.name.clone()))
            .or_default();
        g[0] += visits;
        g[1] += d.remaining;
        g[2] += d.spent;
    }
    for ((done, item, action), [uses, value, spend]) in groups {
        stages[done].situations.push(Situation {
            item,
            action,
            uses,
            spend,
            remaining: value / uses,
        });
    }
    stages[0].spend += base;
    for s in &mut stages {
        s.situations.sort_by(|a, b| b.spend.total_cmp(&a.spend));
        s.situations.truncate(40);
    }
    let mut discards: Vec<(String, f64)> = discards.into_iter().collect();
    discards.sort_by(|a, b| b.1.total_cmp(&a.1));
    let total_discards = discards.iter().map(|d| d.1).sum();
    discards.truncate(12);

    // The last item of each of some runs. Whenever it comes back to an earlier situation, the
    // detour in between is dropped. The example is the run that shares most with the others.
    let paths: Vec<Vec<(usize, String)>> = mdp
        .finishes(policy, 500, 20_000_000, 4242)
        .into_iter()
        .map(|states| {
            let mut path: Vec<(usize, String)> = Vec::new();
            for s in states {
                let item = describe(model, &mdp.states[s]);
                if let Some(i) = path.iter().position(|e| e.1 == item) {
                    path.truncate(i);
                }
                path.push((s, item));
            }
            path
        })
        .collect();
    let mut seen: HashMap<&str, f64> = HashMap::new();
    for (_, item) in paths.iter().flatten() {
        *seen.entry(item).or_default() += 1.0;
    }
    let shared = |p: &[(usize, String)]| {
        p.iter().map(|e| seen[e.1.as_str()]).sum::<f64>() / p.len().max(1) as f64
    };
    // The way there says little if the finish is a rare one, so the last situation counts most.
    let score =
        |p: &[(usize, String)]| shared(p) + p.last().map_or(0.0, |e| 3.0 * seen[e.1.as_str()]);
    let path = paths
        .iter()
        .max_by(|a, b| score(a).total_cmp(&score(b)))
        .cloned()
        .unwrap_or_default();
    let example = (0..path.len())
        .map(|i| {
            let (s, item) = &path[i];
            let c = &mdp.choices[*s][policy[*s]];
            let on_path = |t: usize| match path.get(i + 1) {
                Some(next) => !mdp.terminal[t] && describe(model, &mdp.states[t]) == next.1,
                None => mdp.terminal[t],
            };
            let chance = (c.start..c.end)
                .filter(|&k| on_path(mdp.next_state[k] as usize))
                .map(|k| mdp.next_prob[k] as f64)
                .sum();
            Step {
                item: item.clone(),
                action: recipe(*s, policy[*s]).name.clone(),
                chance,
                remaining: values[*s],
            }
        })
        .collect();
    let part = |f: f64| sim.costs[((sim.costs.len() as f64 - 1.0) * f).round() as usize];
    Overview {
        expected: solved.cost() + base,
        runs: sim.costs.len(),
        p10: part(0.1),
        median: part(0.5),
        p90: part(0.9),
        p99: part(0.99),
        shopping,
        stages,
        discards,
        total_discards,
        example,
        lock: None,
    }
}

/// Short text for a state, e.g. "Rare: Life ✔, Fire Resistance (low tier) + 2 other suffixes".
pub fn describe(m: &Model, s: &State) -> String {
    let mut parts: Vec<String> = Vec::new();
    for (i, t) in m.targets.iter().enumerate().filter(|(i, _)| s.tgt[*i] != 0) {
        let lock = if m.target_locked(s, i) {
            tr!("state.fractured")
        } else {
            ""
        };
        parts.push(if s.tgt[i] == GOOD {
            format!("{}{lock}", t.label)
        } else {
            tr!("state.low_tier", mod = t.label, lock = lock)
        });
    }
    for (side, one, many) in [
        (
            crate::data::Side::Prefix,
            tr!("common.prefix"),
            tr!("common.prefixes"),
        ),
        (
            crate::data::Side::Suffix,
            tr!("common.suffix"),
            tr!("common.suffixes"),
        ),
    ] {
        let wanted = (0..m.targets.len())
            .filter(|&i| s.tgt[i] != 0 && m.target_side(i) == side)
            .count();
        let raises = |c: usize| m.pool.groups[m.classes[c].groups[0]].max_quality;
        let quality = (0..m.classes.len())
            .find(|&c| m.classes[c].side == side && s.junk[c] > 0 && raises(c) > 0);
        if let Some(c) = quality {
            parts.push(tr!("state.quality", percent = raises(c)));
        }
        let locked: usize = (0..m.classes.len())
            .filter(|&c| m.classes[c].side == side && raises(c) == 0)
            .map(|c| m.class_locked(s, c) as usize)
            .sum();
        let mark = usize::from(m.abyss(s) == crate::model::Abyss::Mark(side));
        let forgemarks = s.marks_on(side);
        let taken = wanted + locked + mark + forgemarks + usize::from(quality.is_some());
        let other = m.count(s, side) - taken;
        for (n, kind) in [
            (other, tr!("state.other")),
            (locked, tr!("state.useless_fractured")),
            (forgemarks, tr!("state.forgemarked")),
        ] {
            if n > 0 {
                parts.push(format!("{n} {kind} {}", if n == 1 { one } else { many }));
            }
        }
        if mark > 0 {
            parts.push(tr!("state.mark", side = one));
        }
    }
    if m.abyss(s).is_desecrated() {
        parts.push(tr!("state.desecrated").into());
    }
    if s.crafted == crate::model::TWO_CRAFTED {
        parts.push(tr!("state.rune").into());
    }
    for (rune, text) in [
        (crate::model::POOL_RUNE, tr!("state.rune_special")),
        (crate::model::SUFFIX_RUNE, tr!("state.rune_suffix")),
    ] {
        if s.runes & rune != 0 {
            parts.push(text.into());
        }
    }
    let mods = if parts.is_empty() {
        tr!("state.no_mods").into()
    } else {
        parts.join(", ")
    };
    format!("{:?}: {mods}", s.rarity)
}

/// Coarser text for discarded items: only the wanted mods and what is fractured.
fn describe_discard(m: &Model, s: &State) -> String {
    let good: Vec<&str> = (0..m.targets.len())
        .filter(|&i| s.tgt[i] == GOOD)
        .map(|i| m.targets[i].label.as_str())
        .collect();
    let good = if good.is_empty() {
        tr!("state.nothing_useful").to_string()
    } else {
        good.join(", ")
    };
    let dead = if m.is_dead(s) {
        tr!("state.spoiled")
    } else if m.fractured(s) != Fractured::None || !s.locked.is_empty() {
        tr!("state.with_fractured")
    } else {
        ""
    };
    tr!(
        "state.with",
        rarity = format!("{:?}", s.rarity),
        good = good,
        dead = dead
    )
}
