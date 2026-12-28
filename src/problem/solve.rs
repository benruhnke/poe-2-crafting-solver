//! Solving a problem.

use super::{Detail, GameData, Problem, Recipe, Tuning};
use crate::data::{Side, Source};
use crate::lock::LockRule;
use crate::model::{Action, Marks, Model, Op, POOL_RUNE, Rarity, SUFFIX_RUNE, State};
use crate::rising::{Plans, Rising};
use crate::solve::{Back, Control, Cycle, Mdp, Policy, Progress};
use crate::tr;
use std::sync::Arc;

pub struct Solved {
    pub problem: Problem,
    pub model: Model,
    pub recipes: Vec<Recipe>,
    pub mdp: Mdp,
    pub policy: Policy,
    /// Expected remaining cost per state.
    pub values: Vec<f64>,
    /// Chance to finish the item without a Restart, per state.
    pub finish: Vec<f64>,
    /// Expected cost after each round of reveal picks.
    pub rounds: Vec<f64>,
    /// With a rising base price: what to do after how many bases. `policy` and `values` are those
    /// for the first base then.
    pub plans: Option<Plans>,
}

impl Solved {
    pub fn cost(&self) -> f64 {
        self.values[self.mdp.start]
    }

    /// What giving up the item and starting over costs at most.
    fn give_up(&self) -> f64 {
        let last = |p: &Plans| p.best.iter().map(|b| b.back).fold(0.0, f64::max);
        self.problem.base_price + self.plans.as_ref().map_or(self.cost(), last)
    }
}

pub fn solve(data: &GameData, problem: &Problem, control: Arc<Control>) -> Result<Solved, String> {
    solve_with(
        data,
        problem,
        &problem.tuning(data.class(&problem.class)?),
        control,
    )
}

pub fn solve_with(
    data: &GameData,
    problem: &Problem,
    tuning: &Tuning,
    control: Arc<Control>,
) -> Result<Solved, String> {
    problem.check(data)?;
    // Giving up an item and making the next one never costs more than this, so an action with a
    // higher price is never worth it. The estimate is only a guess, but the result proves it.
    let mut most = f64::INFINITY;
    if tuning.skip_expensive {
        if let Some(cost) = estimate(data, problem, control.clone())? {
            most = MARGIN * cost;
        }
        control.update(|p| *p = Progress::default());
    }
    loop {
        let solved = solve_below(data, problem, tuning, most, control.clone())?;
        let give_up = solved.give_up();
        let missing = |r: &Recipe| r.action.cost > most && r.action.cost < give_up;
        if !solved.recipes.iter().any(missing) {
            return Ok(solved);
        }
        most = give_up;
    }
}

/// Room for the errors of a simpler model.
const MARGIN: f64 = 1.05;

/// About what giving up an item costs at most, from a quick solve without the methods that need many
/// states. `None` if they are needed.
fn estimate(
    data: &GameData,
    problem: &Problem,
    control: Arc<Control>,
) -> Result<Option<f64>, String> {
    let mut simple = problem.clone();
    simple.detail = Detail::Fast;
    let m = &mut simple.methods;
    (m.forgemarks, m.fracturing, m.catalysts, m.lock) = (false, false, false, false);
    let last = |r: &Rising| r.prices(problem.base_price).last().copied();
    if let Some(price) = problem.rising.as_ref().and_then(last) {
        (simple.base_price, simple.rising) = (price, None);
    }
    let tuning = Tuning {
        max_kinds: Some(100),
        refine_picks: false,
        ..simple.tuning(data.class(&problem.class)?)
    };
    let solved = solve_below(data, &simple, &tuning, f64::INFINITY, control.clone());
    control.check()?;
    Ok(solved.ok().map(|s| s.give_up()))
}

