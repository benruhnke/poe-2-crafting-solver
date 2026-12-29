//! Modeler vs. the independent rules in `common/oracle.rs`: every operation on every possible item
//! of a few small mod pools, comparing full outcome distributions.
//!
//! This covers §1 (state, lumping, dead states), §2 (shared rules) and §3 (all currencies) of
//! `03_systems.md`. The pools are small, but contain every situation the rules talk about.

mod common;

use common::oracle::{Item, Oracle};
use common::*;
use poe_calc::data::Source;
use poe_calc::model::{JEWEL_AFFIXES, Model, Op, Rarity, State};
use std::collections::HashMap;

/// Compare on every `stride`-th item. Returns the number of (item, operation) pairs compared.
fn compare(m: &Model, whittle: bool, stride: usize) -> usize {
    let items: Vec<Item> = Oracle::new(m)
        .all_items()
        .into_iter()
        .step_by(stride)
        .collect();
    compare_items(m, &items, &all_ops(m, whittle))
}

fn compare_items(m: &Model, items: &[Item], ops: &[Op]) -> usize {
    let o = Oracle::new(m);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    std::thread::scope(|sc| {
        for part in items.chunks(items.len().div_ceil(threads)) {
            let o = &o;
            sc.spawn(move || {
                for it in part {
                    let s = o.project(m, it);
                    for op in ops {
                        let sum = |d: Vec<(State, f64)>| {
                            let mut h: HashMap<State, f64> = HashMap::new();
                            d.into_iter()
                                .for_each(|(x, p)| *h.entry(x).or_default() += p);
                            h
                        };
                        let rules = o.apply(it, op).map(|d| {
                            sum(d.into_iter().map(|(x, p)| (o.project(m, &x), p)).collect())
                        });
                        let modeler = m.apply(&s, op).map(sum);
                        match (&rules, &modeler) {
                            (None, None) => {}
                            (Some(a), Some(b)) => {
                                if let Some(d) = diff(a, b) {
                                    panic!("{op:?}\n on {it:?}\n {d}");
                                }
                            }
                            _ => panic!(
                                "{op:?}\n on {it:?}\n allowed by the rules: {}, by the modeler: {}",
                                rules.is_some(),
                                modeler.is_some()
                            ),
                        }
                    }
                }
            });
        }
    });
    items.len() * ops.len()
}

/// Targets on both sides, two of them on one side; symmetric and distinct junk; a tier and a group
/// above the item level; Liches without a mod on one side.
#[test]
fn mixed_pool() {
    let p = pool(&[
        ("prefix", "A", &[(1, 100), (50, 60), (83, 500)]),
        ("prefix", "B", &[(1, 200), (45, 70)]),
        ("prefix", "C", &[(1, 200), (45, 70)]),
        ("prefix", "D", &[(1, 300), (38, 50)]),
        ("suffix", "S", &[(1, 300), (46, 80)]),
        ("suffix", "T", &[(20, 150), (72, 30)]),
        ("suffix", "U", &[(1, 250), (60, 90)]),
        ("suffix", "V", &[(55, 120)]),
        ("suffix", "TooHigh", &[(84, 9999)]),
    ]);
    let m = model(
        p,
        &[("A", 50), ("S", 46), ("T", 72)],
        options([1, 0, 2], [2, 1, 0], &[]),
    );
    assert_eq!(m.classes.len(), 4); // B + C, D, U, V
    println!("{} comparisons", compare(&m, false, 19));
}

/// With slots that must stay open, a fractured junk mod spoils the item sooner, and an item with all
/// wanted mods can still have too many others.
#[test]
fn open_slots() {
    let p = pool(&[
        ("prefix", "A", &[(1, 100), (50, 60)]),
        ("prefix", "B", &[(1, 200), (45, 70)]),
        ("prefix", "C", &[(1, 200)]),
        ("suffix", "S", &[(1, 300), (46, 80)]),
        ("suffix", "U", &[(1, 250)]),
        ("suffix", "V", &[(1, 250)]),
        ("suffix", "W", &[(1, 250)]),
    ]);
    for open in [[1, 0], [2, 1]] {
        let options = options([1, 1, 1], [1, 1, 1], &[]);
        let m = model(p.clone(), &[("A", 50), ("S", 46)], options).with_open(open);
        println!("{} comparisons", compare(&m, false, 7));
    }
}

/// Essences for every mod of the pool, including junk mods with the same tiers.
#[test]
fn essences_for_junk_mods() {
    let p = pool(&[
        ("prefix", "A", &[(1, 100), (50, 60)]),
        ("prefix", "B", &[(1, 200), (45, 70)]),
        ("prefix", "C", &[(1, 200), (45, 70)]),
        ("prefix", "D", &[(1, 200), (45, 70)]),
        ("suffix", "S", &[(1, 300), (46, 80)]),
        ("suffix", "U", &[(1, 250)]),
        ("suffix", "V", &[(1, 250)]),
    ]);
    let m = model(
        p,
        &[("A", 50), ("S", 46)],
        options([1, 1, 1], [1, 1, 1], &[]),
    );
    let m = Model::with_essences(m.pool, m.ilvl, m.targets, m.options, &[1, 5, 6]);
    assert_eq!(m.classes.len(), 4); // B, C + D, U, V
    println!("{} comparisons", compare(&m, false, 5));
}

