//! What keeps the model small, and how little it changes the cost.

use super::*;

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
        open: [0; 2],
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
