//! Solved problems as compact files: the cache of the GUI.
//!
//! A `Solution` keeps the best action and the expected remaining cost of *every* item state, not
//! only of those the best plan visits, so that a crafter can leave the plan and still get advice.
//! Transitions are not stored: `Model::apply` recomputes them for one item at a time.

mod cache;
mod file;
mod overview;

pub use cache::{Cache, Entry, Status};
pub use overview::{LockValue, Overview, Purchase, Situation, Stage, Step, describe, done_count};

use crate::data::Prices;
use crate::model::{Model, State};
use crate::prices::PriceSet;
use crate::problem::{Detail, GameData, Problem, SETS_RULE, SIDE_RULE, SIMILAR_RULE, Solved};
use crate::rising::{Chain, Need, StartLine};
use crate::solve::Policy;
use overview::{lock_value, overview};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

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
}