/// Three prefix targets (like the crossbow), so any fractured junk prefix is dead. No
/// desecration-only suffixes, so suffix reveals draw all three options from the normal pool.
#[test]
fn three_targets_on_one_side() {
    let p = pool(&[
        ("prefix", "A", &[(1, 100), (60, 40)]),
        ("prefix", "B", &[(1, 100), (65, 30)]),
        ("prefix", "C", &[(10, 80), (70, 20)]),
        ("prefix", "D", &[(1, 300)]),
        ("prefix", "E", &[(36, 100)]),
        ("suffix", "S", &[(1, 300), (30, 80)]),
        ("suffix", "U", &[(1, 250)]),
        ("suffix", "V", &[(1, 250)]),
        ("suffix", "W", &[(71, 100)]),
    ]);
    let m = model(
        p,
        &[("A", 60), ("B", 65), ("C", 70), ("S", 30)],
        options([3, 2, 2], [0, 0, 0], &[]),
    );
    println!("{} comparisons", compare(&m, false, 11));
}

/// Levels tracked, one bucket per distinct level and one junk class per side: here the modeler's
/// level bookkeeping is exact, so Whittling (alone and with Erasure) must match exactly. Level 1
/// ties with the Mark and level 65 with desecration-only mods.
#[test]
fn whittling_pool() {
    let p = pool(&[
        ("prefix", "A", &[(1, 100), (50, 60)]),
        ("prefix", "B", &[(1, 200), (60, 70)]),
        ("prefix", "C", &[(1, 200), (60, 70)]),
        ("prefix", "D", &[(1, 200), (60, 70)]),
        ("suffix", "S", &[(20, 300), (50, 80)]),
        ("suffix", "U", &[(1, 250), (65, 90)]),
        ("suffix", "V", &[(1, 250), (65, 90)]),
        ("suffix", "W", &[(1, 250), (65, 90)]),
    ]);
    let m = model(
        p,
        &[("A", 50), ("S", 50)],
        options([1, 1, 1], [1, 2, 1], &[20, 50, 60, 65]),
    );
    println!("{} comparisons", compare(&m, true, 19));
}

/// Items met on random crafting walks (all operations, all outcomes equally likely, so that rare
/// situations show up too) with the real PoE2DB pools. Alchemy is left out: four draws from about
/// 100 tiers are too many outcomes to enumerate.
fn check_real_pool(m: &Model, items: usize) {
    let o = Oracle::new(m);
    let ops: Vec<Op> = all_ops(m, false)
        .into_iter()
        .filter(|op| !matches!(op, Op::Alchemy))
        .collect();
    let mut rng = 0x9E37_79B9_7F4A_7C15u64;
    let mut pick = |n: usize| {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng >> 11) as usize % n
    };
    let mut seen = Vec::new();
    let start = Item {
        rarity: Rarity::Normal,
        mods: vec![],
        rune: false,
        runes: 0,
    };
    let mut it = start.clone();
    while seen.len() < items {
        let op = &ops[pick(ops.len())];
        // Restart only now and then, so that walks reach full, fractured and desecrated items.
        if matches!(op, Op::Restart) && pick(4) > 0 {
            continue;
        }
        if let Some(d) = o.apply(&it, op) {
            it = d[pick(d.len())].0.clone();
            if !seen.contains(&it) {
                seen.push(it.clone());
            }
            if o.dead(&it) {
                it = start.clone();
            }
        }
    }
    let full = seen.iter().filter(|x| x.mods.len() == 6).count();
    println!(
        "{} comparisons, {full} of {items} items full",
        compare_items(m, &seen, &ops)
    );
}

#[test]
fn real_crossbow_pool() {
    let t = [
        ("PhysicalDamage", 65),
        ("LocalPhysicalDamagePercent", 75),
        ("LocalIncreasedPhysicalDamagePercentAndAccuracyRating", 70),
        ("IncreasedAttackSpeed", 30),
    ];
    check_real_pool(&real_model(CROSSBOW, &t), 40);
}

#[test]
fn real_quiver_pool() {
    // Critical damage is a target that shares its family with a desecration-only mod.
    check_real_pool(
        &real_model(
            QUIVER,
            &[
                ("IncreasedAttackSpeed", 30),
                ("CriticalStrikeMultiplier", 44),
            ],
        ),
        40,
    );
}

#[test]
fn real_boots_pool() {
    check_real_pool(
        &real_model(
            BOOTS,
            &[
                ("MovementVelocity", 65),
                ("IncreasedLife", 60),
                ("FireResistance", 82),
            ],
        ),
        40,
    );
}

