//! `03_systems.md`, rule by rule, with odds small enough to check by hand. Test names start with
//! the section they belong to. The exhaustive comparison is in `oracle.rs`.

mod common;

use common::*;
use poe_calc::data::Side;
use poe_calc::model::*;

/// Prefixes A (target, level >= 50), B = C (same tiers), D. Suffixes S (target), U = V, W.
/// Total weight at ilvl 82: prefixes 100 + 100 + 200 + 200 + 400 = 1000, suffixes 500 + 3 * 500 = 2000.
fn m() -> Model {
    with([1, 0, 0], [1, 0, 0], &[])
}
fn with(ex_prefix: [usize; 3], ex_suffix: [usize; 3], cuts: &[u32]) -> Model {
    let p = pool(&[
        ("prefix", "A", &[(1, 100), (50, 100)]),
        ("prefix", "B", &[(1, 200)]),
        ("prefix", "C", &[(1, 200)]),
        ("prefix", "D", &[(36, 400)]),
        ("suffix", "S", &[(45, 500)]),
        ("suffix", "U", &[(1, 500)]),
        ("suffix", "V", &[(1, 500)]),
        ("suffix", "W", &[(71, 500)]),
    ]);
    model(
        p,
        &[("A", 50), ("S", 45)],
        options(ex_prefix, ex_suffix, cuts),
    )
}
const A: usize = 0;
const S: usize = 1;
// Junk classes in pool order.
const BC: usize = 0;
const D: usize = 1;
const UV: usize = 2;
const W: usize = 3;

/// An item with the given junk counts [B/C, D, U/V, W] and target states.
fn item(m: &Model, rarity: Rarity, tgt: [u8; 2], junk: [u8; 4]) -> State {
    let mut s = m.start();
    s.rarity = rarity;
    s.tgt = tgt.to_vec().into();
    s.junk = junk.to_vec().into();
    s.hist = vec![junk[0] + junk[1], junk[2] + junk[3]].into();
    s
}
fn rare(m: &Model, tgt: [u8; 2], junk: [u8; 4]) -> State {
    item(m, Rarity::Rare, tgt, junk)
}
fn refused(m: &Model, s: &State, op: Op) {
    assert!(
        m.apply(s, &op).is_none(),
        "{op:?} should be refused on: {}",
        m.describe(s)
    );
}
fn sides(m: &Model, s: &State) -> (usize, usize) {
    (m.count(s, Side::Prefix), m.count(s, Side::Suffix))
}
fn marked(m: &Model, mut s: State, side: Side) -> State {
    s.abyss = m.encode_abyss(Abyss::Mark(side));
    s
}

// ----- §1 Item state -----

#[test]
fn s1_slots_per_rarity() {
    let m = m();
    let rarities = [Rarity::Normal, Rarity::Magic, Rarity::Rare];
    assert_eq!(rarities.map(|r| m.capacity(r, Side::Prefix)), [0, 1, 3]);
    refused(
        &m,
        &item(&m, Rarity::Magic, [GOOD, GOOD], [0; 4]),
        Op::Augment(min(0)),
    );
    refused(&m, &rare(&m, [GOOD, GOOD], [2, 0, 2, 0]), exalt(0, None, 1));
    // Three prefixes: an Exalt can only add a suffix.
    assert_close(
        prob(
            &m,
            &rare(&m, [GOOD, ABSENT], [2, 0, 0, 0]),
            &exalt(0, None, 1),
            |x| sides(&m, x) == (3, 1),
        ),
        1.0,
    );
}

/// Changes to the number of affixes a base allows apply to the limit of each rarity.
#[test]
fn s1_slots_of_special_bases() {
    let limits = |max_affixes: [usize; 2]| {
        let m = m();
        let options = ModelOptions {
            max_affixes,
            ..m.options
        };
        let m = Model::new(m.pool, m.ilvl, m.targets, options);
        let of = |r| SIDES.map(|s| s.map_or(0, |s| m.capacity(r, s)));
        assert_eq!(of(Rarity::Normal), [0; 3]);
        let sides = |r| (m.capacity(r, Side::Prefix), m.capacity(r, Side::Suffix));
        let transmute = m.apply(&m.start(), &Op::Transmute(min(0)));
        (
            sides(Rarity::Magic),
            sides(Rarity::Rare),
            transmute.is_some_and(|d| !d.is_empty()),
        )
    };
    // The game's own two examples.
    assert_eq!(limits([3, 4]), ((1, 2), (3, 4), true));
    assert_eq!(limits([2, 2]), ((0, 0), (2, 2), false));
    // Penumbra, Gloam.
    assert_eq!(limits([5, 1]), ((3, 0), (5, 1), true));
    assert_eq!(limits([2, 4]), ((0, 2), (2, 4), true));
}

#[test]
fn s1_good_means_level_at_least_min_level() {
    let m = m();
    let s = rare(&m, [ABSENT; 2], [0; 4]);
    assert_close(prob(&m, &s, &exalt(0, PRE, 1), |x| x.tgt[A] == GOOD), 0.1);
    assert_close(prob(&m, &s, &exalt(0, PRE, 1), |x| x.tgt[A] == BAD), 0.1);
}

#[test]
fn s1_dead_states_only_allow_restart() {
    let m = m();
    let mut s = rare(&m, [BAD, GOOD], [1, 0, 1, 0]);
    s.frac = m.encode_fractured(Fractured::Target(A));
    assert!(m.is_dead(&s));
    for op in all_ops(&m, false) {
        assert_eq!(
            m.apply(&s, &op).is_some(),
            matches!(op, Op::Restart),
            "{op:?}"
        );
    }
    // A fractured good target is fine, and so is fractured junk while the targets still fit.
    s.tgt[A] = GOOD;
    assert!(!m.is_dead(&s));
    s.frac = m.encode_fractured(Fractured::Class(BC));
    assert!(!m.is_dead(&s));
    // Fractured junk is dead when the side needs all three slots; on the other side it is not.
    let p = pool(&[
        ("prefix", "X", &[(1, 1000)]),
        ("prefix", "Y", &[(1, 1000)]),
        ("prefix", "Z", &[(1, 1000)]),
        ("prefix", "J", &[(1, 1000)]),
        ("suffix", "K", &[(1, 1000)]),
    ]);
    let m = model(
        p,
        &[("X", 1), ("Y", 1), ("Z", 1)],
        options([0; 3], [0; 3], &[]),
    );
    let mut s = m.start();
    s.rarity = Rarity::Rare;
    s.junk = vec![1, 1].into();
    s.frac = m.encode_fractured(Fractured::Class(0));
    assert!(m.is_dead(&s));
    s.frac = m.encode_fractured(Fractured::Class(1));
    assert!(!m.is_dead(&s));
}

