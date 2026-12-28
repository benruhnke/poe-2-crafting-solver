//! "Any k of n" requirements, interchangeable targets, Perfect Essences, the one-crafted-mod rule
//! and reveals on a side without desecration-only mods (added for the strength boots sample).

use poe_calc::data::{ModPool, Side};
use poe_calc::model::*;
use poe_calc::solve::Mdp;

const POOL: &str = "side\tfamily\tlevel\tweight\tname\tstat\n\
    prefix\tSpeed\t1\t100\ts1\tx\n\
    prefix\tSpeed\t65\t100\ts2\tx\n\
    prefix\tA\t1\t100\ta1\tx\n\
    prefix\tA\t50\t100\ta2\tx\n\
    prefix\tB\t1\t100\tb1\tx\n\
    prefix\tB\t50\t100\tb2\tx\n\
    prefix\tC\t1\t100\tc1\tx\n\
    prefix\tC\t50\t100\tc2\tx\n\
    prefix\tJunk\t1\t300\tj1\tx\n\
    suffix\tS\t1\t300\tq1\tx\n\
    suffix\tT\t1\t200\tr1\tx\n";

const SPEED: usize = 0;

/// Speed (level 65) and any 2 of A, B, C (level 50).
fn model(symmetric: bool) -> Model {
    let pool = ModPool::from_tsv(POOL).unwrap();
    let targets = [("Speed", 65), ("A", 50), ("B", 50), ("C", 50)]
        .iter()
        .map(|(g, l)| TargetMod {
            group: pool.group_index(g).unwrap(),
            min_level: *l,
            label: g.to_string(),
        })
        .collect();
    let options = ModelOptions {
        lump_suffix_junk: false,
        lump_prefix_junk: false,
        exclusive_prefix: [0; 3],
        exclusive_suffix: [1; 3],
        exclusive_weight: 1000.0,
        level_cuts: vec![],
        catalysts: vec![],
        split_by_side: false,
        prefix_sets: None,
        max_quality: 20,
        max_affixes: NORMAL_AFFIXES,
        jewel: false,
    };
    let m = Model::new(pool, 82, targets, options)
        .with_requirements(vec![
            Requirement {
                members: vec![0],
                count: 1,
            },
            Requirement {
                members: vec![1, 2, 3],
                count: 2,
            },
        ])
        .unwrap();
    if symmetric {
        m.with_interchangeable(vec![1, 2, 3]).unwrap()
    } else {
        m
    }
}

fn rare(m: &Model, tgt: [u8; 4]) -> State {
    let mut s = m.start();
    s.rarity = Rarity::Rare;
    s.tgt = tgt.to_vec().into();
    s
}

fn essence(m: &Model, side: Option<Side>) -> Op {
    Op::PerfectEssence {
        group: m.targets[SPEED].group,
        or: None,
        level: 65,
        side,
    }
}

#[test]
fn success_needs_two_of_three() {
    let m = model(false);
    assert!(!m.is_success(&rare(&m, [GOOD, GOOD, ABSENT, BAD])));
    assert!(!m.is_success(&rare(&m, [ABSENT, GOOD, GOOD, GOOD])));
    assert!(m.is_success(&rare(&m, [GOOD, GOOD, ABSENT, GOOD])));
}

#[test]
fn fractured_misses_are_dead_when_no_slot_is_spare() {
    let m = model(false);
    let mut s = rare(&m, [ABSENT, BAD, GOOD, ABSENT]);
    s.frac = m.encode_fractured(Fractured::Target(1)); // bad A blocks one of the 3 needed prefix slots
    assert!(m.is_dead(&s));
    s.frac = m.encode_fractured(Fractured::Target(2));
    assert!(!m.is_dead(&s));
    // A fractured junk suffix is harmless: no suffix is needed.
    let suffix = m
        .classes
        .iter()
        .position(|c| c.side == Side::Suffix)
        .unwrap();
    s.junk[suffix] = 1;
    s.frac = m.encode_fractured(Fractured::Class(suffix));
    assert!(!m.is_dead(&s));
}