/// Desecration-only mods that share a family with a regular mod: a target (S), junk with the same
/// tiers as another group (U), and junk of the other side (B, from a suffix).
fn family_model(cuts: &[u32]) -> Model {
    let p = pool(&[
        ("prefix", "A", &[(1, 100), (50, 60)]),
        ("prefix", "B", &[(1, 200), (45, 70)]),
        ("prefix", "C", &[(1, 200), (45, 70)]),
        ("prefix", "D", &[(1, 300)]),
        ("suffix", "S", &[(1, 300), (46, 80)]),
        ("suffix", "U", &[(1, 250)]),
        ("suffix", "V", &[(1, 250)]),
        ("suffix", "W", &[(66, 120)]),
    ]);
    use poe_calc::data::Side::{Prefix, Suffix};
    // Kurgal's only suffix is of S's family: his omen stops working once S is on the item.
    let e = exclusives(&[
        (Prefix, 0, "X"),
        (Prefix, 1, "S"),
        (Suffix, 0, "U"),
        (Suffix, 0, "X"),
        (Suffix, 1, "B"),
        (Suffix, 1, "U"),
        (Suffix, 2, "S"),
    ]);
    model(
        p,
        &[("A", 50), ("S", 46)],
        options([1, 1, 0], [2, 2, 1], cuts),
    )
    .with_exclusive_families(&e)
    .unwrap()
}

#[test]
fn shared_families() {
    let m = family_model(&[]);
    assert_eq!(m.clashes.len(), 4); // S (prefix), U, B, S (suffix)
    println!("{} comparisons", compare(&m, false, 41));
    let items: Vec<Item> = Oracle::new(&m)
        .all_items()
        .into_iter()
        .step_by(61)
        .collect();
    compare_items(&m, &items, &reforge_ops(&m));
}

/// Desecration-only mods with two families, like "Strength and Dexterity" on amulets: one with a
/// target and a junk mod, one with two junk mods.
#[test]
fn mods_with_two_families() {
    let p = pool(&[
        ("prefix", "A", &[(1, 100), (50, 60)]),
        ("prefix", "B", &[(1, 200)]),
        ("prefix", "C", &[(1, 300)]),
        ("suffix", "S", &[(1, 300), (46, 80)]),
        ("suffix", "T", &[(1, 300)]),
        ("suffix", "U", &[(1, 250)]),
        ("suffix", "V", &[(1, 250)]),
        ("suffix", "W", &[(1, 120)]),
    ]);
    use poe_calc::data::Side::Suffix;
    let e = exclusives(&[
        (Suffix, 0, "S+T"),
        (Suffix, 1, "T+U"),
        (Suffix, 2, "T"),
        (Suffix, 2, "X"),
    ]);
    let m = model(p, &[("A", 50), ("S", 46)], options([0; 3], [1, 1, 2], &[]))
        .with_exclusive_families(&e)
        .unwrap();
    assert_eq!(m.clashes.len(), 3);
    println!("{} comparisons", compare(&m, false, 7));
}

/// Forgemarks: every reforge on every item, then every other operation on a sample of the reforged
/// items (which can have up to six fractured mods).
fn reforge_pool(targets: &[(&str, u32)], cuts: &[u32], stride: usize) {
    let p = pool(&[
        ("prefix", "A", &[(1, 100), (50, 60)]),
        ("prefix", "B", &[(1, 200), (45, 70)]),
        ("prefix", "C", &[(1, 200), (45, 70)]),
        ("prefix", "D", &[(38, 300), (55, 50)]),
        ("suffix", "S", &[(1, 300), (46, 80)]),
        ("suffix", "T", &[(20, 150), (72, 30)]),
        ("suffix", "U", &[(1, 250), (60, 90)]),
        ("suffix", "V", &[(55, 120)]),
    ]);
    let m = model(p, targets, options([1, 0, 2], [2, 1, 0], cuts));
    let o = Oracle::new(&m);
    let items: Vec<Item> = o.all_items().into_iter().step_by(stride).collect();
    compare_items(&m, &items, &reforge_ops(&m));
    let ops = reforge_ops(&m);
    let mut reforged: Vec<Item> = Vec::new();
    for (i, it) in items.iter().enumerate() {
        let d = o.apply(it, &ops[i % ops.len()]).unwrap_or_default();
        reforged.extend(d.into_iter().map(|x| x.0).skip(i % 7).step_by(23));
    }
    let several = reforged
        .iter()
        .filter(|x| x.mods.iter().filter(|m| m.fractured).count() > 1)
        .count();
    assert!(
        several > 100,
        "only {several} items with several fractured mods"
    );
    let step = reforged.len().div_ceil(3000);
    let sample: Vec<Item> = reforged.into_iter().step_by(step).collect();
    compare_items(&m, &sample, &[all_ops(&m, false), reforge_ops(&m)].concat());
}

#[test]
fn reforging() {
    reforge_pool(&[("A", 50), ("S", 46), ("T", 72)], &[], 31);
}

#[test]
fn reforging_with_one_target_per_side() {
    reforge_pool(&[("D", 55), ("V", 55)], &[], 37);
}

