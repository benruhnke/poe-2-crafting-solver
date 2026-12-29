//! Base prices that rise with every base bought.

use poe_calc::craft::{Bench, Item};
use poe_calc::moddata::repo_db;
use poe_calc::prices::PriceSet;
use poe_calc::problem::*;
use poe_calc::rising::{Need, Rising};
use poe_calc::solution::Solution;
use poe_calc::solve::{Back, Best, Control};
use std::sync::Arc;

fn data() -> GameData {
    GameData::load(&repo_db(), &PriceSet::built_in()).unwrap()
}

/// A Sapphire with 1 + 1 wanted mods.
fn problem(rising: Option<Rising>) -> Problem {
    let line = |family: &str| Line {
        count: 1,
        mods: vec![Wanted {
            group: family.into(),
            min_level: 1,
        }],
    };
    Problem {
        class: "sapphire".into(),
        ilvl: 82,
        base: None,
        base_price: 1.0,
        rising,
        open: [0; 2],
        lines: ["CriticalStrikeMultiplier", "EnergyShieldPercent"]
            .map(line)
            .to_vec(),
        methods: Methods {
            desecration: true,
            ..Methods::default()
        },
        detail: Detail::Fast,
    }
}

fn solved(rising: Option<Rising>) -> Solved {
    solve(&data(), &problem(rising), Arc::new(Control::default())).unwrap()
}

fn rising(market: u32, later: f64) -> Option<Rising> {
    Some(Rising { market, later })
}

fn close(a: f64, b: f64, tolerance: f64) {
    assert!((a / b - 1.0).abs() < tolerance, "{a} and {b}");
}

/// The example from the discussion with the player: 1 Ex for the first, 20 Ex for the 50th.
#[test]
fn prices() {
    let r = rising(200, 20.0).unwrap();
    let p = r.prices(1.0);
    assert_eq!(p.len(), 200);
    close(p[0], 1.0, 1e-12);
    close(p[9], 1.73, 0.01);
    close(p[24], 4.34, 0.01);
    close(p[49], 20.0, 1e-12);
    let step = p[49] - p[48];
    close(p[50] - p[49], step, 1e-9);
    close(p[199], 20.0 + 150.0 * step, 1e-9);
    // Fewer than 50: the second price is that of the last one.
    let p = rising(12, 3.0).unwrap().prices(1.0);
    assert_eq!(p.len(), 12);
    close(p[11], 3.0, 1e-12);

    assert!(rising(1, 3.0).unwrap().check(1.0).is_err());
    assert!(rising(10, 0.5).unwrap().check(1.0).is_err());
    assert!(rising(10, 3.0).unwrap().check(0.0).is_err());
}

/// A price that doesn't rise is a fixed price, and leaves saved solutions valid.
#[test]
fn flat() {
    let (fixed, flat) = (solved(None), solved(rising(30, 1.0)));
    close(flat.cost(), fixed.cost(), 1e-6);
    let text = serde_json::to_string(&fixed.problem).unwrap();
    assert!(!text.contains("rising"));
    let d = data();
    let [a, b] = [fixed, flat].map(|s| Solution::new(&s, &d, 0.0).unwrap().header);
    assert!(a.key != b.key);
    let (a, b) = (a.need(), b.need());
    close(a.average, b.average, 0.03);
    assert!(a.enough.abs_diff(b.enough) as f64 <= 1.0 + 0.03 * b.enough as f64);
}

/// Few plans are as good as the best plan for every single base.
#[test]
fn against_every_base() {
    for (market, later) in [(40, 30.0), (150, 60.0), (3, 500.0)] {
        let s = solved(rising(market, later));
        let plans = s.plans.as_ref().unwrap();
        let prices = &plans.chain.prices;
        let last = prices[prices.len() - 1];
        // Backwards from the last base.
        let policy = plans.best[plans.best.len() - 1].policy.clone();
        let mut best = (s.mdp.optimize_from(policy, None, Back::Same(last - 1.0))).unwrap();
        for k in (1..prices.len()).rev() {
            let back = prices[k] - 1.0 + best.values[s.mdp.start];
            best = s
                .mdp
                .optimize_from(best.policy, None, Back::Cost(back))
                .unwrap();
        }
        let exact = best.values[s.mdp.start];
        println!(
            "{market} bases up to {later} Ex: {:.3} Ex with {} plans, {exact:.3} with {market}, {:?}",
            s.cost(),
            plans.best.len(),
            plans.chain.need(),
        );
        assert!(s.cost() >= exact * (1.0 - 1e-6));
        assert!(s.cost() <= exact * 1.001);
        // Better than the plan for a fixed price of the first or the last base.
        for l in &plans.lines {
            let one = poe_calc::rising::Chain::new(prices, &[*l]);
            assert!(s.cost() <= one.start[1] * (1.0 + 1e-9));
        }
    }
}