// ----- §2 Shared rules -----

#[test]
fn s2_adds_are_weighted_and_skip_present_groups() {
    let m = m();
    // Empty: 1000 prefix + 2000 suffix weight.
    assert_close(
        prob(
            &m,
            &rare(&m, [ABSENT; 2], [0; 4]),
            &exalt(0, None, 1),
            |x| x.tgt[A] == GOOD,
        ),
        100.0 / 3000.0,
    );
    // D present: its 400 leaves the pool.
    assert_close(
        prob(
            &m,
            &rare(&m, [ABSENT; 2], [0, 1, 0, 0]),
            &exalt(0, PRE, 1),
            |x| x.tgt[A] == GOOD,
        ),
        100.0 / 600.0,
    );
    // A present at a bad tier blocks its good tier.
    assert_close(
        prob(
            &m,
            &rare(&m, [BAD, ABSENT], [0; 4]),
            &exalt(0, PRE, 1),
            |x| x.tgt[A] == GOOD,
        ),
        0.0,
    );
}

#[test]
fn s2_item_level_excludes_higher_tiers() {
    for (level, p) in [(82, 0.5), (83, 0.0)] {
        let pl = pool(&[
            ("prefix", "X", &[(level, 1000)]),
            ("prefix", "Y", &[(1, 1000)]),
        ]);
        let m = model(pl, &[("X", 1)], options([0; 3], [0; 3], &[]));
        let mut s = m.start();
        s.rarity = Rarity::Rare;
        assert_close(prob(&m, &s, &exalt(0, None, 1), |x| x.tgt[0] == GOOD), p);
    }
}

#[test]
fn s2_level_filters_keep_the_best_tier() {
    let pl = pool(&[
        ("prefix", "X", &[(1, 1000), (30, 1000)]),
        ("prefix", "Y", &[(40, 1000)]),
        ("prefix", "Z", &[(39, 1000)]),
    ]);
    let m = model(pl, &[("X", 30)], options([1, 0, 0], [0; 3], &[]));
    let mut s = m.start();
    s.rarity = Rarity::Rare;
    // Greater Exalt (35): X keeps its best tier (30), but not the one below. So three equal groups.
    for level in [35, 40] {
        let greater = exalt(level, None, 1);
        assert_close(prob(&m, &s, &greater, |x| x.tgt[0] == GOOD), 1.0 / 3.0);
        assert_close(prob(&m, &s, &greater, |x| x.tgt[0] == BAD), 0.0);
    }
    // The minimum itself is allowed: both tiers of X.
    assert_close(prob(&m, &s, &exalt(1, None, 1), |x| x.tgt[0] == BAD), 0.25);
    // Ancient bone (40): X's best tier and Z's only tier stay, X's level 1 tier goes. Three equal
    // groups, two draws: P(X offered) = 2/3, and it is always the good tier.
    assert_close(
        prob(&m, &s, &bone(40, PRE, false, None), |x| x.tgt[0] == GOOD),
        2.0 / 3.0,
    );
}

// ----- §3 Rarity and add currencies -----

#[test]
fn s3_transmute_augment_regal() {
    let m = m();
    let normal = m.start();
    let magic = item(&m, Rarity::Magic, [GOOD, ABSENT], [0; 4]);
    let full = rare(&m, [GOOD, GOOD], [0; 4]);
    assert_close(
        prob(&m, &normal, &Op::Transmute(min(0)), |x| {
            x.rarity == Rarity::Magic && m.total_mods(x) == 1
        }),
        1.0,
    );
    // Greater (44) and Perfect (70) only leave out the lower tier of A: 2900 of 3000 are left.
    assert_close(
        prob(&m, &normal, &Op::Transmute(min(44)), |x| x.tgt[A] == GOOD),
        100.0 / 2900.0,
    );
    assert_close(
        prob(&m, &normal, &Op::Transmute(min(70)), |x| x.junk[W] == 1),
        500.0 / 2900.0,
    );
    assert_close(
        prob(&m, &magic, &Op::Augment(min(0)), |x| {
            x.rarity == Rarity::Magic && x.tgt.to_vec() == [GOOD, GOOD]
        }),
        0.25,
    );
    assert_close(
        prob(&m, &magic, &Op::Augment(min(44)), |x| x.tgt[S] == GOOD),
        0.25,
    );
    // Regal keeps the mods and can add to either side. 800 prefix + 2000 suffix weight left.
    assert_close(
        prob(&m, &magic, &Op::Regal(min(0)), |x| {
            x.rarity == Rarity::Rare && x.tgt.to_vec() == [GOOD, GOOD]
        }),
        500.0 / 2800.0,
    );
    assert_close(
        prob(&m, &magic, &Op::Regal(min(50)), |x| x.junk[W] == 1),
        500.0 / 2800.0,
    );
    for s in [&magic, &full] {
        refused(&m, s, Op::Transmute(min(0)));
    }
    for s in [&normal, &full] {
        refused(&m, s, Op::Augment(min(0)));
        refused(&m, s, Op::Regal(min(0)));
    }
}

#[test]
fn s3_alchemy_rerolls_into_four_mods() {
    let m = m();
    refused(&m, &rare(&m, [ABSENT; 2], [0; 4]), Op::Alchemy);
    let from_normal = m.apply(&m.start(), &Op::Alchemy).unwrap();
    assert!(
        from_normal
            .iter()
            .all(|(x, _)| x.rarity == Rarity::Rare && m.total_mods(x) == 4 && sides(&m, x).0 <= 3)
    );
    // The mods of a Magic item are removed first, so the start does not matter.
    let magic = item(&m, Rarity::Magic, [GOOD, GOOD], [0; 4]);
    for (x, p) in &from_normal {
        assert_close(prob(&m, &magic, &Op::Alchemy, |y| y == x), *p);
    }
}