/// `solve_with`, without the actions that cost more than `most`.
fn solve_below(
    data: &GameData,
    problem: &Problem,
    tuning: &Tuning,
    most: f64,
    control: Arc<Control>,
) -> Result<Solved, String> {
    let problem = problem.normalized();
    let mut model = problem.build_model(data, tuning)?;
    let recipes = problem.recipes_with(data, tuning)?;
    let actions: Vec<Action> = recipes.iter().map(|r| r.action.clone()).collect();
    control.update(|p| p.phase = tr!("progress.states_phase").into());
    // For `Bench::fractured_starts`.
    let useful = |i: &usize| !model.is_helper(*i) && !model.is_before_aldur(*i);
    let bought = (0..model.targets.len()).filter(useful);
    let bought = bought.filter_map(|i| model.fractured_start(i, [0, 0]));
    let bought: Vec<State> = bought.flatten().map(|(s, _)| s).collect();
    let mut mdp = Mdp::build_from(&model, &actions, most, &bought, control.clone())?;
    control.update(|p| {
        (p.states, p.queued, p.transitions) = (mdp.states.len(), 0, mdp.n_transitions());
        p.phase = tr!("progress.plan_phase").into();
        p.round = 1;
    });
    let lock = LockRule::new(&actions);
    let optimize_from = |mdp: &mut Mdp,
                         model: &Model,
                         init: Policy,
                         guess: Option<Cycle>,
                         back: Back| match &lock {
        Some(rule) => mdp.optimize_with_lock(init, guess, rule, model, back),
        None => mdp.optimize_from(init, guess, back),
    };
    let optimize = |mdp: &mut Mdp, model: &Model, init: Policy, guess: Option<Cycle>| {
        let best = optimize_from(mdp, model, init, guess, Back::Same(0.0))?;
        Ok::<_, String>((best.policy, best.values, best.cycle))
    };
    let init = initial_policy(&model, &mdp, &actions)?;
    let (mut policy, mut values, mut cycle) = optimize(&mut mdp, &model, init, None)?;
    let mut rounds = vec![values[mdp.start]];
    // Let reveals pick the option with the lowest remaining cost and solve again, until the cost
    // stops changing (policy iteration over the picks).
    if problem.methods.desecration && tuning.refine_picks {
        loop {
            if rounds.len() > 8 {
                return Err("the reveal choices did not settle".into());
            }
            control.update(|p| {
                p.phase = tr!("progress.reveals_phase").into();
                p.round += 1;
            });
            model.set_pick_values(
                mdp.states
                    .iter()
                    .cloned()
                    .zip(values.iter().copied())
                    .collect(),
            );
            mdp.refresh(&model, &actions, |a| matches!(a.op, Op::Desecrate { .. }))?;
            (policy, values, cycle) = optimize(&mut mdp, &model, policy, Some(cycle))?;
            rounds.push(values[mdp.start]);
            let n = rounds.len();
            if (rounds[n - 2] - rounds[n - 1]).abs() < 1e-6 * rounds[n - 1] {
                break;
            }
        }
    }
    let mut finish = cycle.y.iter().map(|y| 1.0 - y).collect();
    let mut plans = None;
    if let Some(rising) = &problem.rising {
        let prices = rising.prices(problem.base_price);
        loop {
            let found = Plans::find(
                &prices,
                (policy.clone(), cycle.clone()),
                plans.take(),
                mdp.start,
                |(init, guess), back, n| {
                    control.update(|p| {
                        p.phase = tr!("progress.rising_phase", number = n);
                    });
                    optimize_from(&mut mdp, &model, init, Some(guess), back)
                },
            )?;
            (policy, values, finish) = found.first(&mdp);
            let last = rounds.last().copied().unwrap_or(f64::INFINITY);
            rounds.push(values[mdp.start]);
            plans = Some(found);
            // The choices at the Well of Souls depend on the costs, too.
            let settled = (last - values[mdp.start]).abs() < 1e-4 * last;
            if settled || !model.uses_pick_values() || rounds.len() > 12 {
                break;
            }
            model.set_pick_values(
                mdp.states
                    .iter()
                    .cloned()
                    .zip(values.iter().copied())
                    .collect(),
            );
            mdp.refresh(&model, &actions, |a| matches!(a.op, Op::Desecrate { .. }))?;
        }
    }
    Ok(Solved {
        problem,
        model,
        recipes,
        mdp,
        policy,
        values,
        finish,
        rounds,
        plans,
    })
}

