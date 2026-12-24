//! `03_systems.md` §4 (solver) and the approximations of §1, on models small enough for an
//! independent check.

mod common;

use common::*;
use poe_calc::data::Side;
use poe_calc::model::*;
use poe_calc::solve::{Choice, Mdp, Policy};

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

fn actions() -> Vec<Action> {
    let a = |name: &str, op, cost| Action {
        name: name.into(),
        op,
        cost,
    };
    vec![
        a("Restart", Op::Restart, 1.0),
        a("Transmute", Op::Transmute(min(0)), 0.5),
        a("Augment", Op::Augment(min(0)), 0.5),
        a("Regal", Op::Regal(min(0)), 1.0),
        a("Alchemy", Op::Alchemy, 1.5),
        a("Exalt", exalt(0, None, 1), 2.0),
        a("Exalt + Sinistral", exalt(0, PRE, 1), 5.0),
        a("Annul", annul(None), 8.0),
        a("Chaos", chaos(0, None, false), 4.0),
        a("Greater Chaos", chaos(35, None, false), 9.0),
        a("Fracture", Op::Fracture, 20.0),
        a("Bone", bone(0, None, false, None), 3.0),
        a("Bone + Echoes", bone(0, None, true, None), 12.0),
        a(
            "Essence of the Abyss",
            Op::EssenceOfAbyss { side: None },
            4.0,
        ),
    ]
}

/// Regal, exalt until full, then restart.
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

#[test]
fn build_finds_every_reachable_state_once() {
    let (m, acts) = (small_model(), actions());
    let mdp = Mdp::build(&m, &acts);
    assert_eq!(mdp.index.len(), mdp.states.len());
    for (si, s) in mdp.states.iter().enumerate() {
        assert_eq!(mdp.index[s], si);
        assert_eq!(mdp.terminal[si], m.is_success(s));
        for side in [Side::Prefix, Side::Suffix] {
            assert!(
                m.count(s, side) <= m.capacity(s.rarity, side),
                "{}",
                m.describe(s)
            );
        }
        if mdp.terminal[si] {
            continue;
        }
        if m.is_dead(s) {
            assert_eq!(
                mdp.choices[si]
                    .iter()
                    .map(|c| acts[c.action].name.as_str())
                    .collect::<Vec<_>>(),
                ["Restart"]
            );
        }
        // The stored transitions are the model's kernels, and probabilities sum to 1.
        for (ai, a) in acts.iter().enumerate() {
            let stored = mdp.choices[si].iter().find(|c| c.action == ai);
            let Some(d) = m.apply(s, &a.op) else {
                assert!(stored.is_none());
                continue;
            };
            let c = stored.unwrap();
            assert_eq!(c.end - c.start, d.len());
            assert!(
                (mdp.next_prob[c.start..c.end]
                    .iter()
                    .map(|&p| p as f64)
                    .sum::<f64>()
                    - 1.0)
                    .abs()
                    < 1e-5
            );
            for (k, (x, p)) in (c.start..c.end).zip(&d) {
                assert_eq!(mdp.states[mdp.next_state[k] as usize], *x);
                assert!((mdp.next_prob[k] as f64 - p).abs() < 1e-7);
            }
        }
    }
}

/// Policy iteration against plain value iteration from below, which shares no code with it.
#[test]
fn optimize_matches_value_iteration() {
    let (m, acts) = (small_model(), actions());
    let mdp = Mdp::build(&m, &acts);
    let (pol, v, _) = mdp.optimize(simple_policy(&m, &mdp)).unwrap();
    let mut w = vec![0.0f64; mdp.states.len()];
    let q = |w: &[f64], c: &Choice| {
        c.cost
            + (c.start..c.end)
                .map(|k| mdp.next_prob[k] as f64 * w[mdp.next_state[k] as usize])
                .sum::<f64>()
    };
    for sweep in 0.. {
        let mut change = 0.0f64;
        for s in 0..w.len() {
            if !mdp.terminal[s] {
                let new = mdp.choices[s]
                    .iter()
                    .map(|c| q(&w, c))
                    .fold(f64::INFINITY, f64::min);
                change = change.max((new - w[s]).abs());
                w[s] = new;
            }
        }
        if change < 1e-10 {
            break;
        }
        assert!(sweep < 100_000, "value iteration did not converge");
    }
    for s in 0..w.len() {
        assert!(
            (v[s] - w[s]).abs() < 1e-5 * w[s].max(1.0),
            "{}: {} vs {}",
            m.describe(&mdp.states[s]),
            v[s],
            w[s]
        );
    }
    // More options never cost more, and the optimum beats the simple policy.
    let all = vec![true; w.len()];
    assert!(v[mdp.start] < mdp.evaluate(&simple_policy(&m, &mdp), &all).unwrap()[mdp.start]);
    assert!((mdp.evaluate(&pol, &all).unwrap()[mdp.start] - v[mdp.start]).abs() < 1e-6);
}