#[test]
fn s3_exalt_and_omens() {
    let m = m();
    let s = rare(&m, [ABSENT; 2], [1, 0, 1, 0]);
    refused(
        &m,
        &item(&m, Rarity::Magic, [ABSENT; 2], [0; 4]),
        exalt(0, None, 1),
    );
    assert_close(
        prob(&m, &s, &exalt(0, None, 1), |x| m.total_mods(x) == 3),
        1.0,
    );
    assert_close(
        prob(&m, &s, &exalt(0, PRE, 1), |x| sides(&m, x) == (2, 1)),
        1.0,
    );
    assert_close(
        prob(&m, &s, &exalt(0, SUF, 1), |x| sides(&m, x) == (1, 2)),
        1.0,
    );
    // Greater Exaltation: two sequential adds. Prefix pool: A 200, C 200, D 400.
    assert_close(
        prob(&m, &s, &exalt(0, None, 2), |x| m.total_mods(x) == 4),
        1.0,
    );
    let p = 100.0 / 800.0 + 200.0 / 800.0 * 100.0 / 600.0 + 400.0 / 800.0 * 100.0 / 400.0;
    assert_close(
        prob(&m, &s, &exalt(0, PRE, 2), |x| {
            x.tgt[A] == GOOD && sides(&m, x) == (3, 1)
        }),
        p,
    );
    // With a side omen it needs room for both mods on that side.
    let two = rare(&m, [ABSENT; 2], [1, 1, 0, 0]);
    refused(&m, &two, exalt(0, PRE, 2));
    assert!(m.apply(&two, &exalt(0, SUF, 2)).is_some());
    // Without one, the item needs two open slots: one on each side is enough.
    refused(&m, &rare(&m, [GOOD, GOOD], [2, 0, 1, 0]), exalt(0, None, 2));
    assert_close(
        prob(
            &m,
            &rare(&m, [GOOD, GOOD], [1, 0, 1, 0]),
            &exalt(0, None, 2),
            |x| sides(&m, x) == (3, 3),
        ),
        1.0,
    );
}

// ----- §3 Removal currencies -----

#[test]
fn s3_annul_is_uniform_and_respects_omens() {
    let m = m();
    let s = rare(&m, [GOOD, GOOD], [1, 1, 1, 0]);
    let lose = |s: &State, op: Op, t: usize| prob(&m, s, &op, |x| x.tgt[t] == ABSENT);
    refused(
        &m,
        &item(&m, Rarity::Magic, [GOOD, ABSENT], [0; 4]),
        annul(None),
    );
    assert_close(lose(&s, annul(None), A), 1.0 / 5.0);
    assert_close(lose(&s, annul(PRE), A), 1.0 / 3.0);
    assert_close(lose(&s, annul(PRE), S), 0.0);
    assert_close(lose(&s, annul(SUF), S), 1.0 / 2.0);
    // Two mods of one junk class count twice.
    assert_close(
        lose(&rare(&m, [GOOD, ABSENT], [2, 0, 0, 0]), annul(None), A),
        1.0 / 3.0,
    );
    // Fractured mods are safe, the rest stays uniform.
    let mut f = s.clone();
    f.frac = m.encode_fractured(Fractured::Target(A));
    assert_close(lose(&f, annul(None), A), 0.0);
    assert_close(lose(&f, annul(None), S), 1.0 / 4.0);
    // Omen of Light needs a desecrated mod; the Mark is not one.
    refused(&m, &s, light());
    refused(
        &m,
        &marked(&m, rare(&m, [GOOD, ABSENT], [0; 4]), Side::Suffix),
        light(),
    );
    let mut d = s.clone();
    d.abyss = m.encode_abyss(Abyss::Target(S));
    assert_close(
        prob(&m, &d, &light(), |x| {
            x.tgt.to_vec() == [GOOD, ABSENT] && m.abyss(x) == Abyss::None
        }),
        1.0,
    );
}

#[test]
fn s3_chaos_is_annul_then_exalt() {
    let m = m();
    let s = rare(&m, [GOOD, ABSENT], [1, 1, 1, 0]);
    for level in [0, 35, 50] {
        for (y, p) in m.apply(&s, &chaos(level, None, false)).unwrap() {
            let two_steps: f64 = m
                .apply(&s, &annul(None))
                .unwrap()
                .iter()
                .map(|(x, q)| q * prob(&m, x, &exalt(level, None, 1), |z| *z == y))
                .sum();
            assert_close(p, two_steps);
        }
    }
    // Erasure restricts only the removal: a prefix goes, but a suffix can come back.
    let op = chaos(0, PRE, false);
    assert_close(prob(&m, &s, &op, |x| x.junk[UV] >= 1), 1.0);
    assert!(prob(&m, &s, &op, |x| sides(&m, x) == (2, 2)) > 0.5);
    // On a full side only one slot is open, so the new mod lands where the old one was.
    let full = rare(&m, [GOOD, GOOD], [2, 0, 2, 0]);
    assert_close(
        prob(&m, &full, &op, |x| {
            sides(&m, x) == (3, 3) && x.junk[UV] == 2
        }),
        1.0,
    );
}

