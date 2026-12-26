//! Hinekora's Lock against value iteration that shares no code with the solver.

mod common;

use common::*;
use poe_calc::data::Side;
use poe_calc::lock::{Foresight, LockRule, LockUse, can_foresee};
use poe_calc::model::*;
use poe_calc::solve::{Mdp, Policy};

fn small_model() -> Model {
    let p = pool(&[
        ("prefix", "A", &[(1, 300), (50, 200)]),
        ("prefix", "B", &[(1, 200)]),
        ("prefix", "C", &[(1, 200)]),
        ("prefix", "D", &[(40, 400)]),
        ("suffix", "S", &[(1, 300), (45, 300)]),
        ("suffix", "U", &[(1, 500)]),
        ("suffix", "V", &[(1, 500)]),
        ("suffix", "W", &[(60, 200)]),
    ]);
    model(
        p,
        &[("A", 50), ("S", 45)],
        options([1, 1, 1], [1, 1, 1], &[]),
    )
}

/// Prices that make the crafts much more expensive than a Lock for `lock`.
fn actions(lock: Option<f64>) -> Vec<Action> {
    let a = |name: &str, op, cost| Action {
        name: name.into(),
        op,
        cost,
    };
    let mut list = vec![
        a("Restart", Op::Restart, 30.0),
        a("Transmute", Op::Transmute(min(0)), 0.5),
        a("Augment", Op::Augment(min(0)), 0.5),
        a("Regal", Op::Regal(min(0)), 1.0),
        a("Exalt", exalt(0, None, 1), 2.0),
        a("Exalt + Sinistral", exalt(0, PRE, 1), 5.0),
        a("Annul", annul(None), 8.0),
        a("Chaos", chaos(0, None, false), 4.0),
        a("Greater Chaos", chaos(35, None, false), 9.0),
        a("Fracture", Op::Fracture, 20.0),
        a("Bone", bone(0, None, false, None), 25.0),
    ];
    if let Some(price) = lock {
        list.push(a("Lock", Op::Lock, price));
        list.push(a("Clear", Op::ClearForesight, 3.0));
    }
    list
}

fn simple_policy(m: &Model, mdp: &Mdp) -> Policy {
    mdp.policy_from_rule(|s| match s.rarity {
        _ if m.is_dead(s) => "Restart",
        Rarity::Normal => "Transmute",
        Rarity::Magic => "Regal",
        Rarity::Rare if m.total_mods(s) < 6 => "Exalt",
        Rarity::Rare => "Restart",
    })
    .unwrap()
}

/// E[min(limit, X_1, X_2, ...)] for independent X_i, from P(all > x) between the possible values.
fn expected_minimum(xs: &[Vec<(f64, f64)>], limit: f64) -> f64 {
    let mut values: Vec<f64> = xs.iter().flatten().map(|x| x.0).collect();
    values.retain(|&x| x < limit);
    values.push(limit);
    values.sort_by(f64::total_cmp);
    let mut total = values[0];
    for w in values.windows(2) {
        let above: f64 = xs
            .iter()
            .map(|x| x.iter().filter(|o| o.0 > w[0]).map(|o| o.1).sum::<f64>())
            .product();
        total += above * (w[1] - w[0]);
    }
    total
}

/// Optimal values by value iteration from below.
fn value_iteration(m: &Model, mdp: &Mdp, acts: &[Action], mode: LockUse) -> Vec<f64> {
    let kernels: Vec<Vec<(usize, Vec<(usize, f64)>)>> = mdp
        .states
        .iter()
        .map(|s| {
            let of = |a: usize| {
                let d = m.apply(s, &acts[a].op)?;
                Some((a, d.iter().map(|(x, p)| (mdp.index[x], *p)).collect()))
            };
            (0..acts.len()).filter_map(of).collect()
        })
        .collect();
    let price = |name: &str| acts.iter().find(|a| a.name == name).map(|a| a.cost);
    let mut v = vec![0.0f64; mdp.states.len()];
    for _ in 0..200_000 {
        let mut change = 0.0f64;
        for s in 0..v.len() {
            if m.is_success(&mdp.states[s]) {
                continue;
            }
            let results = |a: usize, d: &[(usize, f64)]| -> Vec<(f64, f64)> {
                d.iter().map(|&(n, p)| (acts[a].cost + v[n], p)).collect()
            };
            let mean = |x: &[(f64, f64)]| x.iter().map(|o| o.0 * o.1).sum::<f64>();
            let mut new = f64::INFINITY;
            let mut seen = Vec::new();
            for (a, d) in &kernels[s] {
                let r = results(*a, d);
                new = new.min(mean(&r));
                if can_foresee(&acts[*a].op) {
                    seen.push(r);
                }
            }
            if let (Some(lock), Some(clear), true) =
                (price("Lock"), price("Clear"), m.can_lock(&mdp.states[s]))
            {
                let limit = clear + v[s];
                let best = match mode {
                    LockUse::Never => f64::INFINITY,
                    LockUse::OneCurrency => seen
                        .iter()
                        .map(|x| expected_minimum(std::slice::from_ref(x), limit))
                        .fold(f64::INFINITY, f64::min),
                    LockUse::AllCurrencies => expected_minimum(&seen, limit),
                };
                new = new.min(lock + best);
            }
            change = change.max((new - v[s]).abs() / new);
            v[s] = new;
        }
        if change < 1e-11 {
            return v;
        }
    }
    panic!("value iteration did not converge");
}

