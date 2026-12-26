//! Solved problems as compact files: the cache of the GUI.
//!
//! A `Solution` keeps the best action and the expected remaining cost of *every* item state, not
//! only of those the best plan visits, so that a crafter can leave the plan and still get advice.
//! Transitions are not stored: `Model::apply` recomputes them for one item at a time.

use crate::data::Prices;
use crate::lock::{Foresight, LockRule, LockUse};
use crate::model::{Fractured, GOOD, Model, Op, Rarity, State};
use crate::prices::PriceSet;
use crate::problem::{
    BASE_ITEM, CLEAR_FORESIGHT, GameData, LOCK, Problem, RARE_BASE_ITEM, Solved, start_rare,
};
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAGIC: &[u8; 8] = b"POECRFT1";
const EXTENSION: &str = "solution";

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
    /// Highest price at which it helps if only one currency counts per Lock (certain), and if the
    /// results of all currencies are independent (optimistic).
    pub limit_one: f64,
    pub limit_all: f64,
    /// The item where the first limit applies, and the currency to preview.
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
    pub actions: Vec<String>,
    pub overview: Overview,
}

pub struct Solution {
    pub header: Header,
    /// Bytes per packed state.
    width: usize,
    /// Packed states, sorted.
    keys: Vec<u8>,
    costs: Vec<f32>,
    /// Index into `Header::actions`; `DONE` for finished items.
    best: Vec<u16>,
}

pub const DONE: u16 = u16::MAX;

/// Fixed-width form of a state. The level fields are left out: they only repeat the junk counts
/// without level cuts, which the general setup never uses.
fn pack(model: &Model, s: &State, out: &mut Vec<u8>) {
    debug_assert!(model.options.level_cuts.is_empty());
    out.extend([s.rarity as u8, s.frac, s.abyss, s.crafted]);
    out.extend_from_slice(&s.tgt);
    out.extend_from_slice(&s.junk);
    let n = s.tgt.len() + s.junk.len();
    (0..n).for_each(|i| out.push(s.locked.get(i).copied().unwrap_or(0)));
}