#[test]
fn s3_whittling_removes_the_lowest_level() {
    let cuts = [2, 36, 45, 50, 65, 71];
    let m = with([1, 0, 0], [1, 0, 0], &cuts);
    // `levels` = levels of the junk mods per side.
    let make = |tgt: [u8; 2], junk: [u8; 4], levels: [&[u32]; 2]| {
        let mut s = rare(&m, tgt, junk);
        s.hist = vec![0; 2 * m.n_buckets()].into();
        for (side, l) in levels.iter().enumerate() {
            l.iter()
                .for_each(|&l| s.hist[side * m.n_buckets() + m.bucket(l)] += 1);
        }
        s.tgt_lvl = vec![
            if tgt[A] == GOOD {
                m.bucket(50) as u8
            } else {
                0
            },
            if tgt[S] == GOOD {
                m.bucket(45) as u8
            } else {
                0
            },
        ]
        .into();
        s
    };
    let removed = |s: &State, side, f: &dyn Fn(&State) -> bool| {
        m.whittle_dist(s, side)
            .iter()
            .filter(|(x, _)| f(x))
            .map(|(_, p)| p)
            .sum::<f64>()
    };
    // A (50), S (45), W (71): S goes. With Sinistral Erasure A goes.
    let s = make([GOOD, GOOD], [0, 0, 0, 1], [&[], &[71]]);
    assert_close(
        removed(&s, None, &|x| x.tgt.to_vec() == [GOOD, ABSENT]),
        1.0,
    );
    assert_close(removed(&s, PRE, &|x| x.tgt.to_vec() == [ABSENT, GOOD]), 1.0);
    // Fractured mods are skipped.
    let mut f = s.clone();
    f.frac = m.encode_fractured(Fractured::Target(S));
    assert_close(
        removed(&f, None, &|x| x.tgt.to_vec() == [ABSENT, GOOD]),
        1.0,
    );
    // Desecration-only mods have level 65: below W (71), above A and S.
    let mut e = make([ABSENT; 2], [0, 0, 0, 1], [&[], &[71]]);
    e.abyss = m.encode_abyss(Abyss::Exclusive(Side::Prefix));
    assert_close(
        removed(&e, None, &|x| m.abyss(x) == Abyss::None && x.junk[W] == 1),
        1.0,
    );
    // The Mark has level 1: alone at the bottom it always goes, against a level 1 mod it is 50/50.
    assert_close(
        removed(&marked(&m, s.clone(), Side::Prefix), None, &|x| {
            m.abyss(x) == Abyss::None
        }),
        1.0,
    );
    let tie = marked(
        &m,
        make([GOOD, GOOD], [0, 0, 1, 0], [&[], &[1]]),
        Side::Prefix,
    );
    assert_close(removed(&tie, None, &|x| m.abyss(x) == Abyss::None), 0.5);
    // The add uses the Chaos Orb's filter and can go to either side. S is removed; the best
    // tiers of all other mods can come: 800 prefix weight (D 400) and 1500 suffix weight (S 500).
    assert_close(
        prob(&m, &s, &chaos(36, None, true), |x| {
            x.junk[D] == 1 && x.tgt[S] == ABSENT
        }),
        400.0 / 2300.0,
    );
    assert_close(
        prob(&m, &s, &chaos(36, None, true), |x| {
            x.tgt.to_vec() == [GOOD, GOOD]
        }),
        500.0 / 2300.0,
    );
    // Without level cuts the omen is not available.
    let plain = with([1, 0, 0], [1, 0, 0], &[]);
    refused(
        &plain,
        &rare(&plain, [GOOD, GOOD], [1, 0, 0, 0]),
        chaos(0, None, true),
    );
}

// ----- §3 Essences -----

#[test]
fn s3_greater_essence_adds_a_fixed_mod() {
    let m = m();
    let g = |name| m.pool.group_index(name).unwrap();
    let magic = item(&m, Rarity::Magic, [ABSENT; 2], [1, 0, 0, 0]);
    let haste = |level| Op::Essence {
        group: g("S"),
        level,
    };
    assert_close(
        prob(&m, &magic, &haste(45), |x| {
            x.rarity == Rarity::Rare && x.tgt.to_vec() == [ABSENT, GOOD] && x.junk[BC] == 1
        }),
        1.0,
    );
    // The tier decides whether the target is good.
    assert_close(
        prob(
            &m,
            &magic,
            &Op::Essence {
                group: g("A"),
                level: 1,
            },
            |x| x.tgt[A] == BAD,
        ),
        1.0,
    );
    assert_close(
        prob(
            &m,
            &magic,
            &Op::Essence {
                group: g("W"),
                level: 71,
            },
            |x| x.junk[W] == 1,
        ),
        1.0,
    );
    refused(&m, &m.start(), haste(45));
    refused(&m, &rare(&m, [ABSENT; 2], [0; 4]), haste(45));
}

/// B and C have the same tiers. As an essence mod, B needs its own class, or the state could not tell
/// whether B is already on the item.
#[test]
fn s3_essence_for_a_junk_mod() {
    let shared = m();
    let b = shared.pool.group_index("B").unwrap();
    let op = Op::Essence { group: b, level: 1 };
    let mut lumped = shared.options.clone();
    (lumped.lump_prefix_junk, lumped.lump_suffix_junk) = (true, true);
    for o in [shared.options.clone(), lumped] {
        let m = Model::with_essences(shared.pool.clone(), 82, shared.targets.clone(), o, &[b]);
        let own = m.classes.iter().position(|c| c.groups().eq([b])).unwrap();
        let other = m
            .classes
            .iter()
            .position(|c| c.side == Side::Prefix && !c.groups().eq([b]))
            .unwrap();
        let magic = |class: usize| {
            let mut s = m.start();
            s.rarity = Rarity::Magic;
            s.junk[class] = 1;
            s.hist[0] = 1;
            s
        };
        refused(&m, &magic(own), op.clone());
        assert_close(
            prob(&m, &magic(other), &op, |x| {
                x.junk[own] == 1 && x.junk[other] == 1
            }),
            1.0,
        );
    }
}

#[test]
#[should_panic(expected = "Model::with_essences")]
fn s3_undeclared_junk_essence_is_an_error() {
    let m = m();
    let b = m.pool.group_index("B").unwrap();
    m.apply(
        &item(&m, Rarity::Magic, [ABSENT; 2], [0; 4]),
        &Op::Essence { group: b, level: 1 },
    );
}