/// Crafting between forgemarking and reforging: single Forgemarks on every item, then every
/// operation on a sample of the items that have one to three of them.
fn waiting_forgemarks(m: &Model, whittle: bool, stride: usize) {
    let o = Oracle::new(m);
    let marking = forgemark_ops(m);
    let items: Vec<Item> = o.all_items().into_iter().step_by(stride).collect();
    compare_items(m, &items, &marking);
    let marks = |x: &Item| {
        let is_mark = |k| matches!(k, common::oracle::Kind::Forgemark(..));
        x.mods.iter().filter(|m| is_mark(m.kind)).count()
    };
    // Walks of up to 8 steps, which mark whatever they can.
    let ops = [all_ops(m, whittle), reforge_ops(m), marking.clone()].concat();
    let quick = |op: &&Op| {
        !matches!(
            op,
            Op::Reforge { .. } | Op::Restart | Op::Alchemy | Op::Fracture
        )
    };
    let steps: Vec<&Op> = ops.iter().filter(quick).collect();
    let mut seen: Vec<Item> = Vec::new();
    for (i, it) in items.iter().enumerate() {
        let mut it = it.clone();
        for k in 0..8 {
            let turn = i * 31 + k * 17;
            let mark = marking.iter().cycle().skip(turn % marking.len() + 1);
            let mark = mark
                .take(marking.len())
                .filter(|op| matches!(op, Op::Forgemark { .. }))
                .find_map(|op| o.apply(&it, op));
            let step = steps.iter().cycle().skip(turn * 7 % steps.len());
            let next = mark.or_else(|| step.take(steps.len()).find_map(|op| o.apply(&it, op)));
            let Some(d) = next else { break };
            it = d[turn % d.len()].0.clone();
            if marks(&it) > 0 {
                seen.push(it.clone());
            }
        }
    }
    let most = seen.iter().map(marks).max();
    assert!(most >= Some(3), "only {most:?} marks on an item");
    let step = seen.len().div_ceil(1000);
    let sample: Vec<Item> = seen.into_iter().step_by(step).collect();
    let several = sample.iter().filter(|x| marks(x) > 1).count();
    assert!(several > 100, "only {several} items with several marks");
    println!(
        "{} comparisons, {several} of {} items with several marks",
        compare_items(m, &sample, &ops),
        sample.len()
    );
}

#[test]
fn crafting_with_forgemarks_on_the_item() {
    let p = pool(&[
        ("prefix", "A", &[(1, 100), (50, 60)]),
        ("prefix", "B", &[(1, 200), (45, 70)]),
        ("prefix", "C", &[(1, 200), (45, 70)]),
        ("prefix", "D", &[(38, 300), (55, 50)]),
        ("prefix", "E", &[(50, 90)]),
        ("suffix", "S", &[(1, 300), (46, 80)]),
        ("suffix", "T", &[(20, 150), (72, 30)]),
        ("suffix", "U", &[(1, 250), (60, 90)]),
        ("suffix", "V", &[(55, 120)]),
    ]);
    let targets = [("A", 50), ("S", 46), ("T", 72)];
    let m = model(p, &targets, options([1, 0, 2], [2, 1, 0], &[]));
    let m = Model::with_essences(m.pool, m.ilvl, m.targets, m.options, &[1, 7]);
    waiting_forgemarks(&m, false, 41);
    waiting_forgemarks(&family_model(&[]), false, 61);
}

#[test]
fn whittling_with_forgemarks_on_the_item() {
    let p = pool(&[
        ("prefix", "A", &[(1, 100), (50, 60)]),
        ("prefix", "B", &[(1, 200), (60, 70)]),
        ("prefix", "C", &[(1, 200), (60, 70)]),
        ("prefix", "D", &[(1, 200), (60, 70)]),
        ("suffix", "S", &[(20, 300), (50, 80)]),
        ("suffix", "U", &[(1, 250), (65, 90)]),
        ("suffix", "V", &[(1, 250), (65, 90)]),
        ("suffix", "W", &[(1, 250), (65, 90)]),
    ]);
    let cuts = [20, 50, 60, 65];
    let m = model(
        p,
        &[("A", 50), ("S", 50)],
        options([1, 1, 1], [1, 2, 1], &cuts),
    );
    waiting_forgemarks(&m, true, 41);
}

