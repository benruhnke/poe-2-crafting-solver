//! poe_calc: expected-cost models of Path of Exile 2 crafting.
//!
//! * `data`  – modifier pools and price lists.
//! * `moddata` – reads mods from the modifier database.
//! * `prices` – current prices from poe.ninja, with a local cache.
//! * `model` – projected item states and crafting action kernels.
//! * `solve` – Markov decision process: policy evaluation, optimization, simulation.
//! * `problem` – general setup: from a target item and allowed methods to a solved model.
//! * `solution` – solved problems as compact files (cache), with the overview numbers.
//! * `craft` – a concrete item that follows a solution step by step.
//! * `trade` – links to searches on the trade site.

pub mod craft;
pub mod data;
pub mod finish;
pub mod import;
pub mod lock;
pub mod moddata;
pub mod model;
pub mod prices;
pub mod problem;
pub mod repeat;
pub mod rising;
pub mod solution;
pub mod solve;
pub mod text;
pub mod trade;

#[cfg(test)]
mod tests {
    use super::data::*;
    use super::model::*;

    const POOL: &str = "side\tfamily\tlevel\tweight\tname\tstat\n\
        prefix\tA\t1\t100\ta1\tx\n\
        prefix\tA\t50\t100\ta2\tx\n\
        prefix\tB\t1\t200\tb1\tx\n\
        prefix\tC\t1\t200\tc1\tx\n\
        suffix\tS\t1\t300\ts1\tx\n";

    fn model() -> Model {
        let pool = ModPool::from_tsv(POOL).unwrap();
        let a = pool.group_index("A").unwrap();
        Model::new(
            pool,
            82,
            vec![TargetMod {
                group: a,
                min_level: 50,
                label: "a".into(),
            }],
            ModelOptions {
                lump_suffix_junk: false,
                lump_prefix_junk: false,
                exclusive_prefix: [1, 0, 0],
                exclusive_suffix: [1, 0, 0],
                exclusive_weight: 1000.0,
                level_cuts: vec![],
                catalysts: vec![],
                split_by_side: false,
                prefix_sets: None,
                max_quality: 20,
                max_affixes: NORMAL_AFFIXES,
                jewel: false,
            },
        )
    }

    #[test]
    fn identical_groups_are_lumped() {
        let m = model();
        // B and C have identical signatures -> one class of size 2; S its own class.
        assert_eq!(m.classes.len(), 2);
        assert_eq!(m.classes.iter().map(|c| c.units.len()).max(), Some(2));
    }

    #[test]
    fn add_probabilities_are_weight_proportional() {
        let m = model();
        let mut s = m.start();
        s.rarity = Rarity::Rare;
        let d = m.add_dist(&s, LevelFilter::NONE, Some(super::data::Side::Prefix));
        let p_good: f64 = d
            .iter()
            .filter(|(x, _)| x.tgt[0] == GOOD)
            .map(|(_, p)| p)
            .sum();
        assert!((p_good - 100.0 / 600.0).abs() < 1e-12);
        // A Perfect-style filter leaves out the lower tier of A. The only tiers of B and C stay.
        let d = m.add_dist(&s, LevelFilter::min(50), Some(super::data::Side::Prefix));
        let p = |tier: u8| {
            let same = d.iter().filter(|(x, _)| x.tgt[0] == tier);
            same.map(|(_, p)| p).sum::<f64>()
        };
        assert!((p(GOOD) - 100.0 / 500.0).abs() < 1e-12);
        assert_eq!(p(BAD), 0.0);
    }

    #[test]
    fn annul_is_uniform() {
        let m = model();
        let mut s = m.start();
        s.rarity = Rarity::Rare;
        s.tgt[0] = GOOD;
        let bc = m.classes.iter().position(|c| c.units.len() == 2).unwrap();
        s.junk[bc] = 2;
        s.hist[0] = 2; // levels not tracked: hist = removable junk per side
        let d = m.remove_dist(&s, None, false);
        let p_lose_target: f64 = d
            .iter()
            .filter(|(x, _)| x.tgt[0] == ABSENT)
            .map(|(_, p)| p)
            .sum();
        assert!((p_lose_target - 1.0 / 3.0).abs() < 1e-12);
    }