/// The simulated crafts agree with the costs and the number of bases.
#[test]
fn simulation() {
    let d = data();
    simulate(&d, &problem(rising(60, 25.0)));
    // Each plan has its own uses of Hinekora's Lock.
    let mut p = problem(rising(60, 25.0));
    p.methods.lock = true;
    let mut prices = d.prices.clone();
    prices.set(LOCK, 5.0);
    let s = simulate(&d.with_prices(prices, String::new()), &p);
    let plans = &s.plans.as_ref().unwrap().best;
    let locks = |b: &Best| s.mdp.locks.keys().filter(|k| b.policy[k.0] == k.1).count();
    let used: Vec<usize> = plans.iter().map(locks).collect();
    println!("States with a Lock: {used:?}");
    assert!(used.iter().any(|&n| n > 0));
}

fn simulate(d: &GameData, p: &Problem) -> Solved {
    let s = solve(d, p, Arc::new(Control::default())).unwrap();
    let solution = Solution::new(&s, d, 0.0).unwrap();
    let (h, o) = (&solution.header, &solution.header.overview);
    let (runs, _) = s.mdp.simulate_returns(
        |n| {
            let p = s.plans.as_ref().unwrap();
            &p.best[p.chain.plan(n + 1)].policy
        },
        |_| (0, [0.0; 2]),
        200_000,
        u64::MAX,
        3,
    );
    let prices = &s.plans.as_ref().unwrap().chain.prices;
    let price = |k: usize| prices[k.min(prices.len() - 1)];
    let n = runs.len() as f64;
    let mean = runs
        .iter()
        .map(|r| r.0 + (1..=r.1).map(|k| price(k) - 1.0).sum::<f64>());
    close(mean.sum::<f64>() / n, s.cost(), 0.01);
    let need = h.need();
    let bases = runs.iter().map(|r| r.1 as f64 + 1.0).sum::<f64>() / n;
    close(bases, need.average, 0.01);
    let enough = runs.iter().filter(|r| r.1 < need.enough).count() as f64 / n;
    let one_less = runs.iter().filter(|r| r.1 + 1 < need.enough).count() as f64 / n;
    assert!(enough > 0.895 && one_less < 0.905, "{one_less} {enough}");
    let too_few = runs.iter().filter(|r| r.1 >= 60).count() as f64 / n;
    assert!((too_few - need.too_few.unwrap()).abs() < 0.005);

    // The tables of the overview add up to the same.
    close(o.stages.iter().map(|s| s.spend).sum(), o.expected, 0.03);
    close(
        o.shopping.iter().map(|p| p.count * p.price).sum(),
        o.expected,
        0.03,
    );
    close(o.total_discards + 1.0, need.average, 0.03);
    println!("{:.1} Ex, {need:?}", o.expected);
    s
}

#[test]
fn need_of_a_fixed_price() {
    let n = Need::constant(0.9);
    close(n.average, 10.0, 1e-9);
    assert_eq!(n.enough, 22); // 0.9^21 = 0.109, 0.9^22 = 0.098
    assert_eq!(Need::constant(0.0).enough, 1);
}

/// Craft along: the costs follow the number of bases bought, also after saving and loading.
#[test]
fn craft_along() {
    let d = data();
    let s = solved(rising(60, 25.0));
    let made = Solution::new(&s, &d, 0.0).unwrap();
    let path = std::env::temp_dir().join(format!("rising_{}.solution", std::process::id()));
    made.save(&path).unwrap();
    let solution = Arc::new(Solution::load(&path).unwrap());
    std::fs::remove_file(&path).unwrap();
    let p = &solution.header.problem;
    let model = solution.model(&d).unwrap();
    let chain = &s.plans.as_ref().unwrap().chain;
    let mut last = 0.0;
    for bases in [0, 1, 2, 10, 59, 60, 61, 500] {
        let b = Bench {
            class: Arc::new(d.class(&p.class).unwrap().clone()),
            model: model.clone(),
            recipes: Arc::new(p.recipes(&d).unwrap()),
            solution: Arc::new(solution.after_bases(bases)),
        };
        let (price, fresh) = (b.solution.next_base(), b.solution.from_new_base());
        close(price, chain.prices[bases.min(59)], 1e-6);
        close(fresh, price + chain.start[(bases + 1).min(60)], 1e-6);
        assert!(fresh > last || bases >= 60);
        last = fresh;
        let cost = b.advise(&Item::base()).cost;
        close(cost, chain.start[bases.min(60)], 1e-5);
        // Following the best plan costs what the solution says; no other action is cheaper.
        for (state, _) in s.mdp.states.iter().zip(&s.mdp.terminal).filter(|x| !x.1) {
            let Some((cost, Some(action))) = b.solution.lookup(&model, state) else {
                panic!("unknown state");
            };
            let restart = b.is_restart(action);
            assert!(cost <= fresh * (1.0 + 1e-6));
            if restart {
                close(cost, fresh, 1e-3);
            }
        }
    }
    close(
        solution.header.overview.expected,
        solution.after_bases(0).from_new_base(),
        1e-9,
    );
}