/// Bloodmarks, alone and with Forgemarks. One bloodforged mod is a target and shares its family with a
/// normal mod, as does an unwanted one.
fn bloodmark_pool(targets: &[(&str, u32)]) {
    let mut p = pool(&[
        ("prefix", "A", &[(1, 100), (50, 60)]),
        ("prefix", "B", &[(1, 200)]),
        ("prefix", "C", &[(1, 200)]),
        ("prefix", "D", &[(38, 300)]),
        ("prefix", "E", &[(1, 90)]),
        ("suffix", "S", &[(1, 300), (46, 80)]),
        ("suffix", "T", &[(20, 150), (72, 30)]),
        ("suffix", "U", &[(1, 250)]),
        ("suffix", "V", &[(55, 120)]),
        ("suffix", "Blood T", &[(65, 1)]),
        ("suffix", "Blood U", &[(65, 1)]),
        ("suffix", "Blood X", &[(65, 1)]),
        ("suffix", "Blood Y", &[(65, 1)]),
    ]);
    let blood: Vec<usize> = (0..p.groups.len())
        .filter(|&g| p.groups[g].name.starts_with("Blood"))
        .collect();
    for &g in &blood {
        let x = &mut p.groups[g];
        x.source = Source::Bloodforged;
        x.tiers[0].weight = 0.0;
        x.families = vec![x.name[6..].to_string()];
    }
    let m = model(p, targets, options([1, 0, 2], [2, 1, 0], &[]));
    let o = Oracle::new(&m);
    let is_blood = |x: &common::oracle::Mod| matches!(x.kind, common::oracle::Kind::Regular(g, _) if blood.contains(&g));
    let items: Vec<Item> = o
        .all_items()
        .into_iter()
        .filter(|x| !x.mods.iter().any(is_blood))
        .step_by(31)
        .collect();
    let mut ops = Vec::new();
    // Two Bloodvials with different mods.
    for pool in [blood.clone(), blood[1..3].to_vec()] {
        for op in std::iter::once(reforge((0, 0), (0, 0))).chain(reforge_ops(&m)) {
            let Op::Reforge { prefix, suffix, .. } = op else {
                unreachable!()
            };
            ops.push(Op::Reforge {
                prefix,
                suffix,
                bloodmark: pool.clone(),
            });
        }
    }
    compare_items(&m, &items, &ops);
    let mut reforged: Vec<Item> = Vec::new();
    for (i, it) in items.iter().enumerate() {
        let d = o.apply(it, &ops[i % ops.len()]).unwrap_or_default();
        reforged.extend(d.into_iter().map(|x| x.0).skip(i % 3).step_by(5));
    }
    assert!(reforged.iter().all(|x| x.mods.iter().any(is_blood)));
    assert!(reforged.len() > 500, "only {} items", reforged.len());
    let step = reforged.len().div_ceil(3000);
    let sample: Vec<Item> = reforged.into_iter().step_by(step).collect();
    compare_items(&m, &sample, &[all_ops(&m, false), ops].concat());
}

#[test]
fn bloodmarks() {
    bloodmark_pool(&[("A", 50), ("Blood T", 65)]);
    bloodmark_pool(&[("S", 46), ("Blood X", 65)]);
}

/// Two catalysts; C and D only differ from B in their tags, and only one tier of S has one.
#[test]
fn catalysing_exaltation() {
    let p = pool(&[
        ("prefix", "A", &[(1, 100), (50, 60), (83, 500)]),
        ("prefix", "B", &[(1, 200), (45, 70)]),
        ("prefix", "C", &[(1, 200), (45, 70)]),
        ("prefix", "D", &[(1, 200), (45, 70)]),
        ("prefix", "E", &[(1, 200), (45, 70)]),
        ("suffix", "S", &[(1, 300), (46, 80)]),
        ("suffix", "T", &[(20, 150), (72, 30)]),
        ("suffix", "U", &[(1, 250), (60, 90)]),
        ("suffix", "V", &[(55, 120)]),
    ]);
    let p = tag(
        p,
        &[
            ("A", 1, "life"),
            ("C", 1, "life"),
            ("D", 1, "mana"),
            ("S", 46, "life"),
            ("U", 1, "life"),
            ("U", 1, "mana"),
        ],
    );
    let o = with_catalysts(options([1, 0, 2], [2, 1, 0], &[]), &["life", "mana"]);
    let m = model(p, &[("A", 50), ("S", 46)], o);
    assert_eq!(m.classes.len(), 6); // B + E, C, D, T, U, V
    let mut ops = Vec::new();
    for level in [0, 35, 50] {
        for side in SIDES {
            for count in [1, 2] {
                ops.push(exalt(level, side, count));
                ops.extend([0, 1].map(|c| catalysed(level, side, count, c)));
            }
        }
    }
    let items: Vec<Item> = Oracle::new(&m)
        .all_items()
        .into_iter()
        .step_by(19)
        .collect();
    println!("{} comparisons", compare_items(&m, &items, &ops));
}