#[test]
fn bad_requirements_are_rejected() {
    let build = |reqs| {
        let pool = ModPool::from_tsv(POOL).unwrap();
        let targets = ["A", "S"]
            .iter()
            .map(|g| TargetMod {
                group: pool.group_index(g).unwrap(),
                min_level: 1,
                label: g.to_string(),
            })
            .collect();
        let options = ModelOptions {
            lump_suffix_junk: false,
            lump_prefix_junk: false,
            exclusive_prefix: [0; 3],
            exclusive_suffix: [0; 3],
            exclusive_weight: 1000.0,
            level_cuts: vec![],
            catalysts: vec![],
            split_by_side: false,
            prefix_sets: None,
            max_quality: 20,
            max_affixes: NORMAL_AFFIXES,
            jewel: false,
        };
        Model::new(pool, 82, targets, options).with_requirements(reqs)
    };
    assert!(
        build(vec![Requirement {
            members: vec![0, 1],
            count: 1
        }])
        .is_err()
    ); // mixed sides
    assert!(
        build(vec![Requirement {
            members: vec![0],
            count: 1
        }])
        .is_err()
    ); // target 1 missing
    assert!(
        build(vec![
            Requirement {
                members: vec![0],
                count: 2
            },
            Requirement {
                members: vec![1],
                count: 1
            }
        ])
        .is_err()
    );
}

#[test]
fn perfect_essence_removes_from_its_own_side_when_full() {
    let m = model(false);
    let mut s = rare(&m, [ABSENT, GOOD, GOOD, GOOD]);
    let suffix = m
        .classes
        .iter()
        .position(|c| c.side == Side::Suffix)
        .unwrap();
    s.junk[suffix] = 1;
    s.hist[1] = 1;
    // Three good prefixes: whichever goes, speed + 2 of 3 remain.
    let d = m.apply(&s, &essence(&m, None)).unwrap();
    assert_eq!(d.len(), 3);
    assert!(
        d.iter()
            .all(|(x, p)| (p - 1.0 / 3.0).abs() < 1e-12 && m.is_success(x) && x.junk[suffix] == 1)
    );
    assert!(m.apply(&s, &essence(&m, Some(Side::Suffix))).is_none());
    // With an open prefix the removal is uniform over all mods, unless an omen restricts it.
    s.tgt[3] = ABSENT;
    let lost_suffix = |d: Dist| {
        d.iter()
            .filter(|(x, _)| x.junk[suffix] == 0)
            .map(|x| x.1)
            .sum::<f64>()
    };
    assert!((lost_suffix(m.apply(&s, &essence(&m, None)).unwrap()) - 1.0 / 3.0).abs() < 1e-12);
    assert!(
        (lost_suffix(m.apply(&s, &essence(&m, Some(Side::Suffix))).unwrap()) - 1.0).abs() < 1e-12
    );
    // Refused if the item already has a mod of that group.
    assert!(
        m.apply(&rare(&m, [BAD, GOOD, ABSENT, ABSENT]), &essence(&m, None))
            .is_none()
    );
}

#[test]
fn only_one_crafted_mod() {
    let abyss = Op::EssenceOfAbyss { side: None };
    for limited in [false, true] {
        let m = if limited {
            model(false)
        } else {
            model(false).without_crafted_limit()
        };
        let start = rare(&m, [ABSENT, GOOD, GOOD, GOOD]);
        let made = m.apply(&start, &essence(&m, None)).unwrap()[0].0.clone();
        assert_eq!(m.apply(&made, &abyss).is_none(), limited);
        let marked = m.apply(&start, &abyss).unwrap()[0].0.clone();
        assert_eq!(m.apply(&marked, &essence(&m, None)).is_none(), limited);
        // Removing the crafted mod lifts the block; desecrating the Mark does too.
        for (x, _) in m
            .apply(
                &made,
                &Op::Annul {
                    side: None,
                    desecrated_only: false,
                },
            )
            .unwrap()
        {
            assert_eq!(
                m.apply(&x, &abyss).is_some(),
                !limited || x.tgt[SPEED] == ABSENT
            );
        }
        for (x, _) in m
            .apply(
                &marked,
                &Op::Desecrate {
                    min_level: 0,
                    side: None,
                    echoes: false,
                    lich: None,
                },
            )
            .unwrap()
        {
            assert_eq!(
                m.apply(&x, &essence(&m, None)).is_some(),
                x.tgt[SPEED] == ABSENT
            );
        }
    }
}

#[test]
fn reveal_without_exclusives_takes_a_regular_mod() {
    let m = model(false);
    let s = rare(&m, [ABSENT; 4]);
    let op = Op::Desecrate {
        min_level: 0,
        side: Some(Side::Prefix),
        echoes: false,
        lich: None,
    };
    let d = m.apply(&s, &op).unwrap();
    assert!((d.iter().map(|x| x.1).sum::<f64>() - 1.0).abs() < 1e-12);
    for (x, _) in &d {
        assert_eq!(m.count(x, Side::Prefix), 1);
        assert!(matches!(m.abyss(x), Abyss::Target(_) | Abyss::Class(_)));
    }
    // A Lich omen needs a mod of that Lich on the side.
    assert!(
        m.apply(
            &s,
            &Op::Desecrate {
                min_level: 0,
                side: Some(Side::Prefix),
                echoes: false,
                lich: Some(0)
            }
        )
        .is_none()
    );
}

