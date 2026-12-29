//! The costs of the hand-written samples, and of targets of full size.
//!
//! The samples were written when a minimum modifier level could rule out a mod's best tier. Since
//! 2026-12-29 the best tier is always allowed (Ben), which moved the costs by up to 1.2%.

use super::*;

/// Solve the way the samples did and compare the expected cost.
fn check(name: &str, prices: &str, p: Problem, sample: Tuning, expected: f64) {
    let t = std::time::Instant::now();
    let s = solve_with(&data(prices), &p, &sample, Arc::new(Control::default())).unwrap();
    println!(
        "{name}: {:.1?} Ex, expected {expected}, {} states, {:.0?}",
        s.rounds,
        s.mdp.states.len(),
        t.elapsed()
    );
    assert!(
        (s.cost() / expected - 1.0).abs() < 1e-4,
        "{name}: {} instead of {expected}",
        s.cost()
    );
}

const XBOW_PRICES: &str = "prices_poe_ninja_2026-12-21.tsv";

const BOOTS_PRICES: &str = "prices_poe_ninja_2026-12-22.tsv";

const T2: [u32; 3] = [65, 75, 70];

fn xbow_tuning(lump_prefix: bool) -> Tuning {
    Tuning {
        lump_prefix,
        lump_suffix: true,
        all_families: true,
        max_kinds: None,
        split_by_side: false,
        prefix_sets: None,
        skip_expensive: true,
        refine_picks: false,
        only_essences: Some(vec!["Greater Essence of Haste"]),
    }
}

fn boots_tuning() -> Tuning {
    Tuning {
        lump_prefix: false,
        lump_suffix: true,
        all_families: false,
        max_kinds: None,
        split_by_side: false,
        prefix_sets: None,
        skip_expensive: true,
        refine_picks: true,
        only_essences: None,
    }
}

#[test]
fn repeats_the_small_samples() {
    check(
        "crossbow F",
        XBOW_PRICES,
        crossbow(T3, NONE),
        xbow_tuning(false),
        24119.7,
    );
    check(
        "boots H",
        BOOTS_PRICES,
        boots(NONE),
        boots_tuning(),
        21800.1,
    );
}

#[test]
#[ignore = "slow"]
fn repeats_crossbow_desecration() {
    let m = Methods {
        desecration: true,
        fracturing: true,
        ..NONE
    };
    check(
        "crossbow H",
        XBOW_PRICES,
        crossbow(T3, m),
        xbow_tuning(false),
        19433.3,
    );
    check(
        "crossbow I",
        XBOW_PRICES,
        crossbow(T2, m),
        xbow_tuning(false),
        82004.1,
    );
}

#[test]
#[ignore = "slow"]
fn repeats_crossbow_forgemarks() {
    let m = Methods {
        desecration: true,
        fracturing: true,
        forgemarks: true,
        ..NONE
    };
    check(
        "crossbow P",
        XBOW_PRICES,
        crossbow(T3, m),
        xbow_tuning(true),
        17451.8,
    );
    check(
        "crossbow Q",
        XBOW_PRICES,
        crossbow(T2, m),
        xbow_tuning(true),
        82164.1,
    );
}

#[test]
#[ignore = "slow"]
fn repeats_boots() {
    check(
        "boots B",
        BOOTS_PRICES,
        boots(Methods {
            desecration: true,
            ..NONE
        }),
        boots_tuning(),
        9937.0,
    );
}

#[test]
#[ignore = "slow"]
fn repeats_boots_forgemarks() {
    check(
        "boots L",
        BOOTS_PRICES,
        boots(Methods {
            desecration: true,
            forgemarks: true,
            ..NONE
        }),
        boots_tuning(),
        8013.4,
    );
}

/// The Omen of Greater Exaltation makes a single Exalted Orb add two mods.
#[test]
fn greater_exaltation_uses_one_orb() {
    let recipes = crossbow(T3, NONE).recipes(&data("")).unwrap();
    let two = |r: &&Recipe| matches!(r.action.op, Op::Exalt { count: 2, .. });
    let greater: Vec<&Recipe> = recipes.iter().filter(two).collect();
    assert_eq!(greater.len(), 9); // three orbs, and no side, prefixes or suffixes
    for r in greater {
        let orbs = r.items.iter().filter(|i| i.item.ends_with("Exalted Orb"));
        assert_eq!(orbs.map(|i| i.count).sum::<u32>(), 1, "{}", r.action.name);
    }
}