/// Essence of the Breach (a fractured, crafted mod that raises the maximum quality) next to an
/// ordinary essence, and catalyst qualities that need it.
#[test]
fn essence_of_the_breach() {
    let mut p = pool(&[
        ("prefix", "A", &[(1, 100), (50, 60)]),
        ("prefix", "B", &[(1, 200)]),
        ("prefix", "C", &[(1, 300)]),
        ("prefix", "Breach", &[(1, 9)]),
        ("suffix", "S", &[(1, 300), (46, 80)]),
        ("suffix", "U", &[(1, 250)]),
        ("suffix", "V", &[(1, 120)]),
    ]);
    let breach = &mut p.groups[3];
    breach.source = poe_calc::data::Source::Essence;
    breach.tiers[0].weight = 0.0;
    breach.max_quality = 20;
    let p = tag(p, &[("A", 1, "life"), ("U", 1, "life")]);
    for base in [20, 40] {
        let mut o = with_catalysts(options([1, 0, 1], [0, 1, 0], &[]), &["life"; 4]);
        o.max_quality = base;
        for (c, q) in o.catalysts.iter_mut().zip([20, 40, 50, 60]) {
            c.quality = q;
            c.factor = f64::from(q) / 4.0;
        }
        let targets = model(p.clone(), &[("A", 50), ("S", 46)], o.clone()).targets;
        let m = Model::with_essences(p.clone(), 82, targets, o, &[3]);
        let mut ops = all_ops(&m, false);
        for side in SIDES {
            ops.extend((0..4).map(|c| catalysed(35, side, 1, c)));
            for (group, level) in [(3, 1), (0, 50), (4, 1)] {
                ops.push(Op::PerfectEssence {
                    group,
                    or: None,
                    level,
                    side,
                });
            }
        }
        ops.retain(|op| !matches!(op, Op::Essence { group: 3, .. }));
        let real = |it: &Item| {
            it.mods.iter().all(|x| {
                !matches!(x.kind, common::oracle::Kind::Regular(3, _))
                    || x.crafted && x.fractured && it.rarity == Rarity::Rare
            })
        };
        let items: Vec<Item> = Oracle::new(&m)
            .all_items()
            .into_iter()
            .filter(real)
            .collect();
        let items: Vec<Item> = items.into_iter().step_by(5).collect();
        println!("{} comparisons", compare_items(&m, &items, &ops));
    }
}

/// Jewels: 2 + 2 mods, groups that share a family on one side and across sides, liquid emotions with a
/// prefix and a suffix to choose from, and one of those that makes room for another mod.
#[test]
fn jewels() {
    let mut p = pool(&[
        ("prefix", "A", &[(1, 100)]),
        ("prefix", "B", &[(1, 200)]),
        ("prefix", "X1", &[(1, 70)]),
        ("prefix", "X2", &[(1, 90)]),
        ("prefix", "Hazard1", &[(1, 60)]),
        ("suffix", "S", &[(1, 300)]),
        ("suffix", "T", &[(1, 120)]),
        ("suffix", "U", &[(1, 250)]),
        ("suffix", "Hazard2", &[(1, 80)]),
        ("prefix", "Effect1", &[(1, 9)]),
        ("suffix", "Effect2", &[(1, 9)]),
        ("prefix", "Room1", &[(1, 9)]),
        ("suffix", "Room2", &[(1, 9)]),
    ]);
    for g in &mut p.groups {
        g.families = vec![g.name.trim_end_matches(['1', '2']).to_string()];
    }
    for g in &mut p.groups[9..] {
        g.source = Source::Essence;
        g.tiers[0].weight = 0.0;
    }
    p.groups[11].more_affixes = [0, 1];
    p.groups[12].more_affixes = [1, 0];
    let mut compared = 0;
    for targets in [
        &["A", "S"][..],
        &["X1", "Hazard2"],
        &["Effect1", "T"],
        &["Room1", "S", "T"],
        &["A", "S", "T", "U"],
    ] {
        let mut o = options([2, 0, 0], [1, 0, 0], &[]);
        (o.max_affixes, o.jewel) = (JEWEL_AFFIXES, true);
        let wanted: Vec<_> = targets.iter().map(|&t| (t, 1)).collect();
        let targets = model(p.clone(), &wanted, o.clone()).targets;
        let m = Model::with_essences(p.clone(), 82, targets, o, &[9, 10, 11, 12]);
        let mut ops = [all_ops(&m, false), reforge_ops(&m)].concat();
        // Not for jewels.
        ops.retain(|op| {
            !matches!(
                op,
                Op::Essence { .. } | Op::EssenceOfAbyss { .. } | Op::CraftedRune
            )
        });
        for (group, or) in [(9, Some(10)), (11, Some(12)), (0, None), (5, None)] {
            ops.push(Op::PerfectEssence {
                group,
                or,
                level: 1,
                side: None,
            });
        }
        let oracle = Oracle::new(&m);
        let family = |x: &common::oracle::Mod| match x.kind {
            common::oracle::Kind::Regular(g, _) => p.groups[g].families[0].as_str(),
            _ => "",
        };
        let real = |it: &Item| {
            let mods = &it.mods;
            !it.rune
                && mods.iter().filter(|x| x.crafted).count() <= 1
                && !(mods.iter()).any(|x| matches!(x.kind, common::oracle::Kind::Mark(_)))
                && mods.iter().all(|x| {
                    let same = mods.iter().filter(|y| family(x) == family(y)).count();
                    let emotion = ["Effect", "Room"].contains(&family(x));
                    same == 1
                        && (!emotion || x.crafted && !x.desecrated && it.rarity == Rarity::Rare)
                        && (family(x) != "Room" || x.fractured)
                })
        };
        let mut items: Vec<Item> = oracle.all_items().into_iter().filter(real).collect();
        // Items with a fifth mod.
        let room = |it: &&Item| it.mods.iter().any(|x| family(x) == "Room");
        let more: Vec<Item> = items
            .iter()
            .filter(room)
            .step_by(7)
            .filter_map(|it| oracle.apply(it, &exalt(0, None, 1)))
            .flatten()
            .map(|x| x.0)
            .filter(|it| it.mods.len() == 5)
            .collect();
        assert!(!more.is_empty());
        items = items.into_iter().step_by(3).chain(more).collect();
        compared += compare_items(&m, &items, &ops);
    }
    println!("{compared} comparisons");
}