/// Expected cost of the best strategy, with reveal picks by value if asked.
fn best_cost(mut m: Model, by_value: bool) -> f64 {
    let act = |name: &str, op: Op, cost: f64| Action {
        name: name.into(),
        op,
        cost,
    };
    let mut actions = vec![
        act("Alchemy", Op::Alchemy, 1.0),
        act("Restart", Op::Restart, 1.0),
        act(
            "Exalt",
            Op::Exalt {
                filter: LevelFilter::NONE,
                side: None,
                count: 1,
            },
            1.0,
        ),
        act(
            "Annul",
            Op::Annul {
                side: None,
                desecrated_only: false,
            },
            3.0,
        ),
        act(
            "Abyss",
            Op::EssenceOfAbyss {
                side: Some(Side::Prefix),
            },
            2.0,
        ),
        act("Fracture", Op::Fracture, 5.0),
        act(
            "Reforge 1",
            Op::Reforge {
                prefix: Marks {
                    count: 1,
                    min_level: 0,
                },
                suffix: Marks::NONE,
                bloodmark: vec![],
            },
            2.0,
        ),
        act(
            "Reforge 2+1",
            Op::Reforge {
                prefix: Marks {
                    count: 2,
                    min_level: 35,
                },
                suffix: Marks {
                    count: 1,
                    min_level: 0,
                },
                bloodmark: vec![],
            },
            4.0,
        ),
        act("Hysteria", essence(&m, Some(Side::Prefix)), 4.0),
    ];
    for echoes in [false, true] {
        actions.push(act(
            "Bone",
            Op::Desecrate {
                min_level: 0,
                side: None,
                echoes,
                lich: None,
            },
            if echoes { 6.0 } else { 3.0 },
        ));
    }
    if by_value {
        m = m.with_explored_picks();
    }
    let solve = |m: &Model| {
        let mdp = Mdp::build(m, &actions);
        let init = mdp
            .policy_from_rule(|s| {
                if s.rarity == Rarity::Normal {
                    "Alchemy"
                } else {
                    "Restart"
                }
            })
            .unwrap();
        let (_, v, _) = mdp.optimize(init).unwrap();
        (
            v[mdp.start],
            mdp.states.iter().cloned().zip(v.iter().copied()).collect(),
        )
    };
    let (mut cost, mut values) = solve(&m);
    if by_value {
        for _ in 0..5 {
            m.set_pick_values(values);
            (cost, values) = solve(&m);
        }
    }
    cost
}

#[test]
fn merging_interchangeable_targets_is_exact() {
    let (a, b) = (best_cost(model(false), true), best_cost(model(true), true));
    assert!((a - b).abs() / a < 1e-6, "{a} vs {b}");
}

#[test]
fn merging_dead_states_is_exact() {
    // Needs 3 prefixes, so any fractured junk prefix is fatal.
    assert!(model(true).with_merged_dead_states().is_ok());
    let (a, b) = (
        best_cost(model(true), false),
        best_cost(model(true).with_merged_dead_states().unwrap(), false),
    );
    assert!((a - b).abs() / a < 1e-6, "{a} vs {b}");
}

#[test]
fn picking_by_value_is_never_worse() {
    let (rule, value) = (best_cost(model(true), false), best_cost(model(true), true));
    assert!(value <= rule * (1.0 + 1e-6), "{value} vs {rule}");
}

/// The rune lifts the limit: the second crafted mod is allowed, and it stays allowed after a removal.
#[test]
fn rune_allows_a_second_crafted_mod() {
    let abyss = Op::EssenceOfAbyss { side: None };
    let m = model(false);
    let start = rare(&m, [ABSENT, GOOD, GOOD, GOOD]);
    assert!(m.apply(&start, &Op::CraftedRune).is_none()); // only offered once it is needed
    let one = |s: &State, op: &Op| m.apply(s, op).unwrap()[0].0.clone();
    let made = one(&start, &essence(&m, None));
    let runed = one(&made, &Op::CraftedRune);
    assert!(m.apply(&runed, &Op::CraftedRune).is_none());
    assert!(m.apply(&runed, &abyss).is_some());
    let marked = one(&one(&start, &abyss), &Op::CraftedRune);
    let both = one(&marked, &essence(&m, None));
    assert_eq!((both.crafted, both.tgt[SPEED]), (TWO_CRAFTED, GOOD));
    for (x, _) in m
        .apply(
            &runed,
            &Op::Annul {
                side: None,
                desecrated_only: false,
            },
        )
        .unwrap()
    {
        assert_eq!(x.crafted, TWO_CRAFTED);
    }
}
