//! Slots that must stay open on the finished item.

use super::*;
use poe_calc::data::Side;
use poe_calc::model::{NORMAL_AFFIXES, Rarity};

const SIDES: [Side; 2] = [Side::Prefix, Side::Suffix];

fn open(p: &Problem, open: [usize; 2]) -> Problem {
    Problem { open, ..p.clone() }
}

fn life_boots(methods: Methods) -> Problem {
    target(
        "boots_str",
        methods,
        vec![line(1, &[("IncreasedLife", 60)])],
    )
}

#[test]
fn finished_items_have_the_open_slots() {
    let methods = Methods {
        essences: true,
        desecration: true,
        forgemarks: true,
        ..NONE
    };
    for wanted in [[1, 0], [0, 2], [2, 3]] {
        let s = solved(&open(&life_boots(methods), wanted));
        let mut finished = 0;
        for (state, &end) in s.mdp.states.iter().zip(&s.mdp.terminal) {
            let met = state.tgt[0] == poe_calc::model::GOOD
                && SIDES.iter().all(|&x| {
                    let i = x as usize;
                    s.model.count(state, x) + wanted[i] <= NORMAL_AFFIXES[i]
                });
            assert_eq!(end, met, "{state:?}");
            finished += usize::from(end && state.rarity == Rarity::Rare);
        }
        assert!(finished > 0);
    }
}

#[test]
fn open_slots_cost_more() {
    let p = life_boots(NONE);
    let d = data("");
    let costs = [[0, 0], [1, 0], [2, 0], [2, 1], [2, 2], [2, 3]].map(|o| cost(&d, &open(&p, o)));
    println!("{costs:.2?}");
    assert!(costs.is_sorted_by(|a, b| *a <= b + 1e-3));
    assert!(costs[5] > costs[0]);
}

/// A base that is always Rare comes with 4 mods, so some have to be removed.
#[test]
fn rare_bases_can_be_emptied() {
    let ring = Problem {
        class: "ring".into(),
        base: Some("Penumbra Ring".into()),
        lines: vec![line(1, &[("IncreasedLife", 38)])],
        ..open(&life_boots(NONE), [3, 1])
    };
    let s = solved(&ring);
    println!("{:.1}", s.cost());
    assert!(uses(&s, "Orb of Annulment"));
}

#[test]
fn only_what_fits_is_accepted() {
    let d = data("");
    let p = life_boots(NONE);
    assert!(open(&p, [2, 3]).check(&d).is_ok());
    assert!(open(&p, [3, 0]).check(&d).is_err());
    // Serle's Triumph makes room for a fourth suffix, but not for a fifth.
    assert!(open(&p, [0, 4]).check(&d).is_ok());
    assert!(open(&p, [0, 5]).check(&d).is_err());
}

/// Solutions from before there were open slots stay valid.
#[test]
fn nothing_open_is_not_saved() {
    let d = data("");
    let p = life_boots(NONE);
    let text = serde_json::to_string(&p).unwrap();
    assert!(!text.contains("open"));
    assert_eq!(serde_json::from_str::<Problem>(&text).unwrap(), p);
    let q = open(&p, [1, 0]);
    let text = serde_json::to_string(&q).unwrap();
    assert_eq!(serde_json::from_str::<Problem>(&text).unwrap(), q);
    assert_ne!(p.key(&d).unwrap(), q.key(&d).unwrap());
}