/// A Forgemark on an unwanted desecrated mod makes room for another bone. That is much cheaper than
/// Omen of Light, and was 16607 Ex when every Forgemark had to be reforged at once.
#[test]
fn forgemarks_allow_another_bone() {
    let methods = Methods {
        desecration: true,
        forgemarks: true,
        ..NONE
    };
    let d = data("prices_poe_ninja_2026-12-23.tsv");
    let s = solve(&d, &crossbow(T3, methods), Arc::new(Control::default())).unwrap();
    assert!((s.cost() / 12134.3 - 1.0).abs() < 1e-3, "{}", s.cost());
    let used = |s: &Solved, on: Markable| {
        let states = (0..s.mdp.states.len()).filter(|&i| !s.mdp.terminal[i]);
        let mut actions = states.map(|i| s.mdp.choices[i][s.policy[i]].action);
        actions.any(|a| matches!(s.recipes[a].action.op, Op::Forgemark { on: x, .. } if x == on))
    };
    assert!(used(&s, Markable::Desecrated));
}

#[test]
#[ignore = "slow"]
fn the_default_setup_solves_full_size_targets() {
    let d = data("");
    let m = Methods {
        desecration: true,
        forgemarks: true,
        ..NONE
    };
    let fine = |p: Problem| Problem {
        detail: Detail::Fine,
        ..p
    };
    for (name, p) in [
        ("quiver", quiver(m)),
        ("quiver, fine", fine(quiver(m))),
        (
            "quiver without Forgemarks",
            quiver(Methods {
                forgemarks: false,
                ..m
            }),
        ),
        ("crossbow T3", crossbow(T3, m)),
        ("crossbow T2", crossbow(T2, m)),
        (
            "crossbow T3 without Forgemarks",
            crossbow(
                T3,
                Methods {
                    forgemarks: false,
                    ..m
                },
            ),
        ),
    ] {
        let t = std::time::Instant::now();
        let s = solve(&d, &p, Arc::new(Control::default())).unwrap();
        let solved = t.elapsed();
        let o = &poe_calc::solution::Solution::new(&s, &d, 0.0)
            .unwrap()
            .header
            .overview;
        println!(
            "{name}: {:.1?} Ex = {:.1} Div, median {:.0}, {} states, {:.0?} + {:.0?}",
            s.rounds,
            s.cost() / 306.0,
            o.median,
            s.mdp.states.len(),
            solved,
            t.elapsed() - solved
        );
        if name == "quiver" {
            println!("{}", serde_json::to_string_pretty(&o).unwrap());
        }
        assert!(
            (o.shopping.iter().map(|p| p.count * p.price).sum::<f64>() / s.cost() - 1.0).abs()
                < 0.05
        );
    }
}

/// The numbers in `research/amulet_sample.md`: T1 life, T1 % life and T1 Spirit. With 20 catalysts per
/// 20% quality it was 73.4 Div instead of 71.9. Now 72.7, see above.
#[test]
fn amulet_sample() {
    let d = data("");
    let problem = |catalysts, detail| {
        let t = |family, level| line(1, &[(family, level)]);
        Problem {
            class: "amulet".into(),
            ilvl: 82,
            base: None,
            base_price: 1.0,
            rising: None,
            open: [0; 2],
            lines: vec![
                t("IncreasedLife", 60),
                t("MaximumLifeIncreasePercent", 75),
                t("BaseSpirit", 54),
            ],
            methods: Methods {
                desecration: true,
                forgemarks: true,
                fracturing: true,
                catalysts,
                ..NONE
            },
            detail,
        }
    };
    let cost = |catalysts, detail| {
        let p = problem(catalysts, detail);
        let s = solve(&d, &p, Arc::new(Control::default())).unwrap();
        (s.cost() / 306.0 * 10.0).round() / 10.0
    };
    assert_eq!(cost(false, Detail::Fast), 114.1);
    assert_eq!(cost(true, Detail::Fast), 72.7);
    // Mods for two attributes, whose families this setting tracks. Solving it takes minutes.
    let mut p = problem(true, Detail::Fine);
    p.lines.truncate(1);
    assert!(
        p.build_model(&d, &p.tuning(d.class("amulet").unwrap()))
            .is_ok()
    );
}