    #[test]
    fn fractured_mod_cannot_be_removed() {
        let m = model();
        let mut s = m.start();
        s.rarity = Rarity::Rare;
        s.tgt[0] = GOOD;
        let bc = m.classes.iter().position(|c| c.units.len() == 2).unwrap();
        let sc = m.classes.iter().position(|c| c.units.len() == 1).unwrap();
        s.junk[bc] = 2;
        s.junk[sc] = 1;
        s.hist = vec![2, 1].into();
        // 4 mods -> fracture is uniform: 1/4 on the target.
        let d = m.apply(&s, &Op::Fracture).unwrap();
        let p_t: f64 = d
            .iter()
            .filter(|(x, _)| m.fractured(x) == Fractured::Target(0))
            .map(|(_, p)| p)
            .sum();
        assert!((p_t - 0.25).abs() < 1e-12);
        let mut f = s.clone();
        f.frac = 1; // target 0 fractured
        let d = m.remove_dist(&f, None, false);
        assert!(d.iter().all(|(x, _)| x.tgt[0] == GOOD));
        assert!(m.apply(&f, &Op::Fracture).is_none());
        // Fractured junk prefix: only one of the two B/C mods can be removed.
        let mut g = s.clone();
        g.tgt[0] = ABSENT;
        g.frac = (1 + m.targets.len() + bc) as u8;
        g.hist[0] = 1;
        let d = m.remove_dist(&g, Some(super::data::Side::Prefix), false);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].0.junk[bc], 1);
    }

    #[test]
    fn reveal_draws_two_regular_options_without_replacement() {
        let m = model();
        let mut s = m.start();
        s.rarity = Rarity::Rare;
        // Prefix entities: A (200, half good), B and C (200 each). P(A offered) = 1 - 2/3 * 1/2 = 2/3.
        let r = m.reveal(
            &s,
            super::data::Side::Prefix,
            LevelFilter::NONE,
            false,
            None,
        );
        let p_good: f64 = r
            .iter()
            .filter(|(k, _)| *k == Some(0))
            .map(|(_, p)| p)
            .sum();
        assert!((p_good - 1.0 / 3.0).abs() < 1e-12, "{p_good}");
        let r = m.reveal(&s, super::data::Side::Prefix, LevelFilter::NONE, true, None);
        let p_good: f64 = r
            .iter()
            .filter(|(k, _)| *k == Some(0))
            .map(|(_, p)| p)
            .sum();
        assert!((p_good - 5.0 / 9.0).abs() < 1e-12, "{p_good}");
    }

    #[test]
    fn mark_is_replaced_by_desecration_and_light_removes_desecrated() {
        use super::data::Side;
        let m = model();
        let mut s = m.start();
        s.rarity = Rarity::Rare;
        let bc = m.classes.iter().position(|c| c.units.len() == 2).unwrap();
        s.junk[bc] = 2;
        s.abyss = m.encode_abyss(Abyss::Mark(Side::Prefix));
        assert_eq!(m.count(&s, Side::Prefix), 3);
        let d = m
            .apply(
                &s,
                &Op::Desecrate {
                    min_level: 0,
                    side: None,
                    echoes: false,
                    lich: None,
                },
            )
            .unwrap();
        for (x, _) in &d {
            assert_eq!(m.count(x, Side::Prefix), 3); // the Mark's slot is reused, nothing removed
            assert!(m.abyss(x).is_desecrated());
            assert_eq!(x.junk[bc], 2);
        }
        let good = d.iter().find(|(x, _)| x.tgt[0] == GOOD).unwrap().0.clone();
        let l = m
            .apply(
                &good,
                &Op::Annul {
                    side: None,
                    desecrated_only: true,
                },
            )
            .unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].0.tgt[0], ABSENT);
        assert_eq!(l[0].0.junk[bc], 2);
        assert_eq!(m.abyss(&l[0].0), Abyss::None);
    }

    #[test]
    fn desecrated_mods_are_not_fracturable() {
        let m = model();
        let mut s = m.start();
        s.rarity = Rarity::Rare;
        s.tgt[0] = GOOD;
        let bc = m.classes.iter().position(|c| c.units.len() == 2).unwrap();
        let sc = m.classes.iter().position(|c| c.units.len() == 1).unwrap();
        s.junk[bc] = 2;
        s.junk[sc] = 1;
        s.abyss = m.encode_abyss(Abyss::Target(0));
        // 4 mods, but only 3 fracturable.
        assert!(m.apply(&s, &Op::Fracture).is_none());
    }

    #[test]
    fn greater_exaltation_with_side_omen_needs_room_for_both() {
        use super::data::Side;
        let m = model();
        let mut s = m.start();
        s.rarity = Rarity::Rare;
        let op = Op::Exalt {
            filter: LevelFilter::NONE,
            side: Some(Side::Prefix),
            count: 2,
        };
        let d = m.apply(&s, &op).unwrap();
        assert!(
            d.iter()
                .all(|(x, _)| m.count(x, Side::Prefix) == 2 && m.count(x, Side::Suffix) == 0)
        );
        let bc = m.classes.iter().position(|c| c.units.len() == 2).unwrap();
        s.junk[bc] = 2;
        assert!(m.apply(&s, &op).is_none());
    }

    #[test]
    fn lich_omen_blocks_other_liches() {
        use super::data::Side;
        let pool = ModPool::from_tsv(POOL).unwrap();
        let a = pool.group_index("A").unwrap();
        // 1 Amanamu + 4 Kurgal prefixes. With Liege (Amanamu) the Kurgal mods are blocked, so both
        // free options are regular (A, B, C): same odds as the plain test pool with 1 exclusive.
        let opts = ModelOptions {
            lump_suffix_junk: false,
            lump_prefix_junk: false,
            exclusive_prefix: [1, 0, 4],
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
        let m = Model::new(
            pool,
            82,
            vec![TargetMod {
                group: a,
                min_level: 50,
                label: "a".into(),
            }],
            opts,
        );
        let mut s = m.start();
        s.rarity = Rarity::Rare;
        let good = |r: Vec<(Option<usize>, f64)>| {
            r.iter()
                .filter(|(k, _)| *k == Some(0))
                .map(|(_, p)| p)
                .sum::<f64>()
        };
        assert!(
            (good(m.reveal(&s, Side::Prefix, LevelFilter::NONE, false, Some(0))) - 1.0 / 3.0).abs()
                < 1e-12
        );
        assert!(
            good(m.reveal(&s, Side::Prefix, LevelFilter::NONE, false, None)) < 1.0 / 3.0 - 0.05
        );
    }

    fn leveled_model() -> Model {
        let pool = ModPool::from_tsv(POOL).unwrap();
        let a = pool.group_index("A").unwrap();
        let opts = ModelOptions {
            lump_suffix_junk: false,
            lump_prefix_junk: false,
            exclusive_prefix: [1, 0, 0],
            exclusive_suffix: [1, 0, 0],
            exclusive_weight: 1000.0,
            level_cuts: vec![2, 50],
            catalysts: vec![],
            split_by_side: false,
            prefix_sets: None,
            max_quality: 20,
            max_affixes: NORMAL_AFFIXES,
            jewel: false,
        };
        Model::new(
            pool,
            82,
            vec![TargetMod {
                group: a,
                min_level: 50,
                label: "a".into(),
            }],
            opts,
        )
    }

    #[test]
    fn whittling_removes_lowest_level_mod() {
        use super::data::Side;
        let m = leveled_model();
        let mut s = m.start();
        s.rarity = Rarity::Rare;
        // Good target "a" (level 50 -> bucket 2) and one junk suffix S (level 1 -> bucket 1).
        s.tgt[0] = GOOD;
        s.tgt_lvl[0] = m.bucket(50) as u8;
        let sc = m
            .classes
            .iter()
            .position(|c| c.side == Side::Suffix)
            .unwrap();
        s.junk[sc] = 1;
        s.hist[m.n_buckets() + m.bucket(1)] = 1;
        let d = m.whittle_dist(&s, None);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].0.tgt[0], GOOD);
        assert_eq!(d[0].0.junk[sc], 0);
        // Add the Mark (level 1): it ties with the level-1 junk suffix, so each goes with 1/2.
        s.abyss = m.encode_abyss(Abyss::Mark(Side::Prefix));
        let d = m.whittle_dist(&s, None);
        assert_eq!(d.len(), 2);
        assert!(
            d.iter()
                .all(|(x, p)| (p - 0.5).abs() < 1e-12 && x.tgt[0] == GOOD)
        );
        // With Dextral Erasure only the suffix side counts.
        let d = m.whittle_dist(&s, Some(Side::Suffix));
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].0.junk[sc], 0);
    }

    #[test]
    fn level_histogram_stays_consistent() {
        use super::data::Side;
        let m = leveled_model();
        let mut s = m.start();
        s.rarity = Rarity::Rare;
        let check = |x: &State| {
            for sd in [Side::Prefix, Side::Suffix] {
                let junk: usize = m
                    .classes
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.side == sd)
                    .map(|(ci, _)| x.junk[ci] as usize)
                    .sum();
                let b = m.n_buckets();
                let off = if sd == Side::Prefix { 0 } else { b };
                let h: usize = x.hist[off..off + b].iter().map(|&v| v as usize).sum();
                assert_eq!(junk, h);
            }
        };
        let mut d = vec![(s, 1.0)];
        for op in [
            Op::Exalt {
                filter: LevelFilter::NONE,
                side: None,
                count: 2,
            },
            Op::Chaos {
                filter: LevelFilter::NONE,
                side: None,
                whittle: false,
            },
            Op::Exalt {
                filter: LevelFilter::NONE,
                side: None,
                count: 1,
            },
            Op::Chaos {
                filter: LevelFilter::NONE,
                side: None,
                whittle: true,
            },
            Op::Annul {
                side: None,
                desecrated_only: false,
            },
        ] {
            let mut nd = Vec::new();
            for (x, p) in d {
                match m.apply(&x, &op) {
                    Some(y) => nd.extend(y.into_iter().map(|(z, q)| (z, p * q))),
                    None => nd.push((x, p)),
                }
            }
            nd.iter().for_each(|(x, _)| check(x));
            let tot: f64 = nd.iter().map(|x| x.1).sum();
            assert!((tot - 1.0).abs() < 1e-9);
            d = nd;
        }
    }

    fn marks(count: u8, min_level: u32) -> Marks {
        Marks { count, min_level }
    }

    /// Rare with junk prefixes B and C, junk suffix S.
    fn rare_with_junk(m: &Model) -> (State, usize, usize) {
        let mut s = m.start();
        s.rarity = Rarity::Rare;
        let bc = m.classes.iter().position(|c| c.units.len() == 2).unwrap();
        let sc = m.classes.iter().position(|c| c.units.len() == 1).unwrap();
        s.junk[bc] = 2;
        s.junk[sc] = 1;
        s.hist = vec![2, 1].into();
        (s, bc, sc)
    }

    #[test]
    fn reforge_rolls_marked_mods_on_the_same_side_and_fractures_them() {
        let m = model();
        let (s, bc, sc) = rare_with_junk(&m);
        // One of B/C is marked. The pool is then A (100 good + 100 bad) and the freed group (200).
        let d = m
            .apply(
                &s,
                &Op::Reforge {
                    prefix: marks(1, 0),
                    suffix: Marks::NONE,
                    bloodmark: vec![],
                },
            )
            .unwrap();
        let p = |f: &dyn Fn(&State) -> bool| {
            d.iter().filter(|(x, _)| f(x)).map(|(_, p)| p).sum::<f64>()
        };
        assert!((p(&|x| x.tgt[0] == GOOD) - 0.25).abs() < 1e-12);
        assert!((p(&|x| x.tgt[0] == BAD) - 0.25).abs() < 1e-12);
        assert!((p(&|x| x.junk[bc] == 2) - 0.5).abs() < 1e-12);
        for (x, _) in &d {
            assert_eq!(m.total_mods(x), 3);
            assert_eq!(x.junk[sc], 1);
            assert!(m.has_fracture(x));
            assert!(x.locked.is_empty()); // a single fractured mod is stored in `frac`
            // The unmarked mods stay removable, the reforged one is not.
            assert_eq!(
                x.hist.to_vec(),
                vec![if x.junk[bc] == 2 { 1 } else { x.junk[bc] }, 1]
            );
            assert_eq!(m.is_dead(x), x.tgt[0] == BAD);
            if x.tgt[0] == GOOD {
                assert!(
                    m.remove_dist(x, None, false)
                        .iter()
                        .all(|(y, _)| y.tgt[0] == GOOD)
                );
            }
        }
        // A Perfect Forgemark (min level 50) leaves the good tier of A and the only one of B or C.
        let d = m
            .apply(
                &s,
                &Op::Reforge {
                    prefix: marks(1, 50),
                    suffix: Marks::NONE,
                    bloodmark: vec![],
                },
            )
            .unwrap();
        let p = |tier: u8| {
            let same = d.iter().filter(|(x, _)| x.tgt[0] == tier);
            same.map(|(_, p)| p).sum::<f64>()
        };
        assert!((p(GOOD) - 100.0 / 300.0).abs() < 1e-12);
        assert_eq!(p(BAD), 0.0);
    }

    #[test]
    fn reforge_draws_marks_without_replacement() {
        let m = model();
        let (s, _, _) = rare_with_junk(&m);
        // Both prefixes marked: A, B, C (200 each) are free, 2 draws. P(A drawn) = 2/3, half good.
        let d = m
            .apply(
                &s,
                &Op::Reforge {
                    prefix: marks(2, 0),
                    suffix: marks(1, 0),
                    bloodmark: vec![],
                },
            )
            .unwrap();
        let good: f64 = d
            .iter()
            .filter(|(x, _)| x.tgt[0] == GOOD)
            .map(|(_, p)| p)
            .sum();
        assert!((good - 1.0 / 3.0).abs() < 1e-12, "{good}");
        assert!((d.iter().map(|x| x.1).sum::<f64>() - 1.0).abs() < 1e-12);
        for (x, _) in &d {
            assert_eq!(x.locked.iter().sum::<u8>(), 3);
            assert_eq!(x.hist.to_vec(), vec![0, 0]);
            assert!(m.remove_dist(x, None, false).is_empty());
        }
    }

    #[test]
    fn reforge_needs_an_unfractured_item_with_enough_unwanted_mods() {
        let m = model();
        let (s, bc, _) = rare_with_junk(&m);
        let one = Op::Reforge {
            prefix: marks(1, 0),
            suffix: Marks::NONE,
            bloodmark: vec![],
        };
        assert!(
            m.apply(
                &s,
                &Op::Reforge {
                    prefix: marks(3, 0),
                    suffix: Marks::NONE,
                    bloodmark: vec![]
                }
            )
            .is_none()
        );
        assert!(
            m.apply(
                &s,
                &Op::Reforge {
                    prefix: Marks::NONE,
                    suffix: Marks::NONE,
                    bloodmark: vec![]
                }
            )
            .is_none()
        );
        // Good targets are never marked.
        let mut g = m.start();
        g.rarity = Rarity::Rare;
        g.tgt[0] = GOOD;
        assert!(m.apply(&g, &one).is_none());
        // Any fractured mod blocks Forgemarks, and a reforged item can't be fractured or reforged again.
        let mut f = s.clone();
        f.frac = m.encode_fractured(Fractured::Class(bc));
        f.hist[0] = 1;
        assert!(m.apply(&f, &one).is_none());
        for (x, _) in m.apply(&s, &one).unwrap() {
            assert!(m.apply(&x, &one).is_none());
        }
    }

    #[test]
    fn reforge_replaces_bad_targets_and_desecrated_mods_first() {
        use super::data::Side;
        let m = model();
        let (mut s, bc, _) = rare_with_junk(&m);
        s.junk[bc] = 1;
        s.hist[0] = 1;
        s.tgt[0] = BAD;
        s.abyss = m.encode_abyss(Abyss::Exclusive(Side::Prefix));
        let one = Op::Reforge {
            prefix: marks(1, 0),
            suffix: Marks::NONE,
            bloodmark: vec![],
        };
        let d = m.apply(&s, &one).unwrap();
        assert!(
            d.iter()
                .all(|(x, _)| m.abyss(x) == Abyss::Exclusive(Side::Prefix) && x.junk[bc] >= 1)
        );
        assert!(d.iter().any(|(x, _)| x.tgt[0] == GOOD));
        s.tgt[0] = GOOD;
        let d = m.apply(&s, &one).unwrap();
        assert!(
            d.iter()
                .all(|(x, _)| m.abyss(x) == Abyss::None && x.tgt[0] == GOOD && x.junk[bc] == 2)
        );
    }

    #[test]
    fn alchemy_clears_magic_items() {
        let m = model();
        let mut s = m.start();
        s.rarity = Rarity::Magic;
        s.tgt[0] = GOOD;
        let d = m.apply(&s, &Op::Alchemy).unwrap();
        assert!(
            d.iter()
                .all(|(x, _)| m.total_mods(x) == 4 && x.rarity == Rarity::Rare)
        );
    }

    #[test]
    fn geometric_loop_matches_closed_form() {
        // Chaos with a single removable prefix slot behaves like a geometric loop.
        use super::solve::Mdp;
        let m = model();
        let actions = vec![
            Action {
                name: "Alchemy".into(),
                op: Op::Alchemy,
                cost: 1.0,
            },
            Action {
                name: "Restart".into(),
                op: Op::Restart,
                cost: 1.0,
            },
        ];
        let mdp = Mdp::build(&m, &actions);
        let pol = mdp
            .policy_from_rule(|s| {
                if s.rarity == Rarity::Normal {
                    "Alchemy"
                } else {
                    "Restart"
                }
            })
            .unwrap();
        let all = vec![true; mdp.states.len()];
        let v = mdp.evaluate(&pol, &all).unwrap();
        // P(success per alchemy) = P(A good appears in 4 adds); cost per cycle = 2 on failure, 1 on success.
        let p: f64 = {
            let s0 = {
                let mut x = m.start();
                x.rarity = Rarity::Normal;
                x
            };
            let d = m.apply(&s0, &Op::Alchemy).unwrap();
            d.iter()
                .filter(|(x, _)| m.is_success(x))
                .map(|(_, p)| p)
                .sum()
        };
        let expected = (1.0 + (1.0 - p) * 1.0) / p;
        assert!(
            (v[mdp.start] - expected).abs() / expected < 1e-8,
            "{} vs {}",
            v[mdp.start],
            expected
        );
    }
}
