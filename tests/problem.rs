//! The general setup (`problem.rs`) has to repeat the costs of the hand-written samples.
//! Since their first version, Greater Exaltation got cheaper (one orb) and Forgemarks can wait on the item.
//! The larger ones take up to a few minutes each: `cargo test --release -- --ignored`.

use poe_calc::data::{ModPool, Prices, Source};
use poe_calc::moddata::BaseItem;
use poe_calc::moddata::{ModData, repo_db};
use poe_calc::model::{Markable, Op};
use poe_calc::prices::PriceSet;
use poe_calc::problem::*;
use poe_calc::rising::Rising;
use poe_calc::solve::Control;
use std::path::Path;
use std::sync::Arc;

/// Game data with fixed prices: a file in `data/prices/`, or the built-in ones.
fn data(prices: &str) -> GameData {
    let d = GameData::load(&repo_db(), &PriceSet::built_in()).unwrap();
    if prices.is_empty() {
        return d;
    }
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("data/prices")
        .join(prices);
    let text = std::fs::read_to_string(file).unwrap();
    d.with_prices(Prices::from_tsv(&text).unwrap(), prices.into())
}

fn line(count: usize, mods: &[(&str, u32)]) -> Line {
    Line {
        count,
        mods: mods
            .iter()
            .map(|m| Wanted {
                group: m.0.into(),
                min_level: m.1,
            })
            .collect(),
    }
}

const NONE: Methods = Methods {
    essences: true,
    desecration: false,
    forgemarks: false,
    fracturing: false,
    rune: false,
    catalysts: false,
    lock: false,
    fluxes: false,
    aldur: false,
    extra_suffix: false,
};

fn crossbow(levels: [u32; 3], methods: Methods) -> Problem {
    let families = [
        "PhysicalDamage",
        "LocalPhysicalDamagePercent",
        "LocalIncreasedPhysicalDamagePercentAndAccuracyRating",
    ];
    let mut lines: Vec<Line> = families
        .iter()
        .zip(levels)
        .map(|(f, l)| line(1, &[(f, l)]))
        .collect();
    lines.push(line(1, &[("IncreasedAttackSpeed", 30)]));
    Problem {
        class: "crossbow".into(),
        ilvl: 82,
        base: None,
        base_price: 1.0,
        rising: None,
        lines,
        methods,
        detail: Detail::Fast,
    }
}

fn boots(methods: Methods) -> Problem {
    let lines = vec![
        line(1, &[("MovementVelocity", 65)]),
        line(
            2,
            &[
                ("DefencesPercent", 65),
                ("BaseLocalDefences", 54),
                ("IncreasedLife", 60),
            ],
        ),
        line(1, &[("ArmourAppliesToElementalDamage", 48)]),
        line(
            2,
            &[
                ("ChaosResistance", 81),
                ("FireResistance", 82),
                ("ColdResistance", 82),
                ("LightningResistance", 82),
            ],
        ),
    ];
    Problem {
        class: "boots_str".into(),
        ilvl: 82,
        base: None,
        base_price: 1.0,
        rising: None,
        lines,
        methods,
        detail: Detail::Fast,
    }
}