#[test]
fn evaluate_matches_simulation_and_counts_add_up() {
    let (m, acts) = (small_model(), actions());
    let mdp = Mdp::build(&m, &acts);
    let (pol, v, _) = mdp.optimize(simple_policy(&m, &mdp)).unwrap();
    let mask = mdp.reachable(&pol);
    let sim = mdp.simulate(&pol, 200_000, u64::MAX, 42);
    assert!(
        (sim.mean / v[mdp.start] - 1.0).abs() < 0.02,
        "{} vs {}",
        sim.mean,
        v[mdp.start]
    );
    assert!(sim.p10 <= sim.median && sim.median <= sim.p90 && sim.p90 <= sim.p99);
    // Expected uses per action (indicator costs) match the simulation and reproduce the cost.
    let mut total = 0.0;
    for (ai, a) in acts.iter().enumerate() {
        let uses = mdp
            .evaluate_with(&pol, &mask, &|_, c: &Choice| f64::from(c.action == ai))
            .unwrap()[mdp.start];
        total += uses * a.cost;
        assert!(
            (uses - sim.action_uses[ai]).abs() < 0.02 * uses.max(0.5),
            "{}: {uses} vs {}",
            a.name,
            sim.action_uses[ai]
        );
    }
    assert!((total / v[mdp.start] - 1.0).abs() < 1e-6);
}

/// 03 §1: the free weight of a lumped class. Exact value: enumerate which junk suffixes are present
/// after k weighted draws without replacement, on the real crossbow suffix pool.
#[test]
fn lumped_free_weight_is_close_to_exact() {
    let p = real_pool(CROSSBOW);
    let mut o = options([0; 3], [0; 3], &[]);
    o.lump_suffix_junk = true;
    let m = model(p, &[("IncreasedAttackSpeed", 30)], o);
    let sfx: Vec<f64> = m
        .pool
        .groups
        .iter()
        .filter(|g| g.side == Side::Suffix && g.name != "IncreasedAttackSpeed")
        .map(|g| {
            g.tiers
                .iter()
                .filter(|t| t.level <= 82)
                .map(|t| t.weight)
                .sum()
        })
        .filter(|w| *w > 0.0)
        .collect();
    let speed: Vec<(u32, f64)> = m.pool.groups[m.targets[0].group]
        .tiers
        .iter()
        .filter(|t| t.level <= 82)
        .map(|t| (t.level, t.weight))
        .collect();
    let speed_all: f64 = speed.iter().map(|t| t.1).sum();
    let speed_good: f64 = speed.iter().filter(|t| t.0 >= 30).map(|t| t.1).sum();
    let total: f64 = sfx.iter().sum();
    let ci = m
        .classes
        .iter()
        .position(|c| c.side == Side::Suffix)
        .unwrap();
    assert_eq!(
        m.classes.iter().filter(|c| c.side == Side::Suffix).count(),
        1
    );
    for k in 0..=2u8 {
        // Probability that the next suffix is a good attack speed tier.
        let hit = |present: f64| speed_good / (speed_all + total - present);
        let exact: f64 = match k {
            0 => hit(0.0),
            1 => sfx.iter().map(|a| a / total * hit(*a)).sum(),
            _ => (0..sfx.len())
                .flat_map(|i| (0..sfx.len()).filter(move |&j| j != i).map(move |j| (i, j)))
                .map(|(i, j)| sfx[i] / total * sfx[j] / (total - sfx[i]) * hit(sfx[i] + sfx[j]))
                .sum(),
        };
        let mut s = m.start();
        s.rarity = Rarity::Rare;
        s.junk[ci] = k;
        s.hist[1] = k;
        let got = prob(&m, &s, &exalt(0, SUF, 1), |x| x.tgt[0] == GOOD);
        println!("{k} junk suffixes: exact {exact:.6}, lumped {got:.6}");
        assert!(
            (got / exact - 1.0).abs() < 0.01,
            "{k} present: {got} vs {exact}"
        );
    }
}

/// 03 §1: lumping changes the expected cost only a little. The doc gives errors for the crossbow
/// (up to 1.7%); this small pool with very unequal junk is a harder case (+1.9% and +2.4%), so the
/// limit here is only a guard against a broken approximation.
#[test]
fn lumping_barely_changes_the_cost() {
    let cost = |suffix: bool, prefix: bool| {
        let mut m = small_model();
        let mut o = m.options.clone();
        (o.lump_suffix_junk, o.lump_prefix_junk) = (suffix, prefix);
        m = Model::new(m.pool.clone(), m.ilvl, m.targets.clone(), o);
        let mdp = Mdp::build(&m, &actions());
        let (_, v, _) = mdp.optimize(simple_policy(&m, &mdp)).unwrap();
        (mdp.states.len(), v[mdp.start])
    };
    let exact = cost(false, false);
    for lumped in [cost(true, false), cost(true, true)] {
        println!("exact {exact:?}, lumped {lumped:?}");
        assert!(lumped.0 < exact.0);
        assert!((lumped.1 / exact.1 - 1.0).abs() < 0.04);
    }
}

/// 03 §1: with coarse level cuts, mods in the same bucket count as tied for Whittling.
#[test]
fn mods_in_one_level_bucket_are_tied() {
    let p = pool(&[
        ("prefix", "A", &[(50, 100)]),
        ("suffix", "S", &[(45, 100)]),
        ("suffix", "U", &[(40, 100)]),
    ]);
    for (cuts, lose_a) in [(vec![2, 35, 60], 0.5), (vec![2, 46], 0.0)] {
        let m = model(
            p.clone(),
            &[("A", 50), ("S", 45)],
            options([0; 3], [0; 3], &cuts),
        );
        let mut s = m.start();
        s.rarity = Rarity::Rare;
        s.tgt = vec![GOOD, GOOD].into();
        s.tgt_lvl = vec![m.bucket(50) as u8, m.bucket(45) as u8].into();
        let lost: f64 = m
            .whittle_dist(&s, None)
            .iter()
            .filter(|(x, _)| x.tgt[0] == ABSENT)
            .map(|(_, p)| p)
            .sum();
        assert_close(lost, lose_a);
    }
}
