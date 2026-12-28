//! Solving a problem.

use super::first_policy::initial_policy;
use super::{Detail, GameData, Problem, Recipe, Tuning};
use crate::lock::LockRule;
use crate::model::{Action, Model, Op, State};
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
            refresh_picks(&mut model, &mut mdp, &actions, &values)?;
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
            refresh_picks(&mut model, &mut mdp, &actions, &values)?;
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

/// Let reveals pick the option with the lowest remaining cost.
fn refresh_picks(
    model: &mut Model,
    mdp: &mut Mdp,
    actions: &[Action],
    values: &[f64],
) -> Result<(), String> {
    let values = values.iter().copied();
    model.set_pick_values(mdp.states.iter().cloned().zip(values).collect());
    mdp.refresh(model, actions, |a| matches!(a.op, Op::Desecrate { .. }))
}