/// A proper policy to start policy iteration from: exalt until full, then use what gives the
/// missing special mods, then restart.
fn initial_policy(model: &Model, mdp: &Mdp, actions: &[Action]) -> Result<Policy, String> {
    let source = |i: usize| {
        let t = &model.targets[i];
        match &model.pool.groups[t.group] {
            // Only an essence gives a tier that needs a higher item level.
            g if g.source == Source::Normal && !g.has_tier(t.min_level, model.ilvl) => {
                Source::Essence
            }
            g => g.source,
        }
    };
    let from_essence = |group: usize| match model.target_of_group(group) {
        Some(i) => source(i) == Source::Essence,
        None => model.pool.groups[group].source == Source::Essence,
    };
    let choose = |s: &State| -> Vec<&'static str> {
        // Special targets that are still useful.
        let missing = |wanted: fn(Source) -> bool| {
            model
                .requirements
                .iter()
                .filter(|r| model.good_count(s, r) < r.count)
                .flat_map(|r| &r.members)
                .any(|&i| s.tgt[i] == 0 && wanted(source(i)))
        };
        let slots = [Side::Prefix, Side::Suffix].map(|x| model.slots(s, x));
        let room: usize = slots.iter().sum();
        let rune = missing(|s| matches!(s, Source::Rune(_))) && s.runes & POOL_RUNE == 0;
        let mut needed = [0; 2];
        for r in &model.requirements {
            needed[model.target_side(r.members[0]) as usize] += r.count;
        }
        let max = model.options.max_affixes;
        let suffix = model.most_affixes(Side::Suffix) > max[1]
            && needed[1] > max[1]
            && s.runes & SUFFIX_RUNE == 0;
        // Potent Liquid Contempt makes room on a jewel.
        let contempt = s.rarity == Rarity::Rare && (0..2).any(|i| needed[i] > slots[i]);
        let essence = contempt || missing(|s| s == Source::Essence);
        let bone = missing(|s| matches!(s, Source::Desecration(_)));
        let blood = missing(|s| s == Source::Bloodforged);
        if model.is_dead(s) {
            return vec!["restart"];
        }
        if model.aldur_finishes(s) {
            return vec!["aldur"];
        }
        if rune {
            return vec!["pool rune"];
        }
        if suffix {
            return vec!["suffix rune"];
        }
        match s.rarity {
            // On some bases a Magic item has no room for mods.
            Rarity::Normal => vec!["transmute", "alchemy"],
            Rarity::Magic if essence => vec!["essence", "regal"],
            Rarity::Magic => vec!["regal"],
            Rarity::Rare if model.total_mods(s) < room => vec!["exalt", "restart"],
            Rarity::Rare if essence => vec![
                "perfect essence",
                "rune",
                if bone { "bone" } else { "restart" },
                "restart",
            ],
            Rarity::Rare if bone => vec!["bone", "restart"],
            // Last, because the others may remove a suffix that is still needed.
            Rarity::Rare if blood => vec!["bloodmark", "restart"],
            Rarity::Rare => vec!["restart"],
        }
    };
    let kind = |op: &Op| match *op {
        Op::Restart => "restart",
        Op::Reforge {
            prefix: Marks::NONE,
            suffix: Marks::NONE,
            ref bloodmark,
        } if !bloodmark.is_empty() => "bloodmark",
        Op::Transmute(f) if f.min_level == 0 => "transmute",
        Op::Alchemy => "alchemy",
        Op::Regal(f) if f.min_level == 0 => "regal",
        Op::Exalt {
            filter,
            side: None,
            count: 1,
        } if filter.min_level == 0 && filter.catalyst.is_none() => "exalt",
        Op::Essence { group, .. } if from_essence(group) => "essence",
        Op::PerfectEssence {
            group, side: None, ..
        } if from_essence(group) => "perfect essence",
        Op::CraftedRune => "rune",
        Op::PoolRune => "pool rune",
        Op::SuffixRune => "suffix rune",
        Op::AldurRune => "aldur",
        Op::Desecrate {
            min_level: 0,
            side: None,
            echoes: false,
            lich: None,
        } => "bone",
        _ => "",
    };
    let kinds: Vec<&str> = actions.iter().map(|a| kind(&a.op)).collect();
    let mut policy = vec![0; mdp.states.len()];
    for (si, s) in mdp
        .states
        .iter()
        .enumerate()
        .filter(|&(si, _)| !mdp.terminal[si])
    {
        // Among several essences, first the one whose line has the fewest alternatives: with room
        // for one crafted mod, another could block the only essence of a line for good.
        let alternatives = |a: usize| {
            let (Op::Essence { group, .. } | Op::PerfectEssence { group, .. }) = actions[a].op
            else {
                return 0;
            };
            let open = model
                .requirements
                .iter()
                .filter(|r| model.good_count(s, r) < r.count);
            open.filter(|r| r.members.iter().any(|&i| model.targets[i].group == group))
                .map(|r| r.members.len())
                .min()
                .unwrap_or(usize::MAX)
        };
        let find = |k: &str| {
            (0..mdp.choices[si].len())
                .filter(|&i| kinds[mdp.choices[si][i].action] == k)
                .min_by_key(|&i| alternatives(mdp.choices[si][i].action))
        };
        policy[si] = choose(s)
            .into_iter()
            .find_map(find)
            .ok_or_else(|| format!("no first action for state {s:?}"))?;
    }
    Ok(policy)
}
