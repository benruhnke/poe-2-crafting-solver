//! Hinekora's Lock against value iteration that shares no code with the solver.

mod common;

use common::*;
use poe_calc::data::Side;
use poe_calc::lock::{Foresight, LockRule, can_foresee};
use poe_calc::model::*;
use poe_calc::solve::{Back, Mdp, Policy};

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

/// `A` can also come from two fluxes, `B` and `C` only serve as their sources. With the rune for one
/// more suffix.
fn flux_model() -> (Model, Vec<Action>) {
    let tiers: &[(u32, u32)] = &[(1, 300), (48, 100)];
    let p = pool(&[
        ("suffix", "A", tiers),
        ("suffix", "B", tiers),
        ("suffix", "C", tiers),
        ("suffix", "U", &[(1, 400)]),
        ("prefix", "P", &[(1, 100), (50, 60)]),
        ("prefix", "Q", &[(1, 400)]),
        ("prefix", "R", &[(1, 300)]),
    ]);
    let into = |to: usize, from: [usize; 2]| {
        from.map(|from| Conversion {
            from,
            to,
            tiers: vec![0, 1],
        })
    };
    let fluxes = [("Flux", into(0, [1, 2])), ("Other flux", into(1, [0, 2]))];
    let targets = [("A", 48), ("P", 50), ("B", 48), ("C", 48)];
    let need = |i| Requirement {
        members: vec![i],
        count: 1,
    };
    let m = model(p, &targets, options([0; 3], [0; 3], &[]))
        .with_fluxes(&fluxes.each_ref().map(|f| f.1.to_vec()).concat())
        .unwrap()
        .with_requirements((0..2).map(need).collect())
        .unwrap()
        .with_suffix_rune();
    let mut acts: Vec<Action> = fluxes
        .into_iter()
        .map(|(name, conversions)| Action {
            name: name.into(),
            op: Op::Flux {
                conversions: conversions.to_vec(),
                not_with: Vec::new(),
            },
            cost: 6.0,
        })
        .collect();
    acts.push(Action {
        name: "Suffix rune".into(),
        op: Op::SuffixRune,
        cost: 10.0,
    });
    (m, acts)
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
        a("Exalt + Dextral", exalt(0, SUF, 1), 4.0),
        a("Exalt + Greater", exalt(0, None, 2), 6.0),
        a("Annul", annul(None), 8.0),
        a("Annul + Sinistral", annul(PRE), 15.0),
        a("Annul + Dextral", annul(SUF), 14.0),
        a("Chaos", chaos(0, None, false), 4.0),
        a("Chaos + Sinistral", chaos(0, PRE, false), 7.0),
        a("Chaos + Dextral", chaos(0, SUF, false), 6.0),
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

/// Results of an action: (cost, chance, does it change prefixes, suffixes).
type Shown = Vec<(f64, f64, [bool; 2])>;

/// Cases of a Chaos Orb by the side of the removed mod: chance of a case, then the results in this case
/// without an omen and with the omen for the other side.
type Cases = Vec<(f64, Vec<(f64, f64)>, Vec<(f64, f64)>)>;

/// With an omen the orb removes a mod of the other side. With room on both sides it still adds the same
/// mod, if that one fits.
fn chaos_together(m: &Model, s: &State, cost: impl Fn(&State) -> f64) -> Cases {
    let sides = [Side::Prefix, Side::Suffix];
    if s.rarity != Rarity::Rare {
        return vec![];
    }
    let open = sides.iter().all(|&x| m.count(s, x) < m.slots(s, x));
    // The new mod, by its place in the state.
    let new = |n: &State, x: &State| {
        let t: Vec<u8> = n.tgt.iter().zip(&x.tgt).map(|(a, b)| b - a).collect();
        let j: Vec<u8> = n.junk.iter().zip(&x.junk).map(|(a, b)| b - a).collect();
        (t, j)
    };
    // (side, chance of this removal on its side, chance of the side, new mod, chance, state)
    let mut all = Vec::new();
    for (k, &side) in sides.iter().enumerate() {
        let gone = m.remove_dist(s, Some(side), false);
        let share = m
            .remove_dist(s, None, false)
            .iter()
            .filter(|(n, _)| m.count(n, side) < m.count(s, side))
            .map(|x| x.1)
            .sum::<f64>();
        for (n, p) in &gone {
            for (x, q) in m.add_dist(n, min(0), None) {
                all.push((k, *p, share, new(n, &x), q, x));
            }
        }
    }
    let mut kinds: Vec<(usize, Option<(Vec<u8>, Vec<u8>)>)> = all
        .iter()
        .map(|x| (x.0, Some(x.3.clone()).filter(|_| open)))
        .collect();
    kinds.sort();
    kinds.dedup();
    let given =
        |k: usize, kind: Option<&(Vec<u8>, Vec<u8>)>, price: f64| -> (f64, Vec<(f64, f64)>) {
            let fits = all
                .iter()
                .filter(|x| x.0 == k && kind.is_none_or(|y| x.3 == *y));
            let list: Vec<(f64, f64)> = fits
                .map(|x| (price + cost(&m.project(x.5.clone())), x.1 * x.4))
                .collect();
            let sum: f64 = list.iter().map(|x| x.1).sum();
            (sum, list.into_iter().map(|x| (x.0, x.1 / sum)).collect())
        };
    let share = |k: usize| all.iter().find(|x| x.0 == k).map_or(0.0, |x| x.2);
    kinds
        .iter()
        .map(|(k, kind)| {
            let (p, plain) = given(*k, kind.as_ref(), 4.0);
            let price = [7.0, 6.0][1 - k];
            let (same, mut other) = given(1 - k, kind.as_ref(), price);
            if same == 0.0 {
                other = given(1 - k, None, price).1;
            }
            (share(*k) * p, plain, other)
        })
        .collect()
}

/// E[min(limit, all results the Lock shows)], from P(all > x) between the possible values.
/// `groups`: the same orb without an omen, with the omen for prefixes and for suffixes.
fn expected_minimum(groups: &[[&Shown; 3]], chaos: &Cases, limit: f64) -> f64 {
    let mut values: Vec<f64> = groups
        .iter()
        .flatten()
        .flat_map(|x| x.iter())
        .map(|x| x.0)
        .chain(
            chaos
                .iter()
                .flat_map(|c| c.1.iter().chain(&c.2))
                .map(|x| x.0),
        )
        .collect();
    values.retain(|&x| x < limit);
    values.push(limit);
    values.sort_by(f64::total_cmp);
    let above = |x: f64| -> f64 {
        let one = |list: &Shown| -> f64 {
            if list.is_empty() {
                return 1.0;
            }
            list.iter().filter(|o| o.0 > x).map(|o| o.1).sum()
        };
        // Given the result of the plain orb, an omen shows a new one only if it forces another side.
        let group = |[plain, pre, suf]: &[&Shown; 3]| -> f64 {
            if plain.is_empty() {
                return one(pre) * one(suf);
            }
            let with_omens = |sides: [bool; 2]| {
                let pre = if sides[1] { one(pre) } else { 1.0 };
                let suf = if sides[0] { one(suf) } else { 1.0 };
                pre * suf
            };
            let high = plain.iter().filter(|o| o.0 > x);
            high.map(|o| o.1 * with_omens(o.2)).sum()
        };
        let high = |l: &[(f64, f64)]| l.iter().filter(|o| o.0 > x).map(|o| o.1).sum::<f64>();
        let case = |c: &(f64, Vec<(f64, f64)>, Vec<(f64, f64)>)| {
            c.0 * high(&c.1) * if c.2.is_empty() { 1.0 } else { high(&c.2) }
        };
        let chaos = if chaos.is_empty() {
            1.0
        } else {
            chaos.iter().map(case).sum()
        };
        chaos * groups.iter().map(group).product::<f64>()
    };
    let steps = values.windows(2).map(|w| above(w[0]) * (w[1] - w[0]));
    values[0] + steps.sum::<f64>()
}

/// Optimal values by value iteration from below.
fn value_iteration(m: &Model, mdp: &Mdp, acts: &[Action]) -> Vec<f64> {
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
            let mut seen: Vec<Shown> = vec![Vec::new(); acts.len()];
            let count = |x: usize| [Side::Prefix, Side::Suffix].map(|i| m.count(&mdp.states[x], i));
            for (a, d) in &kernels[s] {
                let r = results(*a, d);
                new = new.min(mean(&r));
                if can_foresee(&acts[*a].op) {
                    let sides = |n: usize| [0, 1].map(|i| count(n)[i] != count(s)[i]);
                    let shown = r.iter().zip(d).map(|(x, y)| (x.0, x.1, sides(y.0)));
                    seen[*a] = shown.collect();
                }
            }
            if let (Some(lock), Some(clear), true) =
                (price("Lock"), price("Clear"), m.can_lock(&mdp.states[s]))
            {
                let limit = clear + v[s];
                let none = Vec::new();
                let get = |name: &str| {
                    acts.iter()
                        .position(|a| a.name == name)
                        .map_or(&none, |a| &seen[a])
                };
                let alone = [
                    "Transmute",
                    "Augment",
                    "Regal",
                    "Greater Chaos",
                    "Fracture",
                    "Flux",
                    "Other flux",
                ];
                let mut groups: Vec<[&Shown; 3]> =
                    alone.iter().map(|x| [get(x), &none, &none]).collect();
                groups.push([
                    get("Annul"),
                    get("Annul + Sinistral"),
                    get("Annul + Dextral"),
                ]);
                let after = |x: &State| v[mdp.index[x]];
                let chaos = chaos_together(m, &mdp.states[s], after);
                // Exalts with or without Greater Exaltation.
                let mut other = groups.clone();
                groups.push([
                    get("Exalt"),
                    get("Exalt + Sinistral"),
                    get("Exalt + Dextral"),
                ]);
                other.push([get("Exalt + Greater"), &none, &none]);
                let best = expected_minimum(&groups, &chaos, limit)
                    .min(expected_minimum(&other, &chaos, limit));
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
    compare_costs(&small_model(), &[]);
}

#[test]
fn optimal_costs_with_fluxes_match_value_iteration() {
    let (m, more) = flux_model();
    compare_costs(&m, &more);
}

fn compare_costs(m: &Model, more: &[Action]) {
    let actions = |lock| [actions(lock), more.to_vec()].concat();
    // Without a Lock, then at each price with one currency.
    let plain = actions(None);
    let mdp = Mdp::build(m, &plain);
    let (_, v, _) = mdp.optimize(simple_policy(m, &mdp)).unwrap();
    let mut before = v[mdp.start];
    for price in [2.0, 0.5] {
        let acts = actions(Some(price));
        let mut mdp = Mdp::build(m, &acts);
        let init = simple_policy(m, &mdp);
        let rule = LockRule::new(&acts).unwrap();
        let best = mdp
            .optimize_with_lock(init, None, &rule, m, Back::Same(0.0))
            .unwrap();
        let (pol, v) = (best.policy, best.values);
        let w = value_iteration(m, &mdp, &acts);
        for s in 0..v.len() {
            assert!(
                (v[s] - w[s]).abs() <= 1e-4 * w[s].max(1.0),
                "at {price}: {} instead of {} for {}",
                v[s],
                w[s],
                m.describe(&mdp.states[s])
            );
        }
        assert!(v[mdp.start] < before, "at {price} it should be cheaper");
        before = v[mdp.start];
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
    let f = Foresight::new(&plain, 3.0);
    let (limit, s, _) = mdp.lock_limit(&pol, &v, &f, &m).unwrap();
    assert!(limit > 0.0);
    let cost_at = |price: f64| {
        let acts = actions(Some(price));
        let mut mdp = Mdp::build(&m, &acts);
        let init = simple_policy(&m, &mdp);
        let rule = LockRule::new(&acts).unwrap();
        let v = mdp
            .optimize_with_lock(init, None, &rule, &m, Back::Same(0.0))
            .unwrap()
            .values;
        (v[mdp.start], v[s])
    };
    assert!(cost_at(0.99 * limit).1 < v[s] * (1.0 - 1e-6));
    // States off the plan may gain from a more expensive Lock, and pull the plan there.
    assert!(cost_at(1.01 * limit).0 <= v[mdp.start] * (1.0 + 1e-6));
    assert!(cost_at(100.0 * limit).0 > v[mdp.start] * (1.0 - 1e-6));
}

#[test]
fn what_can_be_foreseen() {
    let acts = actions(Some(1.0));
    let names: Vec<&str> = Foresight::new(&acts, 1.0)
        .actions()
        .map(|a| acts[a].name.as_str())
        .collect();
    assert!(names.contains(&"Fracture") && names.contains(&"Exalt + Sinistral"));
    assert!(!names.contains(&"Bone") && !names.contains(&"Restart") && !names.contains(&"Lock"));
    // Each flux is a currency of its own; a rune has no random result.
    let (_, more) = flux_model();
    let shown = Foresight::new(&more, 1.0).actions().collect::<Vec<_>>();
    assert_eq!(shown, [0, 1]);
    // Only items with a mod can lose the foresight again.
    let m = small_model();
    assert!(!m.can_lock(&m.start()));
    let magic = m.apply(&m.start(), &Op::Transmute(min(0))).unwrap();
    assert!(magic.iter().all(|(s, _)| m.can_lock(s)));
    assert_eq!(m.count(&m.start(), Side::Prefix), 0);
}