#[test]
fn optimal_costs_match_value_iteration() {
    let m = small_model();
    // Without a Lock, then at each price with one currency.
    let plain = actions(None);
    let mdp = Mdp::build(&m, &plain);
    let (_, v, _) = mdp.optimize(simple_policy(&m, &mdp)).unwrap();
    let mut before = v[mdp.start];
    for (price, mode) in [
        (2.0, LockUse::OneCurrency),
        (2.0, LockUse::AllCurrencies),
        (0.5, LockUse::OneCurrency),
        (0.5, LockUse::AllCurrencies),
    ] {
        let acts = actions(Some(price));
        let mut mdp = Mdp::build(&m, &acts);
        let init = simple_policy(&m, &mdp);
        let rule = LockRule::new(&acts, mode).unwrap();
        let (pol, v, _) = mdp
            .optimize_with_lock(init, &rule, |s| m.can_lock(s))
            .unwrap();
        let w = value_iteration(&m, &mdp, &acts, mode);
        for s in 0..v.len() {
            assert!(
                (v[s] - w[s]).abs() <= 1e-4 * w[s].max(1.0),
                "{mode:?} at {price}: {} instead of {} for {}",
                v[s],
                w[s],
                m.describe(&mdp.states[s])
            );
        }
        let used = (0..v.len())
            .filter(|&s| mdp.lock_used(&pol, s).is_some())
            .count();
        assert!(used > 0, "{mode:?} at {price}: no Lock used");
        assert!(
            v[mdp.start] < before,
            "{mode:?} at {price} should be cheaper"
        );
        if mode == LockUse::OneCurrency {
            before = v[mdp.start];
        }
        // The simulation draws the number of Locks itself.
        let sim = mdp.simulate(&pol, 200_000, u64::MAX, 5);
        assert!((sim.mean / v[mdp.start] - 1.0).abs() < 0.01);
        let spent: f64 = sim
            .action_uses
            .iter()
            .zip(&acts)
            .map(|(n, a)| n * a.cost)
            .sum();
        assert!((spent / v[mdp.start] - 1.0).abs() < 0.01);
    }
}

/// Just above the reported price limit a Lock changes nothing, just below it helps.
#[test]
fn the_price_limit_is_sharp() {
    let m = small_model();
    let plain = actions(None);
    let mdp = Mdp::build(&m, &plain);
    let (pol, v, _) = mdp.optimize(simple_policy(&m, &mdp)).unwrap();
    for mode in [LockUse::OneCurrency, LockUse::AllCurrencies] {
        let f = Foresight::new(&plain, mode, 3.0);
        let (limit, s, _) = mdp.lock_limit(&pol, &v, &f, |s| m.can_lock(s)).unwrap();
        assert!(limit > 0.0);
        let cost_at = |price: f64| {
            let acts = actions(Some(price));
            let mut mdp = Mdp::build(&m, &acts);
            let init = simple_policy(&m, &mdp);
            let rule = LockRule::new(&acts, mode).unwrap();
            let (_, v, _) = mdp
                .optimize_with_lock(init, &rule, |s| m.can_lock(s))
                .unwrap();
            (v[mdp.start], v[s])
        };
        assert!(cost_at(0.99 * limit).1 < v[s] * (1.0 - 1e-6));
        let above = cost_at(1.01 * limit);
        // States off the plan may gain from a more expensive Lock, and pull the plan there.
        assert!(above.0 <= v[mdp.start] * (1.0 + 1e-6));
        assert!(cost_at(100.0 * limit).0 > v[mdp.start] * (1.0 - 1e-6));
    }
}

#[test]
fn what_can_be_foreseen() {
    let acts = actions(Some(1.0));
    let one = Foresight::new(&acts, LockUse::OneCurrency, 1.0);
    let names: Vec<&str> = one
        .setups
        .iter()
        .map(|x| acts[x[0]].name.as_str())
        .collect();
    assert!(names.contains(&"Fracture") && names.contains(&"Exalt + Sinistral"));
    assert!(!names.contains(&"Bone") && !names.contains(&"Restart") && !names.contains(&"Lock"));
    let all = Foresight::new(&acts, LockUse::AllCurrencies, 1.0);
    assert_eq!(all.setups.len(), 1);
    assert_eq!(all.setups[0].len(), names.len());
    // Only items with a mod can lose the foresight again.
    let m = small_model();
    assert!(!m.can_lock(&m.start()));
    let magic = m.apply(&m.start(), &Op::Transmute(min(0))).unwrap();
    assert!(magic.iter().all(|(s, _)| m.can_lock(s)));
    assert_eq!(m.count(&m.start(), Side::Prefix), 0);
}