#[test]
fn s3_essence_of_the_abyss() {
    let m = m();
    let op = |side| Op::EssenceOfAbyss { side };
    let mark = |x: &State, side| m.abyss(x) == Abyss::Mark(side);
    refused(
        &m,
        &item(&m, Rarity::Magic, [GOOD, ABSENT], [0; 4]),
        op(None),
    );
    // Removes one uniform mod and adds the Mark on a random side with room.
    let s = rare(&m, [GOOD, ABSENT], [1, 0, 1, 0]);
    assert_close(prob(&m, &s, &op(None), |x| x.tgt[A] == ABSENT), 1.0 / 3.0);
    assert_close(prob(&m, &s, &op(None), |x| mark(x, Side::Prefix)), 0.5);
    assert_close(prob(&m, &s, &op(None), |x| m.total_mods(x) == 3), 1.0);
    // Crystallisation restricts the removal only.
    assert_close(prob(&m, &s, &op(SUF), |x| x.junk[UV] == 0), 1.0);
    assert_close(prob(&m, &s, &op(SUF), |x| mark(x, Side::Prefix)), 0.5);
    // On a full item the Mark can only go where the mod was removed, so the omen fixes its side.
    let full = rare(&m, [GOOD, GOOD], [2, 0, 2, 0]);
    assert_close(prob(&m, &full, &op(SUF), |x| mark(x, Side::Suffix)), 1.0);
    // Refused with a Mark or a desecrated mod.
    refused(&m, &marked(&m, s.clone(), Side::Prefix), op(None));
    let mut d = s;
    d.abyss = m.encode_abyss(Abyss::Exclusive(Side::Suffix));
    refused(&m, &d, op(None));
}

// ----- §3 Fracturing -----

#[test]
fn s3_fracture() {
    let m = m();
    let s = rare(&m, [GOOD, GOOD], [2, 0, 1, 0]);
    let f = |x: &State| m.fractured(x);
    assert_close(
        prob(&m, &s, &Op::Fracture, |x| f(x) == Fractured::Target(A)),
        1.0 / 5.0,
    );
    assert_close(
        prob(&m, &s, &Op::Fracture, |x| f(x) == Fractured::Class(BC)),
        2.0 / 5.0,
    );
    assert_close(prob(&m, &s, &Op::Fracture, |x| m.total_mods(x) == 5), 1.0);
    refused(&m, &rare(&m, [GOOD, GOOD], [1, 0, 0, 0]), Op::Fracture);
    let mut once = s.clone();
    once.frac = m.encode_fractured(Fractured::Target(A));
    refused(&m, &once, Op::Fracture);
    // Desecrated mods and the Mark neither count toward the four nor get fractured.
    let mut d = s.clone();
    d.abyss = m.encode_abyss(Abyss::Target(A));
    assert_close(
        prob(&m, &d, &Op::Fracture, |x| f(x) == Fractured::Target(A)),
        0.0,
    );
    assert_close(
        prob(&m, &d, &Op::Fracture, |x| f(x) == Fractured::Target(S)),
        1.0 / 4.0,
    );
    d.junk[UV] = 0;
    d.hist[1] = 0;
    refused(&m, &d, Op::Fracture);
    refused(
        &m,
        &marked(&m, rare(&m, [GOOD, GOOD], [1, 0, 0, 0]), Side::Suffix),
        Op::Fracture,
    );
}

// ----- §3 Desecration -----

/// P(good A offered) on an item without prefixes: two draws from A 200 (half good), B 200, C 200, D 400.
const P_A: f64 = 0.5 * (0.2 + 2.0 * 0.2 * 200.0 / 800.0 + 0.4 * 200.0 / 600.0);

#[test]
fn s3_desecrate_requirements() {
    let m = m();
    let any = bone(0, None, false, None);
    refused(
        &m,
        &item(&m, Rarity::Magic, [GOOD, ABSENT], [0; 4]),
        any.clone(),
    );
    let mut s = rare(&m, [GOOD, ABSENT], [1, 0, 0, 0]);
    assert!(m.apply(&s, &any).is_some());
    s.abyss = m.encode_abyss(Abyss::Mark(Side::Prefix));
    assert!(m.apply(&s, &any).is_some());
    for a in [Abyss::Target(A), Abyss::Exclusive(Side::Suffix)] {
        s.abyss = m.encode_abyss(a);
        refused(&m, &s, any.clone());
    }
}

#[test]
fn s3_desecrate_side() {
    let m = m();
    let s = rare(&m, [ABSENT; 2], [0; 4]);
    let on_prefix = |s: &State, op: &Op| prob(&m, s, op, |x| sides(&m, x).0 > sides(&m, s).0);
    // Pool weights 1000 : 2000. Ancient drops A's level 1 tier (100); all others are best tiers.
    assert_close(on_prefix(&s, &bone(0, None, false, None)), 1000.0 / 3000.0);
    assert_close(on_prefix(&s, &bone(40, None, false, None)), 900.0 / 2900.0);
    assert_close(on_prefix(&s, &bone(0, PRE, false, None)), 1.0);
    assert_close(on_prefix(&s, &bone(0, SUF, false, None)), 0.0);
    // A closed side is never picked and cannot be forced.
    let closed = rare(&m, [ABSENT; 2], [2, 1, 0, 0]);
    assert_close(on_prefix(&closed, &bone(0, None, false, None)), 0.0);
    refused(&m, &closed, bone(0, PRE, false, None));
    // Full item: one uniform mod goes and the desecrated mod takes its side.
    let full = rare(&m, [GOOD, GOOD], [2, 0, 2, 0]);
    let op = bone(0, None, false, None);
    assert_close(
        prob(&m, &full, &op, |x| {
            sides(&m, x) == (3, 3) && m.abyss(x).is_desecrated()
        }),
        1.0,
    );
    assert_close(prob(&m, &full, &op, |x| x.junk[BC] == 1), 2.0 / 6.0);
    assert_close(
        prob(&m, &full, &bone(0, PRE, false, None), |x| {
            x.junk[UV] == 2 && x.tgt[S] == GOOD
        }),
        1.0,
    );
}