/// Bases that change how many prefixes and suffixes an item can have.
#[test]
fn other_affix_limits() {
    let p = pool(&[
        ("prefix", "A", &[(1, 100), (50, 60)]),
        ("prefix", "B", &[(1, 200)]),
        ("prefix", "C", &[(1, 200)]),
        ("prefix", "D", &[(1, 300), (38, 50)]),
        ("prefix", "E", &[(1, 80)]),
        ("prefix", "F", &[(40, 150)]),
        ("suffix", "S", &[(1, 300), (46, 80)]),
        ("suffix", "T", &[(20, 150)]),
        ("suffix", "U", &[(1, 250)]),
        ("suffix", "V", &[(55, 120)]),
        ("suffix", "W", &[(1, 120)]),
        ("suffix", "X", &[(1, 120)]),
    ]);
    for (max_affixes, stride) in [
        ([5, 1], 29),
        ([1, 5], 29),
        ([4, 2], 53),
        ([2, 4], 53),
        ([2, 2], 17),
        ([3, 2], 31),
    ] {
        let mut options = options([1, 0, 2], [2, 1, 0], &[]);
        options.max_affixes = max_affixes;
        let m = model(p.clone(), &[("A", 50), ("S", 46)], options);
        let items: Vec<Item> = Oracle::new(&m).all_items();
        let full = |it: &Item| it.mods.len() == max_affixes.iter().sum::<usize>();
        let magic = |it: &Item| it.rarity == Rarity::Magic;
        assert!(items.iter().any(full));
        // Without room for any mod there are no Magic items; all others are compared.
        assert_eq!(items.iter().any(magic), max_affixes != [2, 2]);
        let (few, many): (Vec<Item>, Vec<Item>) =
            items.into_iter().partition(|it| it.rarity != Rarity::Rare);
        let sample: Vec<Item> = few
            .into_iter()
            .chain(many.into_iter().step_by(stride))
            .collect();
        let ops = [all_ops(&m, false), reforge_ops(&m)].concat();
        println!("{} comparisons", compare_items(&m, &sample, &ops));
    }
}

/// Fluxes between three groups like the elemental resistances, and into one with other tiers. The
/// wanted tiers differ, so more than "good" and "bad" matters. `C` is only wanted as a source.
#[test]
fn fluxes() {
    use poe_calc::model::{Conversion, Requirement};
    let tiers: &[(u32, u32)] = &[(1, 100), (24, 90), (48, 80), (71, 40)];
    let p = pool(&[
        ("suffix", "A", tiers),
        ("suffix", "B", tiers),
        ("suffix", "C", tiers),
        ("suffix", "X", &[(16, 60), (44, 30), (68, 20)]),
        ("suffix", "U", &[(1, 250)]),
        ("prefix", "P", &[(1, 100), (50, 60)]),
        ("prefix", "Q", &[(1, 200)]),
        ("prefix", "R", &[(1, 300)]),
    ]);
    let into = |to: usize, from: &[usize]| {
        let tiers = if to == 3 {
            vec![0, 0, 1, 2]
        } else {
            vec![0, 1, 2, 3]
        };
        let one = |&from| Conversion {
            from,
            to,
            tiers: tiers.clone(),
        };
        from.iter().map(one).collect::<Vec<_>>()
    };
    for (x, stride) in [(68, 3), (16, 3)] {
        // A at 48, B at 71, X at `x`, C from the lowest tier that helps.
        let c = if x == 16 { 1 } else { 48 };
        let targets = [("A", 48), ("B", 71), ("X", x), ("P", 50), ("C", c)];
        let m = model(p.clone(), &targets, options([0; 3], [0; 3], &[]));
        let each = [into(0, &[1, 2]), into(1, &[0, 2]), into(3, &[0, 1, 2])];
        let need = |i| Requirement {
            members: vec![i],
            count: 1,
        };
        let m = m.with_fluxes(&each.concat()).unwrap();
        let m = m.with_requirements((0..4).map(need).collect()).unwrap();
        assert!(m.is_helper(4) && !m.is_helper(0));
        let mut ops: Vec<Op> = each
            .map(|conversions| Op::Flux {
                conversions,
                not_with: Vec::new(),
            })
            .to_vec();
        ops.extend([all_ops(&m, false), reforge_ops(&m)].concat());
        // The fixed rule for reveals knows no sources of a flux.
        ops.retain(|op| !matches!(op, Op::Desecrate { .. }));
        let items = Oracle::new(&m).all_items();
        let items: Vec<Item> = items.into_iter().step_by(stride).collect();
        println!("{} comparisons", compare_items(&m, &items, &ops));
    }
}