/// Solve the way the samples did and compare the expected cost.
fn check(name: &str, prices: &str, p: Problem, sample: Tuning, expected: f64) {
    let t = std::time::Instant::now();
    let s = solve_with(&data(prices), &p, &sample, Arc::new(Control::default())).unwrap();
    println!(
        "{name}: {:.1?} Ex, sample {expected}, {} states, {:.0?}",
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
const T3: [u32; 3] = [60, 60, 65];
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
        24117.7,
    );
    check(
        "boots H",
        BOOTS_PRICES,
        boots(NONE),
        boots_tuning(),
        21535.1,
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
        19462.7,
    );
    check(
        "crossbow I",
        XBOW_PRICES,
        crossbow(T2, m),
        xbow_tuning(false),
        81908.5,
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
        17454.6,
    );
    check(
        "crossbow Q",
        XBOW_PRICES,
        crossbow(T2, m),
        xbow_tuning(true),
        82068.3,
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
        9857.3,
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
        7939.0,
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
    assert!((s.cost() / 12220.3 - 1.0).abs() < 1e-3, "{}", s.cost());
    let used = |s: &Solved, on: Markable| {
        let states = (0..s.mdp.states.len()).filter(|&i| !s.mdp.terminal[i]);
        let mut actions = states.map(|i| s.mdp.choices[i][s.policy[i]].action);
        actions.any(|a| matches!(s.recipes[a].action.op, Op::Forgemark { on: x, .. } if x == on))
    };
    assert!(used(&s, Markable::Desecrated));
}

/// Quivers were never solved by hand; this only checks that a full-size one works.
fn quiver(methods: Methods) -> Problem {
    let lines = vec![
        line(1, &[("PhysicalDamage", 65)]),
        line(1, &[("DamageWithWeaponTypeSkill", 60)]),
        line(1, &[("IncreasedAttackSpeed", 60)]),
        line(
            1,
            &[
                ("CriticalStrikeMultiplier", 59),
                ("CriticalStrikeChanceIncrease", 59),
            ],
        ),
    ];
    Problem {
        class: "quiver".into(),
        ilvl: 82,
        base: None,
        base_price: 1.0,
        rising: None,
        lines,
        methods,
        detail: Detail::Fast,
    }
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

#[test]
fn essences_are_matched_to_tiers() {
    let d = data("");
    let names = |class: &str| -> Vec<String> {
        let c = d.class(class).unwrap();
        c.essences
            .iter()
            .map(|e| {
                format!(
                    "{} = {}",
                    e.currency, c.pool.groups[e.group].tiers[e.tier].stat
                )
            })
            .collect()
    };
    let has = |class: &str, text: &str| {
        assert!(
            names(class).iter().any(|n| n == text),
            "{text}: {:#?}",
            names(class)
        )
    };
    has(
        "crossbow",
        "Greater Essence of Haste = (14—16)% increased Attack Speed",
    );
    has(
        "crossbow",
        "Greater Essence of Abrasion = Adds (21—32) to (36—54) Physical Damage",
    );
    has(
        "boots_str",
        "Essence of Hysteria = 30% increased Movement Speed",
    );
    has(
        "boots_str",
        "Greater Essence of Insulation = +(31—35)% to Fire Resistance",
    );
    has(
        "quiver",
        "Essence of Hysteria = (36—40)% increased Damage with Bow Skills",
    );
    // Mods that only an essence adds are targets of their own.
    has(
        "crossbow",
        "Perfect Essence of Battle = +3 to Level of all Attack Skills",
    );
    // Random attribute.
    for class in ["crossbow", "boots_str", "quiver"] {
        assert!(
            !names(class).iter().any(|n| n.contains("Infinite")),
            "{class}"
        );
    }
}

#[test]
fn elemental_resistances_are_interchangeable() {
    let d = data("");
    let p = boots(NONE);
    let class = d.class("boots_str").unwrap();
    let tuning = Tuning {
        max_kinds: None,
        ..p.tuning(class)
    };
    let m = p.build_model(&d, &tuning).unwrap();
    let mut a = m.start();
    let mut b = m.start();
    let i = |f: &str| {
        m.targets
            .iter()
            .position(|t| m.pool.groups[t.group].name == f)
            .unwrap()
    };
    a.tgt[i("FireResistance")] = 1;
    b.tgt[i("ColdResistance")] = 1;
    assert_eq!(m.project(a.clone()), m.project(b));
    let mut c = m.start();
    c.tgt[i("ChaosResistance")] = 1;
    assert_ne!(m.project(a), m.project(c));
}

/// An amulet with `suffixes.0` of `suffixes.1` suffixes and the same for prefixes.
fn amulet(suffixes: (usize, usize), prefixes: (usize, usize), methods: Methods) -> Problem {
    let all = [
        ("CriticalStrikeMultiplier", 59),
        ("IncreasedCastSpeed", 60),
        ("ChaosResistance", 68),
        ("CriticalStrikeChanceIncrease", 58),
        ("AllResistances", 68),
        ("PercentDamageGoesToMana", 68),
        ("ManaRegeneration", 55),
        ("Intelligence", 66),
        ("LifeRegeneration", 68),
    ];
    let other = [
        ("BaseSpirit", 54),
        ("IncreasedEnergyShield", 70),
        ("SpellDamage", 60),
        ("IncreasedMana", 70),
        ("EnergyShieldPercent", 65),
        ("MaximumManaIncreasePercent", 60),
        ("IncreasedLife", 54),
        ("MaximumLifeIncreasePercent", 60),
    ];
    Problem {
        class: "amulet".into(),
        lines: vec![
            line(suffixes.0, &all[..suffixes.1]),
            line(prefixes.0, &other[..prefixes.1]),
        ],
        ..boots(methods)
    }
}

/// Counting similar mods hardly changes the cost, and keeps the model small.
#[test]
fn similar_mods_are_counted() {
    let d = data("");
    let bones = Methods {
        desecration: true,
        ..NONE
    };
    for (suffixes, prefixes, methods) in [
        ((3, 5), (1, 2), NONE),
        ((3, 7), (1, 2), NONE),
        ((1, 7), (2, 3), NONE),
        ((2, 3), (2, 4), NONE),
        ((3, 5), (1, 2), bones),
    ] {
        let p = amulet(suffixes, prefixes, methods);
        let tuning = p.tuning(d.class("amulet").unwrap());
        let exact = Tuning {
            max_kinds: None,
            ..tuning.clone()
        };
        let run = |t: &Tuning| solve_with(&d, &p, t, Arc::new(Control::default())).unwrap();
        let (a, b) = (run(&tuning), run(&exact));
        assert!(p.key(&d).unwrap().contains(SIMILAR_RULE));
        assert!(a.mdp.states.len() * 2 < b.mdp.states.len());
        let error = a.cost() / b.cost() - 1.0;
        println!("{suffixes:?} {prefixes:?}: {:.3}%", 100.0 * error);
        assert!(error.abs() < 0.01, "{} vs {}", a.cost(), b.cost());
    }
    // More than 540,000 states if all mods are told apart.
    let p = amulet((3, 9), (3, 8), NONE);
    let s = solve(&d, &p, Arc::new(Control::default())).unwrap();
    assert!(s.mdp.states.len() < 5000);
}

/// A ring with life and other mods, which many methods can make.
fn ring(others: &[(&str, u32)], methods: Methods, detail: Detail) -> Problem {
    let life = ("IncreasedLife", 54);
    Problem {
        class: "ring".into(),
        ilvl: 75,
        base: None,
        base_price: 15.0,
        rising: None,
        lines: std::iter::once(&life)
            .chain(others)
            .map(|&f| line(1, &[f]))
            .collect(),
        methods,
        detail,
    }
}

/// Leaving out currency that costs more than giving up the item doesn't change the result.
#[test]
fn expensive_actions_are_never_worth_it() {
    let d = data("");
    let methods = Methods {
        essences: true,
        desecration: true,
        forgemarks: true,
        fracturing: true,
        catalysts: true,
        ..NONE
    };
    let mut p = ring(&[], methods, Detail::Fast);
    for rising in [
        None,
        Some(Rising {
            market: 1400,
            later: 22.0,
        }),
    ] {
        p.rising = rising;
        let tuning = p.tuning(d.class("ring").unwrap());
        let all = Tuning {
            skip_expensive: false,
            ..tuning.clone()
        };
        let run = |t: &Tuning| solve_with(&d, &p, t, Arc::new(Control::default())).unwrap();
        let (a, b) = (run(&tuning), run(&all));
        assert!(a.mdp.n_transitions() < b.mdp.n_transitions());
        assert!((a.cost() / b.cost() - 1.0).abs() < 1e-8);
        for (state, cost) in a.mdp.states.iter().zip(&a.values) {
            let other = b.values[b.mdp.index[state]];
            assert!((cost - other).abs() <= 1e-6 * other.max(1.0));
        }
    }
}

/// "All Elemental Resistances" has the tags of three catalysts.
#[test]
fn only_the_cheapest_of_equal_catalysts() {
    let d = data("");
    let methods = Methods {
        catalysts: true,
        ..NONE
    };
    let names = |others: &[(&str, u32)]| -> Vec<String> {
        let p = ring(others, methods, Detail::Fast);
        let class = d.class("ring").unwrap();
        let all = p.catalysts(&d, class).into_iter();
        all.map(|c| c.name.clone()).collect()
    };
    let price = |name: &str| d.prices.get(name).unwrap();
    let elemental = ["Esh's Catalyst", "Tul's Catalyst", "Xoph's Catalyst"];
    let mut found = names(&[("AllResistances", 68)]);
    found.retain(|c| c != "Flesh Catalyst");
    assert_eq!(found.len(), 1);
    assert!(elemental.iter().all(|c| price(&found[0]) <= price(c)));
    // They are not equal if one of the resistances is wanted, too.
    let found = names(&[("AllResistances", 68), ("FireResistance", 60)]);
    assert!(found.contains(&"Xoph's Catalyst".to_string()));
    assert_eq!(found.len(), 3);
}

/// Simplifications that hardly change the result.
#[test]
fn unwanted_mods_in_fewer_sets() {
    let d = data("");
    let catalysts = Methods {
        catalysts: true,
        ..NONE
    };
    let bones = Methods {
        desecration: true,
        ..NONE
    };
    let resistance = [("AllResistances", 68)];
    for (p, most) in [
        (ring(&resistance, catalysts, Detail::Fast), 0.002),
        (ring(&resistance, bones, Detail::Fine), 0.002),
    ] {
        let tuning = p.tuning(d.class("ring").unwrap());
        let exact = Tuning {
            split_by_side: false,
            prefix_sets: None,
            ..tuning.clone()
        };
        let run = |t: &Tuning| solve_with(&d, &p, t, Arc::new(Control::default())).unwrap();
        let (a, b) = (run(&tuning), run(&exact));
        assert!(a.mdp.states.len() < b.mdp.states.len());
        let error = a.cost() / b.cost() - 1.0;
        println!("{:?}: {:.3}%", p.detail, 100.0 * error);
        assert!(error.abs() < most, "{} vs {}", a.cost(), b.cost());
    }
}

/// If all mods of a line are needed, or if there are few combinations, every mod is told apart.
#[test]
fn small_targets_stay_exact() {
    let d = data("");
    for (suffixes, prefixes) in [((3, 3), (3, 3)), ((2, 3), (1, 1))] {
        let key = amulet(suffixes, prefixes, NONE).key(&d).unwrap();
        assert!(!key.contains(SIMILAR_RULE));
    }
}

#[test]
fn the_key_depends_on_what_matters() {
    let d = data("");
    let p = boots(NONE);
    let key = p.key(&d).unwrap();
    // The order of lines and mods does not matter.
    let mut q = p.clone();
    q.lines.reverse();
    q.lines[0].mods.reverse();
    assert_eq!(q.key(&d).unwrap(), key);
    // Prices of things the solver can't use don't matter, others do.
    let mut d2 = data("");
    d2.prices.set("Ancient Jawbone", 5.0);
    assert_eq!(p.key(&d2).unwrap(), key);
    d2.prices.set("Chaos Orb", 5.0);
    assert_ne!(p.key(&d2).unwrap(), key);
    for change in [
        Problem {
            base: None,
            base_price: 2.0,
            rising: None,
            ..p.clone()
        },
        Problem {
            ilvl: 83,
            ..p.clone()
        },
        Problem {
            detail: Detail::Fine,
            ..p.clone()
        },
        Problem {
            methods: Methods {
                desecration: true,
                ..NONE
            },
            ..p.clone()
        },
    ] {
        assert_ne!(change.key(&d).unwrap(), key);
    }
}

#[test]
fn impossible_targets_are_refused() {
    let d = data("");
    let ok = boots(NONE);
    ok.check(&d).unwrap();
    let with = |lines| {
        Problem {
            lines,
            ..ok.clone()
        }
        .check(&d)
    };
    assert!(with(vec![]).is_err());
    assert!(with(vec![line(2, &[("IncreasedLife", 60)])]).is_err());
    assert!(
        with(vec![line(
            1,
            &[("IncreasedLife", 60), ("FireResistance", 60)]
        )])
        .is_err()
    );
    assert!(
        with(vec![
            line(1, &[("IncreasedLife", 60)]),
            line(1, &[("IncreasedLife", 1)])
        ])
        .is_err()
    );
    let resistances = [
        ("FireResistance", 1),
        ("ColdResistance", 1),
        ("LightningResistance", 1),
        ("ChaosResistance", 1),
    ];
    // A fourth suffix needs Serle's Triumph.
    assert!(with(vec![line(4, &resistances)]).is_ok());
    assert!(with(vec![line(4, &resistances), line(1, &[("Strength", 1)])]).is_err());
    assert!(
        Problem {
            ilvl: 81,
            ..ok.clone()
        }
        .check(&d)
        .is_err(),
        "T1 resistances need item level 82"
    );
}

#[test]
fn impossible_special_targets_are_explained() {
    let d = data("");
    let chain = "Desecrated: Attacks Chain 1 additional times";
    let reload = "Desecrated: (17—25)% increased Reload speed";
    let essence = |name: &str| {
        d.class("crossbow")
            .unwrap()
            .pool
            .groups
            .iter()
            .find(|g| g.name.starts_with(name))
            .unwrap()
            .name
            .clone()
    };
    let (flames, ice, haste) = (
        essence("Perfect Essence of Flames"),
        essence("Perfect Essence of Ice"),
        essence("Perfect Essence of Haste"),
    );
    let all = Methods {
        essences: true,
        desecration: true,
        forgemarks: true,
        fracturing: false,
        rune: false,
        catalysts: false,
        lock: false,
        fluxes: false,
        aldur: false,
        extra_suffix: false,
    };
    let error = |methods, lines| {
        Problem {
            class: "crossbow".into(),
            ilvl: 82,
            base: None,
            base_price: 1.0,
            rising: None,
            lines,
            methods,
            detail: Detail::Fast,
        }
        .check(&d)
        .err()
        .unwrap_or_default()
    };
    let one = |f: &str| line(1, &[(f, 1)]);
    assert_eq!(error(all, vec![one(chain), one(&flames)]), "");
    assert_eq!(
        error(all, vec![line(1, &[(chain, 1), (reload, 1)]), one(&flames)]),
        ""
    );
    assert!(error(all, vec![one(chain), one(reload)]).contains("one desecrated"));
    assert!(
        error(
            all,
            vec![line(
                2,
                &[(chain, 1), (reload, 1), ("IncreasedAttackSpeed", 1)]
            )]
        )
        .is_empty()
    );
    assert!(error(all, vec![one(&flames), one(&ice)]).contains("one family"));
    assert!(error(all, vec![one(&flames), one(&haste)]).contains("Astrid"));
    assert_eq!(
        error(
            Methods { rune: true, ..all },
            vec![one(&flames), one(&haste), one("IncreasedAttackSpeed")]
        ),
        ""
    );
    assert!(
        error(
            Methods {
                essences: false,
                ..all
            },
            vec![one(&flames)]
        )
        .contains("Allow Essences")
    );
    assert!(
        error(
            Methods {
                desecration: false,
                ..all
            },
            vec![one(chain)]
        )
        .contains("Allow Desecration")
    );
}

/// Two essence-only mods, but only one of them is needed: the solver has to find a plan at all.
#[test]
fn an_alternative_essence_does_not_block_the_needed_one() {
    let d = data("");
    let level = "Perfect Essence of Battle: +3 to Level of all Attack Skills";
    let onslaught = "Perfect Essence of Haste: (20—25)% chance to gain Onslaught on Killing Hits with this Weapon";
    let methods = Methods {
        essences: true,
        desecration: true,
        forgemarks: true,
        ..NONE
    };
    let p = Problem {
        class: "crossbow".into(),
        ilvl: 82,
        base: None,
        base_price: 1.0,
        rising: None,
        lines: vec![
            line(1, &[(level, 1)]),
            line(1, &[(onslaught, 1), ("Dexterity", 1)]),
        ],
        methods,
        detail: Detail::Fast,
    };
    let cost = |p: &Problem| solve(&d, p, Arc::new(Control::default())).unwrap().cost();
    // The alternative can never be used, because the item has room for one crafted mod.
    let simple = Problem {
        lines: vec![line(1, &[(level, 1)]), line(1, &[("Dexterity", 1)])],
        ..p.clone()
    };
    assert!((cost(&p) / cost(&simple) - 1.0).abs() < 0.01);
}

/// Crimson Iron, Scarlet Hide and Vermilion Gold can't be used above item level 64.
#[test]
fn normal_forgemarks_need_a_low_item_level() {
    let d = data("");
    let methods = Methods {
        forgemarks: true,
        ..NONE
    };
    for (class, normal, greater, perfect) in [
        (
            "crossbow",
            "Crimson Iron",
            "Sanguine Iron",
            "Sovereign Iron",
        ),
        (
            "boots_str",
            "Scarlet Hide",
            "Incurable Hide",
            "Undying Hide",
        ),
        ("amulet", "Vermilion Gold", "Auric Gold", "Eternal Gold"),
    ] {
        for (ilvl, allowed) in [(64, true), (65, false), (82, false)] {
            let p = Problem {
                class: class.into(),
                ilvl,
                base: None,
                base_price: 1.0,
                rising: None,
                lines: vec![line(1, &[("Dexterity", 1)])],
                methods,
                detail: Detail::Fast,
            };
            let p = if class == "boots_str" {
                Problem {
                    lines: vec![line(1, &[("Strength", 1)])],
                    ..p
                }
            } else {
                p
            };
            let list = p.recipes(&d).unwrap();
            let used = |item: &str| list.iter().any(|r| r.items.iter().any(|i| i.item == item));
            assert_eq!(used(normal), allowed, "{normal} at item level {ilvl}");
            assert!(used(greater) && used(perfect));
        }
    }
}

#[test]
fn cost_of_a_recipe_is_the_sum_of_its_items() {
    let d = data("");
    let all = Methods {
        essences: true,
        desecration: true,
        forgemarks: true,
        fracturing: true,
        rune: true,
        catalysts: false,
        lock: false,
        fluxes: false,
        aldur: false,
        extra_suffix: false,
    };
    for p in [crossbow(T3, all), boots(all)] {
        let list = p.recipes(&d).unwrap();
        for r in &list {
            if !matches!(r.action.op, Op::Restart) {
                let sum: f64 = r
                    .items
                    .iter()
                    .map(|i| d.prices.get(&i.item).unwrap() * f64::from(i.count))
                    .sum();
                assert!((sum - r.action.cost).abs() < 1e-9, "{}", r.action.name);
            }
        }
        let mut names: Vec<&str> = list.iter().map(|r| r.action.name.as_str()).collect();
        names.sort_unstable();
        let n = names.len();
        names.dedup();
        assert_eq!(names.len(), n, "two actions have the same name");
    }
}

#[test]
fn vaal_orb_outcomes() {
    use poe_calc::finish::{VaalWish, vaal_adds_socket, vaal_chance};
    let d = data("");
    let chance = |class: &str, wish| vaal_chance(d.class(class).unwrap(), 82, wish);
    let one = VaalWish {
        enchantments: 1,
        ..VaalWish::default()
    };
    // 11 enchantments on crossbows, 10 on boots.
    assert!((chance("crossbow", one) - 0.25 / 11.0).abs() < 1e-12);
    assert!((chance("boots_str", one) - 0.25 / 10.0).abs() < 1e-12);
    let socket = VaalWish {
        socket: true,
        ..VaalWish::default()
    };
    assert_eq!(chance("crossbow", socket), 0.25);
    assert_eq!(chance("amulet", socket), 0.0);
    assert!(vaal_adds_socket(d.class("quarterstaff").unwrap()));
    assert!(!vaal_adds_socket(d.class("staff_fire").unwrap()));
    assert!(d.classes.iter().all(|c| !c.corruptions.is_empty()));
}

#[test]
fn labels_are_readable() {
    let db = ModData::open(&repo_db()).unwrap();
    let pool = |class: &str| ModPool::from_rows(&db.rows(class).unwrap()).unwrap();
    let label = |p: &ModPool, f: &str| group_label(&p.groups[p.group_index(f).unwrap()]);
    let b = pool("boots_str");
    assert_eq!(label(&b, "FireResistance"), "Fire Resistance");
    assert_eq!(label(&b, "MovementVelocity"), "increased Movement Speed");
    for f in ["boots_str", "crossbow", "quiver"] {
        for g in &pool(f).groups {
            println!(
                "{f:10} {:50} {}{}",
                g.name,
                group_label(g),
                if is_mixed_group(g) { "  (mixed)" } else { "" }
            );
        }
    }
}

/// Catalysts are only offered where they can enhance a wanted mod, and cost a full set each time.
#[test]
fn catalysts_for_amulets() {
    let on = Methods {
        catalysts: true,
        ..NONE
    };
    let amulet = |family: &str, methods| Problem {
        class: "amulet".into(),
        ilvl: 82,
        base: None,
        base_price: 1.0,
        rising: None,
        lines: vec![line(1, &[(family, 1)])],
        methods,
        detail: Detail::Fast,
    };
    let d = data("");
    let life = amulet("IncreasedLife", on);
    let recipes = life.recipes(&d).unwrap();
    let extra = recipes.len() - amulet("IncreasedLife", NONE).recipes(&d).unwrap().len();
    // 3 grades, 3 sides, 1 or 2 mods, 20% or 40% quality; the Essence of the Breach for any side.
    assert_eq!(extra, 36 + 3);
    let name = "Greater Exalt + 20% Flesh Catalyst + Catalysing Exaltation + Sinistral Exaltation";
    let r = recipes.iter().find(|r| r.action.name == name).unwrap();
    let p = |x| d.prices.get(x).unwrap();
    let cost = p("Greater Exalted Orb")
        + 16.0 * p("Flesh Catalyst")
        + p("Omen of Catalysing Exaltation")
        + p("Omen of Sinistral Exaltation");
    assert!((r.action.cost - cost).abs() < 1e-9);
    // Spirit has no tag, and crossbows take no catalysts: then the switch changes nothing.
    let n = |x: Problem| x.recipes(&d).unwrap().len();
    assert_eq!(n(amulet("BaseSpirit", on)), n(amulet("BaseSpirit", NONE)));
    let [a, b] = [on, NONE].map(|m| crossbow([1; 3], m).key(&d).unwrap());
    assert_eq!(a, b);
    assert!(!b.contains("catalysts"));
}

/// The numbers in `research/amulet_sample.md`: T1 life, T1 % life and T1 Spirit. With 20 catalysts per
/// 20% quality it was 73.4 Div instead of 71.9.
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
    assert_eq!(cost(true, Detail::Fast), 71.8);
    // Mods for two attributes, whose families this setting tracks. Solving it takes minutes.
    let mut p = problem(true, Detail::Fine);
    p.lines.truncate(1);
    assert!(
        p.build_model(&d, &p.tuning(d.class("amulet").unwrap()))
            .is_ok()
    );
}

/// Maximum quality from the base item, and from the Essence of the Breach.
#[test]
fn maximum_quality() {
    let mut d = data("");
    let base = |name: &str, max_quality| BaseItem {
        name: name.into(),
        level: 1,
        implicits: vec![],
        max_quality,
        max_prefixes: 3,
        max_suffixes: 3,
        rare_only: false,
        unsupported: None,
    };
    let amulet = d.classes.iter_mut().find(|c| c.id == "amulet").unwrap();
    amulet.bases = vec![base("Plain", 20), base("High", 40), base("Higher", 45)];
    let class = d.class("amulet").unwrap().clone();
    let problem = |families: &[(&str, u32)], base: Option<&str>, essences| Problem {
        class: "amulet".into(),
        ilvl: 82,
        base: base.map(String::from),
        base_price: 1.0,
        rising: None,
        lines: families.iter().map(|&f| line(1, &[f])).collect(),
        methods: Methods {
            catalysts: true,
            lock: false,
            essences,
            ..NONE
        },
        detail: Detail::Fast,
    };
    let life = [("IncreasedLife", 60), ("MaximumLifeIncreasePercent", 75)];
    let all = [life[0], life[1], ("BaseSpirit", 54)];
    let qualities = |p: &Problem| {
        let o = p.build_model(&d, &p.tuning(&class)).unwrap().options;
        o.catalysts
            .iter()
            .map(|c| (c.quality, c.factor))
            .collect::<Vec<_>>()
    };
    assert_eq!(qualities(&problem(&life, None, false)), [(20, 5.0)]);
    assert_eq!(
        qualities(&problem(&life, None, true)),
        [(20, 5.0), (40, 7.5)]
    );
    assert_eq!(
        qualities(&problem(&life, Some("High"), false)),
        [(20, 5.0), (40, 7.5)]
    );
    assert_eq!(
        qualities(&problem(&life, Some("High"), true)),
        [(20, 5.0), (40, 7.5), (50, 8.75)]
    );
    assert_eq!(
        qualities(&problem(&life, Some("Higher"), false)),
        [(20, 5.0), (40, 7.5), (45, 8.125)]
    );
    // Three wanted prefixes leave no room for the essence.
    assert_eq!(qualities(&problem(&all, None, true)), [(20, 5.0)]);
    let has_breach = |p: &Problem| {
        let r = p.recipes(&d).unwrap();
        r.iter()
            .any(|r| r.action.name.starts_with("Essence of the Breach"))
    };
    assert!(has_breach(&problem(&life, None, true)));
    assert!(!has_breach(&problem(&all, None, true)));

    // The key only holds what matters.
    let key = |p: Problem| p.key(&d).unwrap();
    let plain = key(problem(&life, None, true));
    assert_eq!(plain, key(problem(&life, Some("Plain"), true)));
    assert_ne!(plain, key(problem(&life, Some("High"), true)));
    let spirit = [("BaseSpirit", 54)];
    assert_eq!(
        key(problem(&spirit, None, true)),
        key(problem(&spirit, Some("High"), true))
    );
    assert!(problem(&life, Some("Unknown"), true).check(&d).is_err());

    // Three mana mods, one of them a prefix: the essence and the better base both pay off.
    let mana = [
        ("PercentDamageGoesToMana", 80),
        ("ManaRegeneration", 79),
        ("IncreasedMana", 82),
    ];
    let cost = |base, essences| {
        let p = problem(&mana, Some(base), essences);
        let tuning = Tuning {
            split_by_side: false,
            ..p.tuning(&class)
        };
        let s = solve_with(&d, &p, &tuning, Arc::new(Control::default())).unwrap();
        s.cost().round()
    };
    let all = [
        ("Plain", false),
        ("Plain", true),
        ("High", false),
        ("High", true),
    ];
    assert_eq!(
        all.map(|x| cost(x.0, x.1)),
        [9314.0, 8135.0, 8004.0, 7411.0]
    );
}

/// Bloodforged mods as targets: cost of the plain case, wrong targets, and what they do to the key.
#[test]
fn bloodforged_targets() {
    let d = data("");
    let problem = |class: &str, lines: &[Line], methods| Problem {
        class: class.into(),
        ilvl: 82,
        base: None,
        base_price: 1.0,
        rising: None,
        lines: lines.to_vec(),
        methods,
        detail: Detail::Fast,
    };
    let spellslinger = "Bloodforged: Grants Skill: Spellslinger";
    let cost = |p: &Problem| solve(&d, p, Arc::new(Control::default())).unwrap().cost();
    // One of the 6 mods of the Bloodvial of Rithva on amulets. Every try needs a new item with a
    // suffix: a Transmute, and an Augment if it gave a prefix.
    let vial = d.prices.get("Bloodvial of Rithva").unwrap();
    let plain = problem("amulet", &[line(1, &[(spellslinger, 1)])], NONE);
    let c = cost(&plain);
    assert!(c > 6.0 * (vial + 1.0) && c < 6.0 * (vial + 3.0), "{c}");
    // Only the Bloodvial that can give the mod is offered.
    let items = |p: &Problem| -> Vec<String> {
        let list = p.recipes(&d).unwrap();
        let all = list.iter().flat_map(|r| r.items.iter());
        all.map(|i| i.item.clone()).collect()
    };
    assert!(items(&plain).contains(&"Bloodvial of Rithva".to_string()));
    assert!(!items(&plain).contains(&"Bloodvial of Sevira".to_string()));
    let unleash = problem(
        "amulet",
        &[line(1, &[("Bloodforged: Grants Skill: Unleash", 1)])],
        NONE,
    );
    assert!(items(&unleash).contains(&"Bloodvial of Sevira".to_string()));
    let life = problem("amulet", &[line(1, &[("IncreasedLife", 60)])], NONE);
    assert!(!items(&life).iter().any(|i| i.contains("Bloodvial")));
    assert!(!life.key(&d).unwrap().contains("Bloodvial"));
    assert!(plain.key(&d).unwrap().contains("Bloodvial of Rithva: "));

    let two = [
        line(1, &[(spellslinger, 1)]),
        line(1, &[("Bloodforged: Warcries inflict Blind", 1)]),
    ];
    let error = problem("amulet", &two, NONE).check(&d).unwrap_err();
    assert!(error.contains("one bloodforged mod"), "{error}");
    let mut low = plain.clone();
    low.ilvl = 64;
    assert!(low.check(&d).unwrap_err().contains("item level"));

    // With Forgemarks, other targets and other special mods.
    let all = Methods {
        desecration: true,
        forgemarks: true,
        fracturing: true,
        ..NONE
    };
    let lines = [
        line(1, &[("IncreasedLife", 60)]),
        line(1, &[(spellslinger, 1)]),
    ];
    let with = cost(&problem("amulet", &lines, all));
    let without = cost(&problem("amulet", &lines, NONE));
    println!("life and Spellslinger: {with:.0} Ex, only orbs {without:.0} Ex");
    assert!(with <= without * (1.0 + 1e-6));
    let ice = "Bloodforged: Trigger Ice Fragments when you Hit a Frozen enemy";
    let lines = [line(1, &[("PhysicalDamage", 75)]), line(1, &[(ice, 1)])];
    println!(
        "crossbow: {:.0} Ex",
        cost(&problem("crossbow", &lines, all))
    );
}

/// Bases that allow more or fewer prefixes and suffixes.
#[test]
fn other_affix_limits() {
    let d = data("");
    let methods = Methods {
        essences: true,
        desecration: true,
        forgemarks: true,
        fracturing: true,
        ..NONE
    };
    let ring = |base: Option<&str>, families: &[(&str, u32)]| Problem {
        class: "ring".into(),
        ilvl: 82,
        base: base.map(String::from),
        base_price: 1.0,
        rising: None,
        lines: families.iter().map(|&f| line(1, &[f])).collect(),
        methods,
        detail: Detail::Fast,
    };
    let life = ("IncreasedLife", 38);
    let mana = ("IncreasedMana", 60);
    let fire = ("FireResistance", 60);
    let cold = ("ColdResistance", 60);
    let cost = |base, families: &[(&str, u32)]| {
        let s = solve(&d, &ring(base, families), Arc::new(Control::default())).unwrap();
        s.cost()
    };
    // More room on the wanted side makes the item cheaper.
    let prefixes = [life, mana];
    let costs = ["Gloam Ring", "Dusk Ring", "Penumbra Ring"].map(|b| cost(Some(b), &prefixes));
    println!("two prefixes: {costs:.1?}");
    assert!(costs.is_sorted_by(|a, b| a > b));
    // These rings are always Rare: each start is a bought one with 4 random mods.
    for base_price in [1.0, 10_000.0] {
        let p = Problem {
            base_price,
            rising: None,
            ..ring(Some("Penumbra Ring"), &prefixes)
        };
        let s = solve(&d, &p, Arc::new(Control::default())).unwrap();
        let rarity = |i: usize| s.mdp.states[i].rarity;
        assert!((0..s.mdp.states.len()).all(|i| rarity(i) != poe_calc::model::Rarity::Magic));
        let start = &s.mdp.choices[s.mdp.start];
        assert_eq!(start.len(), 1 + 1); // and the pointless Restart
        let first = &start[s.policy[s.mdp.start]];
        assert_eq!(s.recipes[first.action].action.name, BUY_RARE);
        for &n in &s.mdp.next_state[first.start..first.end] {
            assert_eq!(s.model.total_mods(&s.mdp.states[n as usize]), 4);
        }
        let o = &poe_calc::solution::Solution::new(&s, &d, 0.0)
            .unwrap()
            .header
            .overview;
        assert!((o.expected - s.cost() - base_price).abs() < 1e-6);
        let of = |name| o.shopping.iter().find(|p| p.item == name).map(|p| p.count);
        assert_eq!(of(BASE_ITEM), None);
        let bases = of(RARE_BASE_ITEM).unwrap();
        println!(
            "base {base_price} Ex: {:.1} Ex, {bases:.2} bases",
            o.expected
        );
        // An expensive one is worth repairing.
        assert!(bases >= 1.0 && (base_price < 100.0 || bases < 1.1));
    }

    // A bloodforged mod takes the only suffix, or one of several on a base that can start as Normal.
    for base in ["Penumbra Amulet", "Twisted Amulet"] {
        let spellslinger = ("Bloodforged: Grants Skill: Spellslinger", 1);
        let p = Problem {
            class: "amulet".into(),
            ..ring(Some(base), &[life, spellslinger])
        };
        let s = solve(&d, &p, Arc::new(Control::default())).unwrap();
        println!("{base} with Spellslinger: {:.0}", s.cost());
        let sim = s.mdp.simulate(&s.policy, 20_000, 50_000_000, 5);
        assert!((sim.mean / s.cost() - 1.0).abs() < 0.05);
    }

    // The limits belong to the target check and the key.
    let check = |base, families: &[(&str, u32)]| ring(base, families).check(&d);
    assert!(check(None, &[fire, cold]).is_ok());
    let e = check(Some("Penumbra Ring"), &[fire, cold]).unwrap_err();
    assert_eq!(
        e,
        poe_calc::tr!(
            "error.no_room",
            needed = 2,
            side = poe_calc::tr!("common.suffixes"),
            room = 1
        )
    );
    let key = |base| ring(base, &prefixes).key(&d).unwrap();
    assert_eq!(key(None), key(Some("Iron Ring")));
    let amulet = |base: &str| Problem {
        class: "amulet".into(),
        ..ring(Some(base), &prefixes)
    };
    let amulet = |base| amulet(base).key(&d).unwrap();
    assert_ne!(amulet("Distorted Amulet"), amulet("Amber Amulet"));
    assert_ne!(amulet("Distorted Amulet"), amulet("Twisted Amulet"));
    assert_ne!(key(None), key(Some("Penumbra Ring")));
    assert_ne!(key(Some("Dusk Ring")), key(Some("Penumbra Ring")));
}

fn target(class: &str, methods: Methods, lines: Vec<Line>) -> Problem {
    Problem {
        class: class.into(),
        ilvl: 82,
        base: None,
        base_price: 1.0,
        rising: None,
        lines,
        methods,
        detail: Detail::Fast,
    }
}

fn cost(d: &GameData, p: &Problem) -> f64 {
    solve(d, p, Arc::new(Control::default())).unwrap().cost()
}

/// The conversions are those of the game's data (PoE2DB, "Mod Equivalencies").
#[test]
fn what_turns_into_what() {
    let d = data("");
    let conversions = |class: &str, element: usize| -> Vec<(String, String, Vec<usize>)> {
        let c = d.class(class).unwrap();
        let name = |g: usize| c.pool.groups[g].name.clone();
        let all = c.conversions[element].iter();
        all.map(|x| (name(x.from), name(x.to), x.tiers.clone()))
            .collect()
    };
    let has = |class: &str, element: usize, from: &str, to: &str, tiers: &[usize]| {
        let wanted = (from.to_string(), to.to_string(), tiers.to_vec());
        assert!(conversions(class, element).contains(&wanted), "{wanted:?}");
    };
    let same: Vec<usize> = (0..8).collect();
    has("ring", 0, "ColdResistance", "FireResistance", &same);
    // Fire resistance has 8 tiers, chaos resistance 6.
    let chaos = [0, 1, 2, 3, 3, 4, 4, 5];
    has("ring", 3, "FireResistance", "ChaosResistance", &chaos);
    let hybrid = "Desecrated: +(13—17)% to Cold and Chaos Resistances";
    has("ring", 3, hybrid, "ChaosResistance", &[5]);
    let same: Vec<usize> = (0..10).collect();
    has("crossbow", 1, "FireDamage", "ColdDamage", &same);
    has("crossbow", 3, "FireDamage", ADDED_CHAOS, &same);
    let same: Vec<usize> = (0..5).collect();
    has(
        "wand",
        2,
        "FreezeDamageIncrease",
        "ShockChanceIncrease",
        &same,
    );
    // Nothing turns chaos into another element, and "all elemental" mods stay as they are.
    for element in 0..4 {
        for (from, ..) in conversions("ring", element) {
            assert!(!["ChaosResistance", "AllResistances"].contains(&from.as_str()));
        }
    }
}

const ADDED_CHAOS: &str = "Transformed: Adds to Chaos damage";

#[test]
fn fluxes_make_resistances_cheaper() {
    let d = data("");
    let fluxes = Methods {
        fluxes: true,
        ..NONE
    };
    let ring = |methods| {
        let chaos = line(1, &[("ChaosResistance", 68)]);
        target(
            "ring",
            methods,
            vec![chaos, line(1, &[("FireResistance", 71)])],
        )
    };
    let [with, without] = [fluxes, NONE].map(|m| cost(&d, &ring(m)));
    assert!(with < 0.5 * without, "{with} {without}");
    // Without a resistance in the target, the method changes neither the result nor the key.
    let life = |methods| target("ring", methods, vec![line(1, &[("IncreasedLife", 46)])]);
    assert_eq!(life(fluxes).key(&d), life(NONE).key(&d));
    assert_ne!(ring(fluxes).key(&d), ring(NONE).key(&d));
    // A flux that would hit another wanted mod as well is not offered while that is on the item.
    let hybrid = "Desecrated: +(13—17)% to Cold and Chaos Resistances";
    let mut p = ring(Methods {
        desecration: true,
        ..fluxes
    });
    p.lines = vec![line(1, &[("FireResistance", 71)]), line(1, &[(hybrid, 1)])];
    let recipes = p.recipes(&d).unwrap();
    let hybrid = d.class("ring").unwrap().pool.group_index(hybrid).unwrap();
    let blazing = recipes.iter().find(|r| r.action.name == "Blazing Flux");
    match &blazing.expect("Blazing Flux").action.op {
        Op::Flux { not_with, .. } => assert!(not_with.contains(&hybrid)),
        op => panic!("{op:?}"),
    }
}

/// A rune of Aldur as the last step: any elements in, copies of one element out.
#[test]
fn runes_of_aldur() {
    let d = data("");
    let aldur = Methods {
        aldur: true,
        ..NONE
    };
    let speed = || line(1, &[("IncreasedAttackSpeed", 22)]);
    let any = [
        ("FireDamage", 60),
        ("ColdDamage", 60),
        ("LightningDamage", 60),
    ];
    let three = target("crossbow", NONE, vec![line(3, &any), speed()]);
    let copies = |family: &str| target("crossbow", aldur, vec![line(3, &[(family, 60)]), speed()]);
    let natural = cost(&d, &three);
    for (family, rune) in [
        ("ColdDamage", "Breath of Aldur"),
        (ADDED_CHAOS, "Betrayal of Aldur"),
    ] {
        let p = copies(family);
        let rune = d.prices.get(rune).unwrap();
        let c = cost(&d, &p);
        assert!(
            (c - natural - rune).abs() < 0.01 * natural,
            "{family}: {c} {natural}"
        );
    }
    // Only on weapons, and only if the method is allowed.
    let mut p = copies("ColdDamage");
    p.methods = NONE;
    assert!(p.check(&d).is_err());
    p.lines = vec![line(1, &[(ADDED_CHAOS, 60)])];
    assert!(p.check(&d).unwrap_err().contains("Betrayal"));
    let all = d.classes.iter();
    let transformed = all.filter(|c| c.pool.groups.iter().any(|g| g.name.starts_with("Transf")));
    assert!(transformed.clone().count() > 20);
    assert!(transformed.clone().all(|c| c.category.ends_with("Weapons")));
}

/// Mods of Thrud's Might and the like: each rune only brings its own.
#[test]
fn runes_that_add_modifiers() {
    let d = data("");
    let with = |c: &str| d.class(c).unwrap().pool_runes.clone();
    assert_eq!(with("bow"), ["Thrud's Might"]);
    assert_eq!(with("body_armour_int"), ["Medved's Tending"]);
    assert_eq!(with("gloves_str"), ["Kolr's Hunt", "Katla's Gloom"]);
    assert_eq!(with("boots_dex"), ["Uhtred's Sidereus"]);
    assert_eq!(with("helmet_dex_int"), ["Vorana's Carnage"]);
    for class in ["ring", "quiver", "focus", "shield_str"] {
        assert!(with(class).is_empty());
    }
    let kolr = "Kolr's Hunt: Surpassing chance to fire an additional Projectile";
    let katla = "Katla's Gloom: increased Exposure Effect";
    let gloves = |mods: &[&str]| {
        let lines = mods.iter().map(|m| line(1, &[(m, 45)])).collect();
        target("gloves_dex", NONE, lines)
    };
    for (family, rune) in [(kolr, "Kolr's Hunt"), (katla, "Katla's Gloom")] {
        let p = gloves(&[family]);
        let names = p.recipes(&d).unwrap().into_iter().map(|r| r.action.name);
        let runes: Vec<String> = names.filter(|n| with("gloves_dex").contains(n)).collect();
        assert_eq!(runes, [rune]);
        // The rune is paid once per item that is started.
        assert!(cost(&d, &p) > d.prices.get(rune).unwrap());
    }
    let err = gloves(&[kolr, katla]).check(&d).unwrap_err();
    assert!(err.contains("2 different runes"), "{err}");
    // The key has the mods of the rune, but only if one is wanted.
    assert!(gloves(&[kolr]).key(&d).unwrap().contains("Kolr's Hunt: "));
    assert!(!gloves(&[kolr]).key(&d).unwrap().contains("Katla's Gloom: "));
    assert!(!gloves(&["IncreasedLife"]).key(&d).unwrap().contains("Hunt"));
}

#[test]
fn a_fourth_suffix() {
    let d = data("");
    let four = vec![
        line(1, &[("Strength", 1)]),
        line(
            3,
            &[
                ("FireResistance", 1),
                ("ColdResistance", 1),
                ("LightningResistance", 1),
            ],
        ),
    ];
    let p = target("boots_str", NONE, four.clone());
    let recipes = p.recipes(&d).unwrap();
    assert!(recipes.iter().any(|r| r.action.name == "Serle's Triumph"));
    assert!(cost(&d, &p) > d.prices.get("Serle's Triumph").unwrap());
    // Rings have no sockets.
    let err = target("ring", NONE, four).check(&d).unwrap_err();
    assert!(err.contains("suffixes"), "{err}");
}

fn solved(p: &Problem) -> Solved {
    solve(&data(""), p, Arc::new(Control::default())).unwrap()
}

fn uses(s: &Solved, currency: &str) -> bool {
    s.recipes
        .iter()
        .any(|r| r.items.iter().any(|i| i.item == currency))
}

/// An essence can be used at any item level and always gives the mod it names (tested by Ben).
#[test]
fn essences_work_at_any_item_level() {
    let recouped = |level| line(1, &[("DamageTakenGainedAsLife", level)]);
    let mut p = Problem {
        class: "amulet".into(),
        ilvl: 65,
        lines: vec![line(1, &[("IncreasedLife", 60)]), recouped(68)],
        ..crossbow(T3, NONE)
    };
    // The mod can't roll below item level 68, but the Essence of Hysteria gives it.
    assert_eq!(p.min_ilvl(data("").class("amulet").unwrap()), 60);
    let s = solved(&p);
    assert!(s.cost().is_finite() && uses(&s, "Essence of Hysteria"));
    p.methods.desecration = true;
    solved(&p);
    // Nothing gives the best tier.
    p.lines[1] = recouped(79);
    assert!(p.check(&data("")).unwrap_err().contains("item level"));
    p.lines[1] = recouped(68);
    p.methods.essences = false;
    assert!(p.check(&data("")).unwrap_err().contains("item level"));
    // It takes the place of the only crafted mod, like one that only an essence gives.
    p.methods.essences = true;
    p.lines.push(line(
        1,
        &[("Essence of the Breach: +20% to Maximum Quality", 0)],
    ));
    assert!(
        p.check(&data(""))
            .unwrap_err()
            .contains("one mod from an essence")
    );
    // The same for a mod that nothing else gives, on every base.
    p.class = "two_hand_mace".into();
    let family = "Perfect Essence of Flames: Gain (25—33)% of Damage as Extra Fire Damage";
    p.lines = vec![line(1, &[(family, 72)])];
    assert!(uses(&solved(&p), "Perfect Essence of Flames"));
}

#[test]
fn alloys_work_like_perfect_essences() {
    let d = data("");
    let mut alloys = 0;
    for class in &d.classes {
        for e in class.essences.iter().filter(|e| is_alloy(&e.currency)) {
            assert!(e.perfect && d.prices.get(&e.currency).is_ok());
            alloys += 1;
        }
    }
    assert!(alloys > 200, "{alloys}");
    let family = "The Runebinder's Alloy: +2 to Ballista Totem Limit";
    let p = Problem {
        lines: vec![line(1, &[("PhysicalDamage", 54)]), line(1, &[(family, 65)])],
        ..crossbow(T3, NONE)
    };
    let s = solved(&p);
    assert!(uses(&s, "The Runebinder's Alloy"));
    assert!(uses(&s, "Omen of Dextral Crystallisation"));
}

/// Every essence is linked to a mod with its own text and side.
#[test]
fn essences_give_the_mod_they_name() {
    let db = ModData::open(&repo_db()).unwrap();
    // PoE2DB names all three defences on bases that only have armour.
    let plain = |s: &str| {
        s.replace(", Evasion and Energy Shield", "")
            .replace('\n', ", ")
    };
    let (d, mut n) = (data(""), 0);
    for class in &d.classes {
        let rows = db.rows(&class.id).unwrap();
        for e in &class.essences {
            let g = &class.pool.groups[e.group];
            let t = &g.tiers[e.tier];
            let named = rows.iter().any(|r| {
                r.name == e.currency
                    && plain(&r.stat) == plain(&t.stat)
                    && r.side().unwrap() == g.side
            });
            assert!(named, "{}: {} gives {}", class.id, e.currency, t.stat);
            // A mod that also rolls is not listed a second time.
            let twice = |x: &poe_calc::data::Group| {
                x.source == Source::Normal
                    && x.side == g.side
                    && x.families == g.families
                    && x.tiers.iter().any(|y| y.stat == t.stat)
            };
            assert!(g.source == Source::Normal || !class.pool.groups.iter().any(twice));
            n += 1;
        }
    }
    println!("{n} essences");
}

#[test]
fn catalysts_give_more_than_one_percent() {
    assert_eq!([20, 40, 50].map(catalyst_count), [16, 32, 40]);
}

/// The bases that a player can choose from without solving again.
#[test]
fn equal_bases_share_the_solution() {
    let d = data("");
    let boots = boots(Methods::default());
    let all = boots.equal_bases(&d).unwrap();
    let class = d.class("boots_str").unwrap();
    println!("{} of {} boots", all.len(), class.bases.len());
    assert!(all.contains(&None) && all.len() > 2);
    let key = boots.key(&d).unwrap();
    for base in all {
        assert_eq!(
            Problem {
                base,
                ..boots.clone()
            }
            .key(&d)
            .unwrap(),
            key
        );
    }
    // Other limits for its mods.
    let ring = |base: &str| Problem {
        class: "ring".into(),
        base: Some(base.into()),
        lines: vec![line(1, &[("IncreasedLife", 1)])],
        ..quiver(Methods::default())
    };
    let ordinary = ring("Sapphire Ring").equal_bases(&d).unwrap();
    assert!(ordinary.contains(&None) && ordinary.contains(&Some("Ruby Ring".into())));
    assert!(!ordinary.contains(&Some("Penumbra Ring".into())));
    let special = ring("Penumbra Ring").equal_bases(&d).unwrap();
    assert!(special.contains(&Some("Penumbra Ring".into())) && !special.contains(&None));
}