#[test]
fn s3_reveal_odds_and_echoes() {
    let m = m();
    let s = rare(&m, [ABSENT; 2], [0; 4]);
    let hit = |m: &Model, s: &State, op: &Op| {
        prob(m, s, op, |x| {
            x.tgt[A] == GOOD && m.abyss(x) == Abyss::Target(A)
        })
    };
    assert_close(hit(&m, &s, &bone(0, PRE, false, None)), P_A);
    assert_close(
        hit(&m, &s, &bone(0, PRE, true, None)),
        1.0 - (1.0 - P_A) * (1.0 - P_A),
    );
    // A miss is stored as a desecration-only mod; a bad-tier target is never taken.
    assert_close(
        prob(&m, &s, &bone(0, PRE, false, None), |x| {
            m.abyss(x) == Abyss::Exclusive(Side::Prefix) && x.tgt[A] == ABSENT
        }),
        1.0 - P_A,
    );
    // Present groups are not offered: with D gone, two draws from A, B, C.
    assert_close(
        hit(
            &m,
            &rare(&m, [ABSENT; 2], [0, 1, 0, 0]),
            &bone(0, PRE, false, None),
        ),
        0.5 * 2.0 / 3.0,
    );
    // Without desecration-only mods all three options are regular: P(A not offered) in three draws.
    let none = with([0; 3], [0; 3], &[]);
    let p = hit(
        &none,
        &rare(&none, [ABSENT; 2], [0, 1, 0, 0]),
        &bone(0, PRE, false, None),
    );
    assert_close(p, 0.5);
}

#[test]
fn s3_reveal_takes_the_rarer_target() {
    let p = pool(&[
        ("prefix", "Common", &[(1, 900)]),
        ("prefix", "Rare", &[(1, 100)]),
    ]);
    let m = model(
        p,
        &[("Common", 1), ("Rare", 1)],
        options([1, 0, 0], [0; 3], &[]),
    );
    let mut s = m.start();
    s.rarity = Rarity::Rare;
    // Both targets fill the two free options.
    assert_close(
        prob(&m, &s, &bone(0, PRE, false, None), |x| {
            x.tgt.to_vec() == [ABSENT, GOOD]
        }),
        1.0,
    );
}

#[test]
fn s3_lich_omens() {
    let good = |m: &Model, lich, side| {
        prob(
            m,
            &rare(m, [ABSENT; 2], [0; 4]),
            &bone(0, side, false, lich),
            |x| x.tgt[A] == GOOD,
        )
    };
    // Amanamu 1, Ulaman 0, Kurgal 4 prefixes; suffixes 1, 1, 0.
    let m = with([1, 0, 4], [1, 1, 0], &[]);
    // Liege: the four Kurgal mods are blocked, so both free options are regular.
    assert_close(good(&m, Some(0), PRE), P_A);
    // Blackblooded: three Kurgal mods (3000) stay in the draw. No omen: four others (4000).
    let two_draws = |extra: f64| {
        let t = 1000.0 + extra;
        let miss_first: f64 = [(200.0, 2.0), (400.0, 1.0)]
            .iter()
            .map(|(w, n)| n * w / t * 200.0 / (t - w))
            .sum::<f64>()
            + extra / t * 200.0 / (t - 1000.0);
        0.5 * (200.0 / t + miss_first)
    };
    assert_close(good(&m, Some(2), PRE), two_draws(3000.0));
    assert_close(good(&m, None, PRE), two_draws(4000.0));
    // Usable only if the Lich has a mod for the side; with a random side, for both sides.
    let s = rare(&m, [ABSENT; 2], [0; 4]);
    refused(&m, &s, bone(0, PRE, false, Some(1)));
    refused(&m, &s, bone(0, None, false, Some(1)));
    refused(&m, &s, bone(0, None, false, Some(2)));
    assert!(m.apply(&s, &bone(0, SUF, false, Some(1))).is_some());
    assert!(m.apply(&s, &bone(0, None, true, Some(0))).is_some());
    // The same on a Mark, whose side is fixed.
    refused(
        &m,
        &marked(&m, s.clone(), Side::Suffix),
        bone(0, None, false, Some(2)),
    );
    assert!(
        m.apply(&marked(&m, s, Side::Prefix), &bone(0, None, true, Some(2)))
            .is_some()
    );
}

/// One mod per family: Amanamu's suffix is of D's family (a prefix), Ulaman's of S's, Kurgal has two
/// without a clash.
#[test]
fn s2_desecration_only_mods_exclude_regular_mods_of_their_family() {
    use poe_calc::data::Side::Suffix;
    let e = exclusives(&[
        (Suffix, 0, "D"),
        (Suffix, 1, "S"),
        (Suffix, 2, "X"),
        (Suffix, 2, "Y"),
    ]);
    let m = with([0; 3], [1, 1, 2], &[])
        .with_exclusive_families(&e)
        .unwrap();
    assert_eq!(
        m.clashes
            .iter()
            .map(|c| (m.pool.groups[c.groups[0]].name.as_str(), c.per_lich))
            .collect::<Vec<_>>(),
        [("D", [1, 0, 0]), ("S", [0, 1, 0])]
    );
    let desecrated = |mut s: State, k: usize| {
        s.abyss = m.encode_abyss(Abyss::ExclusiveFamily(Suffix, k));
        s
    };
    // The regular mod can't join its desecration-only relative, on whichever side it is.
    let with_d = desecrated(rare(&m, [ABSENT; 2], [0; 4]), 0);
    assert_eq!(sides(&m, &with_d), (0, 1));
    assert_close(
        prob(&m, &with_d, &exalt(0, PRE, 1), |x| x.junk[D] == 1),
        0.0,
    );
    assert_close(
        prob(&m, &with_d, &exalt(0, PRE, 1), |x| x.tgt[A] == GOOD),
        100.0 / 600.0,
    );
    let with_s = desecrated(rare(&m, [ABSENT; 2], [0; 4]), 1);
    assert_close(
        prob(&m, &with_s, &exalt(0, SUF, 1), |x| x.tgt[S] != ABSENT),
        0.0,
    );
    // Once it is removed, the regular mod can roll again.
    assert_close(
        prob(&m, &with_s, &light(), |x| {
            m.apply(x, &exalt(45, SUF, 1))
                .unwrap()
                .iter()
                .any(|y| y.0.tgt[S] == GOOD)
        }),
        1.0,
    );
    // And the desecration-only mod is not offered while the regular one is on the item. With D and S
    // present, only Kurgal has suffixes to offer.
    let both = rare(&m, [ABSENT, GOOD], [0, 1, 0, 0]);
    assert_close(
        prob(&m, &both, &bone(0, SUF, false, None), |x| {
            m.abyss(x) == Abyss::Exclusive(Suffix)
        }),
        1.0,
    );
    refused(&m, &both, bone(0, SUF, false, Some(0)));
    refused(&m, &both, bone(0, SUF, false, Some(1)));
    assert!(m.apply(&both, &bone(0, SUF, false, Some(2))).is_some());
    // A miss takes the desecration-only mod that is not of a target's family, if there is a choice.
    let s = rare(&m, [ABSENT; 2], [0; 4]);
    assert_close(
        prob(&m, &s, &bone(0, SUF, false, Some(0)), |x| {
            m.abyss(x) == Abyss::ExclusiveFamily(Suffix, 0) && x.tgt[S] == ABSENT
        }),
        1.0 - prob(&m, &s, &bone(0, SUF, false, Some(0)), |x| x.tgt[S] == GOOD),
    );
}