/// A rune that adds mods to the pool (two of one family, one that shares its family with a normal
/// mod, one on its own), and the rune for one more suffix.
#[test]
fn runes() {
    let mut p = pool(&[
        ("prefix", "A", &[(1, 100), (50, 60)]),
        ("prefix", "B", &[(1, 200)]),
        ("prefix", "C", &[(1, 300)]),
        ("prefix", "RuneB", &[(65, 70)]),
        ("suffix", "S", &[(1, 300), (46, 80)]),
        ("suffix", "U", &[(1, 250)]),
        ("suffix", "V", &[(1, 120)]),
        ("suffix", "Fire", &[(65, 90)]),
        ("suffix", "Cold", &[(65, 90)]),
        ("suffix", "Alone", &[(65, 40)]),
        ("suffix", "W", &[(1, 120)]),
        ("suffix", "X", &[(30, 60)]),
    ]);
    for (g, family) in [(3, "B"), (7, "Mag"), (8, "Mag"), (9, "Alone")] {
        p.groups[g].source = Source::Rune(0);
        p.groups[g].families = vec![family.into()];
    }
    for (targets, suffix) in [
        (&[("A", 50), ("Fire", 65)][..], false),
        (&[("A", 50), ("Alone", 65)], true),
        (&[("RuneB", 65), ("S", 46)], true),
    ] {
        let mut m = model(p.clone(), targets, options([1, 0, 1], [0, 1, 1], &[]));
        if suffix {
            m = m.with_suffix_rune();
        }
        let mut ops = all_ops(&m, false);
        // No essence gives the mods of a rune.
        ops.retain(|op| {
            !matches!(
                op,
                Op::Essence {
                    group: 3 | 7 | 8 | 9,
                    ..
                }
            )
        });
        ops.extend(reforge_ops(&m));
        ops.extend([Op::PoolRune, Op::SuffixRune]);
        let o = Oracle::new(&m);
        let from_rune = |it: &Item| {
            (it.mods.iter())
                .filter(|x| matches!(x.kind, common::oracle::Kind::Regular(3 | 7 | 8 | 9, _)))
                .any(|_| true)
        };
        let mut items = Vec::new();
        for it in o.all_items() {
            let clash = |g: usize| {
                it.mods
                    .iter()
                    .any(|x| matches!(x.kind, common::oracle::Kind::Regular(y, _) if y == g))
            };
            if clash(1) && clash(3) || clash(7) && clash(8) {
                continue;
            }
            for runes in 0..4 {
                if (runes & 1 != 0 || !from_rune(&it)) && (runes & 2 == 0 || suffix) {
                    items.push(Item {
                        runes,
                        ..it.clone()
                    });
                }
            }
        }
        // Items with 4 suffixes come from an Exalt.
        if suffix {
            let more: Vec<Item> = (items.iter().filter(|it| it.runes == 3).step_by(7))
                .filter_map(|it| o.apply(it, &exalt(0, SUF, 1)))
                .flat_map(|d| d.into_iter().step_by(3).map(|x| x.0))
                .collect();
            items.extend(more);
        }
        let items: Vec<Item> = items.into_iter().step_by(61).collect();
        println!("{} comparisons", compare_items(&m, &items, &ops));
    }
}

/// Different mods of one family, on one side: one of them wanted, two of them, or none. The others
/// are counted as one.
#[test]
fn mods_of_one_family() {
    let mut p = pool(&[
        ("prefix", "A", &[(1, 100), (50, 60)]),
        ("prefix", "B", &[(1, 200)]),
        ("prefix", "X1", &[(1, 70), (60, 20)]),
        ("prefix", "X2", &[(1, 90), (45, 30)]),
        ("prefix", "X3", &[(20, 40)]),
        ("suffix", "S", &[(1, 300), (46, 80)]),
        ("suffix", "T", &[(1, 120)]),
        ("suffix", "Y1", &[(1, 60), (72, 25)]),
        ("suffix", "Y2", &[(1, 80), (55, 35)]),
    ]);
    for g in &mut p.groups {
        g.families = vec![g.name.trim_end_matches(['1', '2', '3']).to_string()];
    }
    let mut compared = 0;
    for (targets, classes) in [
        (&["A", "S"][..], 4), // B, X, T, Y
        (&["X1", "S"], 5),    // A, B, X, T, Y
        (&["X1", "X3", "Y2"], 6),
        (&["X1", "X2", "X3", "T"], 4),
    ] {
        let wanted: Vec<_> = targets.iter().map(|&t| (t, 1)).collect();
        let m = model(p.clone(), &wanted, options([1, 0, 1], [1, 1, 0], &[]));
        assert_eq!(m.classes.len(), classes, "{targets:?}");
        let family = |x: &common::oracle::Mod| match x.kind {
            common::oracle::Kind::Regular(g, _) => p.groups[g].families[0].as_str(),
            _ => "",
        };
        let real = |it: &Item| {
            let families = || it.mods.iter().map(family).filter(|f| !f.is_empty());
            families().all(|f| families().filter(|x| *x == f).count() == 1)
        };
        let items = Oracle::new(&m).all_items().into_iter().filter(real);
        let items: Vec<Item> = items.step_by(23).collect();
        compared += compare_items(&m, &items, &all_ops(&m, false));
    }
    println!("{compared} comparisons");
}