impl Header {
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
        let best = |s: usize| {
            if mdp.terminal[s] {
                DONE
            } else {
                mdp.choices[s][solved.policy[s]].action as u16
            }
        };
        Ok(Solution {
            header: Header {
                key: solved.problem.key(data)?,
                problem: solved.problem.clone(),
                price_label: data.price_label.clone(),
                prices: Some(data.prices.clone()),
                divine: data.prices.get("Divine Orb")?,
                states: mdp.states.len(),
                solve_seconds,
                actions: mdp.action_names.clone(),
                overview: Overview {
                    lock: lock_value(solved, data)?,
                    ..overview(solved)
                },
            },
            width,
            keys: order.iter().flat_map(|&i| key(i).iter().copied()).collect(),
            costs: order.iter().map(|&i| solved.values[i] as f32).collect(),
            best: order.iter().map(|&i| best(i)).collect(),
        })
    }

    /// Expected remaining cost and best action of a state (`None` = finished).
    pub fn lookup(&self, model: &Model, s: &State) -> Option<(f64, Option<usize>)> {
        let mut key = Vec::with_capacity(self.width);
        pack(model, s, &mut key);
        if key.len() != self.width {
            return None;
        }
        let (mut lo, mut hi) = (0, self.costs.len());
        while lo < hi {
            let mid = (lo + hi) / 2;
            match self.keys[mid * self.width..(mid + 1) * self.width].cmp(&key) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => {
                    return Some((
                        f64::from(self.costs[mid]),
                        (self.best[mid] != DONE).then_some(self.best[mid] as usize),
                    ));
                }
            }
        }
        None
    }

    /// The model this solution belongs to, with the same choices at the Well of Souls. `data` needs
    /// the prices of the solution, see `Header::data`.
    pub fn model(self: &Arc<Self>, data: &GameData) -> Result<Arc<Model>, String> {
        let p = &self.header.problem;
        let tuning = p.tuning(data.class(&p.class)?);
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
        let header = serde_json::to_vec(&self.header).map_err(|e| e.to_string())?;
        let mut out = MAGIC.to_vec();
        out.extend((header.len() as u64).to_le_bytes());
        out.extend(header);
        out.extend((self.width as u64).to_le_bytes());
        let mut z = DeflateEncoder::new(out, Compression::fast());
        z.write_all(&self.keys).map_err(err)?;
        self.costs
            .iter()
            .try_for_each(|c| z.write_all(&c.to_le_bytes()))
            .map_err(err)?;
        self.best
            .iter()
            .try_for_each(|b| z.write_all(&b.to_le_bytes()))
            .map_err(err)?;
        let out = z.finish().map_err(err)?;
        // Write next to it first: an interrupted save must not leave half a file.
        let part = path.with_extension("part");
        std::fs::write(&part, out).map_err(err)?;
        std::fs::rename(&part, path).map_err(err)
    }

    pub fn load(path: &Path) -> Result<Solution, String> {
        let broken = || format!("{} is not a readable solution file", path.display());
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
        let n = header.states;
        if width > 1024 || body.len() != n.checked_mul(width + 6).ok_or_else(broken)? {
            return Err(broken());
        }
        let (keys, rest) = body.split_at(n * width);
        let (costs, best) = rest.split_at(n * 4);
        Ok(Solution {
            header,
            width,
            keys: keys.to_vec(),
            costs: costs
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&c| f32::from_le_bytes(c))
                .collect(),
            best: best
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&c| u16::from_le_bytes(c))
                .collect(),
        })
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

    /// The solution of exactly this problem, if it was solved with the same data and prices.
    pub fn find(&self, problem: &Problem, data: &GameData) -> Option<PathBuf> {
        let path = self.path(problem, data).ok()?;
        (load_header(&path)?.key == problem.key(data).ok()?).then_some(path)
    }

    pub fn store(&self, s: &Solution, data: &GameData) -> Result<PathBuf, String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| format!("{}: {e}", self.dir.display()))?;
        let path = self.path(&s.header.problem, data)?;
        s.save(&path)?;
        Ok(path)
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
                let same = |d: &GameData| header.problem.key(d).is_ok_and(|k| k == header.key);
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
    let used = |s: usize| mdp.lock_used(&solved.policy, s).is_some();
    if mdp.locks.keys().any(|&s| used(s)) {
        return Ok(None);
    }
    let actions: Vec<_> = solved.recipes.iter().map(|r| r.action.clone()).collect();
    let clear = data.prices.get(CLEAR_FORESIGHT)?;
    let limit = |mode| {
        let f = Foresight::new(&actions, mode, clear);
        let l = mdp.lock_limit(&solved.policy, &solved.values, &f, |s| m.can_lock(s));
        l.map(|(x, s, setup)| (x, s, f.setups[setup][0]))
    };
    let (Some(one), Some(all), Ok(price)) = (
        limit(LockUse::OneCurrency),
        limit(LockUse::AllCurrencies),
        data.prices.get(LOCK),
    ) else {
        return Ok(None);
    };
    Ok(Some(LockValue {
        price,
        limit_one: one.0,
        limit_all: all.0,
        item: describe(m, &mdp.states[one.1]),
        action: actions[one.2].name.clone(),
    }))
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
    let sim = mdp.simulate(policy, 20_000, 200_000_000, 777);
    // For a base that is only found as a Rare item, Normal means that the next one isn't bought yet.
    let rare_only = start_rare(recipes);
    let describe = |m: &Model, s: &State| {
        if rare_only && s.rarity == Rarity::Normal {
            "No item yet".to_string()
        } else {
            describe(m, s)
        }
    };
    let action = |s: usize| mdp.choices[s][policy[s]].action;
    let is_restart = |s: usize| matches!(recipes[action(s)].action.op, Op::Restart);
    let rule = LockRule::new(
        &recipes.iter().map(|r| r.action.clone()).collect::<Vec<_>>(),
        solved.problem.methods.lock,
    );
    // Name of what to do, and what it costs on average (a Lock with what follows it).
    let name = |s: usize| match (mdp.lock_used(policy, s), &rule) {
        (Some(l), Some(r)) => match r.foresight.setups[l.setup][..] {
            [a] => format!("{LOCK} for {}", recipes[a].action.name),
            _ => format!("{LOCK}, best of all currencies"),
        },
        _ => recipes[action(s)].action.name.clone(),
    };
    let spent = |s: usize| match mdp.lock_used(policy, s) {
        Some(_) => mdp.choices[s][policy[s]].cost,
        None => recipes[action(s)].price(),
    };

    let mut shopping: BTreeMap<&str, (f64, f64)> = BTreeMap::new();
    for (r, uses) in recipes.iter().zip(&sim.action_uses).filter(|x| *x.1 > 0.0) {
        for i in &r.items {
            let e = shopping.entry(&i.item).or_insert((0.0, i.price));
            e.0 += uses * f64::from(i.count);
        }
    }
    // The first base, which the solver takes for granted.
    let base = solved.problem.base_price;
    let base_item = if rare_only { RARE_BASE_ITEM } else { BASE_ITEM };
    shopping.entry(base_item).or_insert((0.0, base)).0 += 1.0;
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
    for s in (0..mdp.states.len()).filter(|&s| sim.visits[s] > 0.0 && !mdp.terminal[s]) {
        let (state, visits) = (&mdp.states[s], sim.visits[s]);
        let stage = &mut stages[done_count(model, state)];
        stage.spend += visits * spent(s);
        if is_restart(s) {
            stage.discards += visits;
            *discards.entry(describe_discard(model, state)).or_default() += visits;
        }
        let g = groups
            .entry((stage.done, describe(model, state), name(s)))
            .or_default();
        g[0] += visits;
        g[1] += visits * values[s];
        g[2] += visits * spent(s);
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
                action: name(*s),
                chance,
                remaining: values[*s],
            }
        })
        .collect();
    Overview {
        expected: solved.cost() + base,
        runs: sim.runs,
        p10: sim.p10 + base,
        median: sim.median + base,
        p90: sim.p90 + base,
        p99: sim.p99 + base,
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
            " (fractured)"
        } else {
            ""
        };
        parts.push(if s.tgt[i] == GOOD {
            format!("{}{lock}", t.label)
        } else {
            format!("low-tier {}{lock}", t.label)
        });
    }
    for (side, one, many) in [
        (crate::data::Side::Prefix, "prefix", "prefixes"),
        (crate::data::Side::Suffix, "suffix", "suffixes"),
    ] {
        let wanted = (0..m.targets.len())
            .filter(|&i| s.tgt[i] != 0 && m.target_side(i) == side)
            .count();
        let raises = |c: usize| m.pool.groups[m.classes[c].groups[0]].max_quality;
        let quality = (0..m.classes.len())
            .find(|&c| m.classes[c].side == side && s.junk[c] > 0 && raises(c) > 0);
        if let Some(c) = quality {
            parts.push(format!("+{}% maximum quality (fractured)", raises(c)));
        }
        let locked: usize = (0..m.classes.len())
            .filter(|&c| m.classes[c].side == side && raises(c) == 0)
            .map(|c| m.class_locked(s, c) as usize)
            .sum();
        let mark = usize::from(m.abyss(s) == crate::model::Abyss::Mark(side));
        let other = m.count(s, side) - wanted - locked - mark - usize::from(quality.is_some());
        for (n, kind) in [(other, "other"), (locked, "useless fractured")] {
            if n > 0 {
                parts.push(format!("{n} {kind} {}", if n == 1 { one } else { many }));
            }
        }
        if mark > 0 {
            parts.push(format!("Abyssal Mark ({one})"));
        }
    }
    if m.abyss(s).is_desecrated() {
        parts.push("1 mod is desecrated".into());
    }
    if s.crafted == crate::model::TWO_CRAFTED {
        parts.push("rune".into());
    }
    let mods = if parts.is_empty() {
        "no mods".into()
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
        "nothing useful".to_string()
    } else {
        good.join(", ")
    };
    let dead = if m.is_dead(s) {
        " (spoiled by a fractured mod)"
    } else if m.fractured(s) != Fractured::None || !s.locked.is_empty() {
        " (with a fractured mod)"
    } else {
        ""
    };
    format!("{:?} with {good}{dead}", s.rarity)
}