#[test]
fn s3_desecrating_the_mark() {
    let m = m();
    let s = marked(&m, rare(&m, [ABSENT, GOOD], [0; 4]), Side::Prefix);
    // The Mark's slot is reused, on its side, and nothing else is removed, whatever the omen says.
    for side in SIDES {
        assert_close(
            prob(&m, &s, &bone(0, side, false, None), |x| {
                sides(&m, x) == (1, 1) && x.tgt[S] == GOOD && m.abyss(x).is_desecrated()
            }),
            1.0,
        );
    }
    // Minimum level ceil(0.4 * ilvl) also applies to a Preserved bone: A's level 1 tier is gone,
    // so A has 100 of 900 and is always good.
    let p = 1.0 / 9.0 + 2.0 * 2.0 / 9.0 * 100.0 / 700.0 + 4.0 / 9.0 * 100.0 / 500.0;
    assert_close(
        prob(&m, &s, &bone(0, None, false, None), |x| x.tgt[A] == GOOD),
        p,
    );
}

#[test]
fn s3_mark_minimum_level_rounds_up() {
    // Two tiers just around the limit plus a top tier, so that the exemption does not matter.
    for (ilvl, limit) in [(82, 33), (80, 32), (81, 33), (75, 30), (76, 31)] {
        let p = pool(&[(
            "prefix",
            "X",
            &[(limit - 1, 1000), (limit, 1000), (limit + 1, 2000)],
        )]);
        let g = p.group_index("X").unwrap();
        let m = Model::new(
            p,
            ilvl,
            vec![TargetMod {
                group: g,
                min_level: limit + 1,
                label: "x".into(),
            }],
            options([0; 3], [0; 3], &[]),
        );
        let mut s = m.start();
        s.rarity = Rarity::Rare;
        s.abyss = m.encode_abyss(Abyss::Mark(Side::Prefix));
        assert_close(
            prob(&m, &s, &bone(0, None, false, None), |x| x.tgt[0] == GOOD),
            2.0 / 3.0,
        );
        // An Ancient bone's 40 wins over the Mark's limit.
        assert_close(
            prob(&m, &s, &bone(40, None, false, None), |x| x.tgt[0] == GOOD),
            1.0,
        );
    }
}

#[test]
fn s3_desecrated_mods_afterwards() {
    let m = m();
    let mut s = rare(&m, [GOOD, GOOD], [1, 0, 0, 0]);
    s.abyss = m.encode_abyss(Abyss::Target(A));
    // Annul treats it like any mod, and removing it allows the next bone.
    assert_close(
        prob(&m, &s, &annul(None), |x| {
            x.tgt[A] == ABSENT && m.abyss(x) == Abyss::None
        }),
        1.0 / 3.0,
    );
    assert_close(
        prob(&m, &s, &chaos(0, PRE, false), |x| m.abyss(x) == Abyss::None),
        1.0 / 2.0,
    );
    let mut e = rare(&m, [GOOD, ABSENT], [0; 4]);
    e.abyss = m.encode_abyss(Abyss::Exclusive(Side::Suffix));
    assert_eq!(sides(&m, &e), (1, 1));
    assert_close(
        prob(&m, &e, &annul(SUF), |x| m.abyss(x) == Abyss::None),
        1.0,
    );
}

// ----- §3 Abyssal Mark -----

#[test]
fn s3_mark_is_a_removable_mod() {
    let m = m();
    let s = marked(&m, rare(&m, [GOOD, GOOD], [1, 1, 1, 0]), Side::Suffix);
    assert_eq!(sides(&m, &s), (3, 3));
    refused(&m, &s, exalt(0, None, 1));
    let gone = |x: &State| m.abyss(x) == Abyss::None;
    assert_close(prob(&m, &s, &annul(None), gone), 1.0 / 6.0);
    assert_close(
        prob(&m, &s, &annul(SUF), |x| gone(x) && sides(&m, x) == (3, 2)),
        1.0 / 3.0,
    );
    assert_close(prob(&m, &s, &chaos(0, SUF, false), gone), 1.0 / 3.0);
}

// ----- §3 Other -----

#[test]
fn s3_restart_is_always_possible() {
    let m = m();
    for s in [
        m.start(),
        item(&m, Rarity::Magic, [GOOD, ABSENT], [0; 4]),
        rare(&m, [GOOD, GOOD], [1, 0, 1, 1]),
    ] {
        assert_close(prob(&m, &s, &Op::Restart, |x| *x == m.start()), 1.0);
    }
}

// ----- Behaviour 03_systems.md does not mention. Pinned here so that a change is noticed. -----

#[test]
fn undocumented_corner_cases() {
    let m = m();
    // A level above all tiers: the best ones are still allowed, so a Chaos Orb always adds a mod.
    let s = rare(&m, [GOOD, GOOD], [0, 0, 0, 1]);
    assert_close(
        prob(&m, &s, &chaos(72, None, false), |x| m.total_mods(x) == 3),
        1.0,
    );
    // An essence is refused if its mod group is already on the item, or if its side is full
    // (which cannot happen on a Magic item).
    let op = Op::Essence {
        group: m.pool.group_index("A").unwrap(),
        level: 50,
    };
    refused(&m, &item(&m, Rarity::Magic, [BAD, ABSENT], [0; 4]), op);
}

