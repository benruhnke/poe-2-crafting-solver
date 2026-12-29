//! Numbers and texts about a solved problem.

use crate::lock::Foresight;
use crate::model::{Action, Fractured, GOOD, Model, Op, Rarity, State};
use crate::problem::{CLEAR_FORESIGHT, GameData, LOCK, Solved, base_item, start_rarity};
use crate::solve::Policy;
use crate::tr;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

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

/// Number of wanted mods on the item; extra ones of a line don't count.
pub fn done_count(m: &Model, s: &State) -> usize {
    m.requirements
        .iter()
        .map(|r| m.good_count(s, r).min(r.count))
        .sum()
}

/// `None` if the plan already uses Locks, or if none would ever help.
pub(super) fn lock_value(solved: &Solved, data: &GameData) -> Result<Option<LockValue>, String> {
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

pub(super) fn overview(solved: &Solved) -> Overview {
    let sim = simulate(solved);
    let base = solved.problem.base_price;
    let (mut stages, mut discards) = what_happens(solved, &sim);
    stages[0].spend += base;
    discards.sort_by(|a, b| b.1.total_cmp(&a.1));
    let total_discards = discards.iter().map(|d| d.1).sum();
    discards.truncate(12);
    let part = |f: f64| sim.costs[((sim.costs.len() as f64 - 1.0) * f).round() as usize];
    Overview {
        expected: solved.cost() + base,
        runs: sim.costs.len(),
        p10: part(0.1),
        median: part(0.5),
        p90: part(0.9),
        p99: part(0.99),
        shopping: shopping(solved, &sim),
        stages,
        discards,
        total_discards,
        example: example(solved),
        lock: None,
    }
}

/// Rarity of a new base.
fn first_rarity(solved: &Solved) -> Rarity {
    start_rarity(solved.recipes.iter().map(|r| r.action.name.as_str()))
}

/// `describe` for a state of the plan. For a base that is never Normal, that state means that the
/// next one isn't bought yet.
fn describe_state(solved: &Solved, start: Rarity, state: usize) -> String {
    let s = &solved.mdp.states[state];
    if start != Rarity::Normal && s.rarity == Rarity::Normal {
        tr!("state.no_item").to_string()
    } else {
        describe(&solved.model, s)
    }
}

fn action(solved: &Solved, state: usize, choice: usize) -> &Action {
    &solved.recipes[solved.mdp.choices[state][choice].action].action
}

/// What one finished item takes, most expensive first.
fn shopping(solved: &Solved, sim: &Runs) -> Vec<Purchase> {
    let mut items: BTreeMap<&str, (f64, f64)> = BTreeMap::new();
    for (r, uses) in solved.recipes.iter().zip(&sim.uses).filter(|x| *x.1 > 0.0) {
        for i in &r.items {
            let e = items.entry(&i.item).or_insert((0.0, i.price));
            e.0 += uses * f64::from(i.count);
        }
    }
    // The first base, which the solver takes for granted.
    let bases = items.entry(base_item(first_rarity(solved))).or_default();
    *bases = (bases.0 + 1.0, sim.base_price);
    items.retain(|_, x| x.0 > 0.0);
    let mut out: Vec<Purchase> = items
        .into_iter()
        .map(|(i, (count, price))| Purchase {
            item: i.to_string(),
            count,
            price,
        })
        .collect();
    out.sort_by(|a, b| (b.count * b.price).total_cmp(&(a.count * a.price)));
    out
}

/// The stages, and the discarded items with their number.
fn what_happens(solved: &Solved, sim: &Runs) -> (Vec<Stage>, Vec<(String, f64)>) {
    let model = &solved.model;
    let start = first_rarity(solved);
    let total = model.requirements.iter().map(|r| r.count).sum::<usize>();
    // With slots that must stay open, an item can have all wanted mods and still be unfinished.
    let last = if model.open == [0; 2] {
        total - 1
    } else {
        total
    };
    let mut stages: Vec<Stage> = (0..=last)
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
        let (state, visits) = (&solved.mdp.states[d.state], d.visits);
        let action = action(solved, d.state, d.choice);
        // Complete but for a rune of Aldur counts as the last stage.
        let stage = &mut stages[done_count(model, state).min(last)];
        stage.spend += d.spent;
        if matches!(action.op, Op::Restart) {
            stage.discards += visits;
            *discards.entry(describe_discard(model, state)).or_default() += visits;
        }
        let g = groups
            .entry((
                stage.done,
                describe_state(solved, start, d.state),
                action.name.clone(),
            ))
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
    if stages.len() > total && stages[total].situations.is_empty() {
        stages.pop();
    }
    for s in &mut stages {
        s.situations.sort_by(|a, b| b.spend.total_cmp(&a.spend));
        s.situations.truncate(40);
    }
    (stages, discards.into_iter().collect())
}

/// The last item of each of some runs. Whenever it comes back to an earlier situation, the detour in
/// between is dropped. The example is the run that shares most with the others.
fn example(solved: &Solved) -> Vec<Step> {
    let Solved {
        mdp,
        policy,
        values,
        ..
    } = solved;
    let start = first_rarity(solved);
    let paths: Vec<Vec<(usize, String)>> = mdp
        .finishes(policy, 500, 20_000_000, 4242)
        .into_iter()
        .map(|states| {
            let mut path: Vec<(usize, String)> = Vec::new();
            for s in states {
                let item = describe_state(solved, start, s);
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
    (0..path.len())
        .map(|i| {
            let (s, item) = &path[i];
            let c = &mdp.choices[*s][policy[*s]];
            let on_path = |t: usize| match path.get(i + 1) {
                Some(next) => !mdp.terminal[t] && describe_state(solved, start, t) == next.1,
                None => mdp.terminal[t],
            };
            let chance = (c.start..c.end)
                .filter(|&k| on_path(mdp.next_state[k] as usize))
                .map(|k| mdp.next_prob[k] as f64)
                .sum();
            Step {
                item: item.clone(),
                action: action(solved, *s, policy[*s]).name.clone(),
                chance,
                remaining: values[*s],
            }
        })
        .collect()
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
        let raises = |c: usize| m.pool.groups[m.classes[c].units[0][0]].max_quality;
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