// ----- §3 Reforging Forgemarks -----

#[test]
fn s3_reforge_rolls_a_fractured_mod_on_the_marked_side() {
    let m = m();
    // Prefixes B (200) and D (400): the lighter one is marked.
    let s = rare(&m, [ABSENT, GOOD], [1, 1, 1, 0]);
    let op = reforge((1, 0), (0, 0));
    // Free prefixes: A 100 good + 100 bad, B 200, C 200 (D stays on the item).
    assert_close(prob(&m, &s, &op, |x| x.tgt[A] == GOOD), 100.0 / 600.0);
    assert_close(
        prob(&m, &s, &op, |x| x.tgt[A] == GOOD && m.target_locked(x, A)),
        100.0 / 600.0,
    );
    assert_close(
        prob(&m, &s, &op, |x| {
            sides(&m, x) == (2, 2) && x.junk[D] == 1 && x.junk[UV] == 1
        }),
        1.0,
    );
    // Greater (>= 35) and Perfect (>= 50) only leave out A's lower tier.
    for level in [35, 50] {
        let op = reforge((1, level), (0, 0));
        assert_close(prob(&m, &s, &op, |x| x.tgt[A] == GOOD), 100.0 / 500.0);
        assert_close(prob(&m, &s, &op, |x| x.tgt[A] == BAD), 0.0);
    }
}

#[test]
fn s3_reforge_resolves_all_marks_without_replacement() {
    let m = m();
    // Suffixes S, U, V, W have 500 each: 3 marks take 3 of the 4 groups.
    let s = rare(&m, [ABSENT, ABSENT], [0, 0, 2, 1]);
    assert_close(
        prob(&m, &s, &reforge((0, 0), (3, 0)), |x| x.tgt[S] == GOOD),
        0.75,
    );
    // Nothing on the item can be removed any more.
    for (x, _) in m.apply(&s, &reforge((0, 0), (3, 0))).unwrap() {
        refused(&m, &x, annul(None));
        refused(&m, &x, reforge((0, 0), (1, 0)));
    }
}

#[test]
fn s3_reforge_works_on_magic_items() {
    let m = m();
    // The junk prefix B is replaced: all prefixes are free (1000), A's good tier has 100.
    let s = item(&m, Rarity::Magic, [ABSENT, ABSENT], [1, 0, 1, 0]);
    let op = reforge((1, 0), (0, 0));
    assert_close(prob(&m, &s, &op, |x| x.tgt[A] == GOOD), 0.1);
    assert_close(
        prob(&m, &s, &op, |x| {
            x.rarity == Rarity::Magic && sides(&m, x) == (1, 1)
        }),
        1.0,
    );
    // Alchemy keeps the fractured mod, replaces the other one and fills up to 4 mods (Ben).
    let locked = m
        .apply(&s, &op)
        .unwrap()
        .into_iter()
        .find(|x| x.0.tgt[A] == GOOD)
        .unwrap()
        .0;
    assert_close(
        prob(&m, &locked, &Op::Alchemy, |x| {
            x.tgt[A] == GOOD && m.target_locked(x, A) && m.total_mods(x) == 4
        }),
        1.0,
    );
    assert!(prob(&m, &locked, &Op::Alchemy, |x| x.junk[UV] == 0) > 0.0);
}

#[test]
fn s3_reforge_requirements() {
    let m = m();
    let op = reforge((1, 0), (0, 0));
    refused(
        &m,
        &item(&m, Rarity::Normal, [ABSENT, ABSENT], [0; 4]),
        op.clone(),
    );
    // Only good targets on the side: nothing to mark.
    refused(&m, &rare(&m, [GOOD, ABSENT], [0, 0, 1, 0]), op.clone());
    // Any fractured mod blocks Forgemarks.
    let mut f = rare(&m, [GOOD, ABSENT], [1, 0, 0, 0]);
    f.frac = m.encode_fractured(Fractured::Target(A));
    refused(&m, &f, op.clone());
    // A desecration-only mod can be marked [GUESS].
    let mut d = rare(&m, [ABSENT, GOOD], [0, 0, 0, 0]);
    d.abyss = m.encode_abyss(Abyss::Exclusive(Side::Prefix));
    assert_close(prob(&m, &d, &op, |x| m.abyss(x) == Abyss::None), 1.0);
}

// ----- §3 Omen of Catalysing Exaltation -----

#[test]
fn s3_catalysing_exaltation_multiplies_weights_of_the_tag() {
    let p = pool(&[
        ("prefix", "A", &[(1, 300), (60, 100)]),
        ("prefix", "B", &[(1, 100)]),
        ("prefix", "C", &[(1, 500)]),
        ("suffix", "S", &[(1, 1000)]),
    ]);
    let p = tag(p, &[("A", 1, "life"), ("B", 1, "life")]);
    let m = model(
        p,
        &[("A", 60)],
        with_catalysts(options([0; 3], [0; 3], &[]), &["life"]),
    );
    let mut s = m.start();
    s.rarity = Rarity::Rare;
    let good = |op: Op| prob(&m, &s, &op, |x| x.tgt[0] == GOOD);
    assert_close(good(exalt(0, None, 1)), 100.0 / 2000.0);
    // Prefixes weigh 1500 + 500 + 500, the suffix keeps its 1000.
    assert_close(good(catalysed(0, None, 1, 0)), 500.0 / 4000.0);
    assert_close(good(catalysed(0, PRE, 1, 0)), 500.0 / 3000.0);
    // The level filter comes first: A loses its lower tier. 500 each for A, B and C are left.
    assert_close(good(catalysed(35, PRE, 1, 0)), 500.0 / 1500.0);
    // Both mods of Greater Exaltation: A first, or B or C first.
    let p = 500.0 / 3000.0 + 500.0 / 3000.0 * 500.0 / 2500.0 + 500.0 / 3000.0 * 500.0 / 2500.0;
    assert_close(good(catalysed(0, PRE, 2, 0)), p);
}
