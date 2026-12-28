//! Shared helpers for the tests that check the modeler against `03_systems.md`.
//!
//! All `ModelOptions`, `Op` and `State` literals live here, so a new field needs one change only.
#![allow(dead_code)]

pub mod oracle;

use poe_calc::data::{Exclusive, ModPool, ModRow, Side, exclusives_from_rows};
use poe_calc::moddata::{ModData, repo_db};
use poe_calc::model::*;
use std::collections::HashMap;

pub const CROSSBOW: &str = "crossbow";
pub const BOOTS: &str = "boots_str";
pub const QUIVER: &str = "quiver";
pub const AMULET: &str = "amulet";

/// All mods of an item class in the database, with raw weights.
pub fn rows(class: &str) -> Vec<ModRow> {
    ModData::open(&repo_db()).unwrap().rows(class).unwrap()
}

pub fn real_pool(class: &str) -> ModPool {
    ModPool::from_rows(&rows(class)).unwrap()
}

pub const EPS: f64 = 1e-9;
pub const PRE: Option<Side> = Some(Side::Prefix);
pub const SUF: Option<Side> = Some(Side::Suffix);
pub const SIDES: [Option<Side>; 3] = [None, PRE, SUF];

/// Pool text from `(side, family, [(level, weight)])`.
pub fn pool(groups: &[(&str, &str, &[(u32, u32)])]) -> ModPool {
    let mut text = String::from("side\tfamily\tlevel\tweight\tname\tstat\n");
    for (side, family, tiers) in groups {
        for (level, weight) in *tiers {
            text += &format!("{side}\t{family}\t{level}\t{weight}\t{family}{level}\tx\n");
        }
    }
    ModPool::from_tsv(&text).unwrap()
}

pub fn options(prefix: [usize; 3], suffix: [usize; 3], cuts: &[u32]) -> ModelOptions {
    ModelOptions {
        lump_suffix_junk: false,
        lump_prefix_junk: false,
        exclusive_prefix: prefix,
        exclusive_suffix: suffix,
        exclusive_weight: 1000.0,
        level_cuts: cuts.to_vec(),
        catalysts: vec![],
        split_by_side: false,
        prefix_sets: None,
        max_quality: 20,
        max_affixes: NORMAL_AFFIXES,
        jewel: false,
    }
}

pub fn model(pool: ModPool, targets: &[(&str, u32)], options: ModelOptions) -> Model {
    let targets = targets
        .iter()
        .map(|(g, l)| TargetMod {
            group: pool.group_index(g).unwrap(),
            min_level: *l,
            label: g.to_string(),
        })
        .collect();
    Model::new(pool, 82, targets, options)
}

/// Desecration-only mods from `(side, lich, family)`.
pub fn exclusives(mods: &[(Side, usize, &str)]) -> Vec<Exclusive> {
    mods.iter()
        .map(|&(side, lich, f)| Exclusive {
            side,
            lich: Some(lich),
            families: f.split('+').map(String::from).collect(),
            stat: String::new(),
        })
        .collect()
}

/// Model of a real item class, with its desecration-only mods and their families.
pub fn real_model(class: &str, targets: &[(&str, u32)]) -> Model {
    let e = exclusives_from_rows(&rows(class)).unwrap();
    let count = |side| {
        [0, 1, 2].map(|l| {
            e.iter()
                .filter(|x| x.side == side && x.lich_slot() == l)
                .count()
        })
    };
    let m = model(
        real_pool(class),
        targets,
        options(count(Side::Prefix), count(Side::Suffix), &[]),
    );
    m.with_exclusive_families(&e).unwrap()
}

pub fn min(level: u32) -> LevelFilter {
    LevelFilter::min(level, false)
}
pub fn exalt(level: u32, side: Option<Side>, count: u8) -> Op {
    Op::Exalt {
        filter: min(level),
        side,
        count,
    }
}
pub fn annul(side: Option<Side>) -> Op {
    Op::Annul {
        side,
        desecrated_only: false,
    }
}
pub fn light() -> Op {
    Op::Annul {
        side: None,
        desecrated_only: true,
    }
}
pub fn chaos(level: u32, side: Option<Side>, whittle: bool) -> Op {
    Op::Chaos {
        filter: min(level),
        side,
        whittle,
    }
}
pub fn bone(min_level: u32, side: Option<Side>, echoes: bool, lich: Option<usize>) -> Op {
    Op::Desecrate {
        min_level,
        side,
        echoes,
        lich,
    }
}

pub fn reforge(prefix: (u8, u32), suffix: (u8, u32)) -> Op {
    let marks = |(count, min_level)| Marks { count, min_level };
    Op::Reforge {
        prefix: marks(prefix),
        suffix: marks(suffix),
        bloodmark: vec![],
    }
}

/// Every way to put a single Forgemark on a mod, and the reforge of what is marked.
pub fn forgemark_ops(m: &Model) -> Vec<Op> {
    let mut on = vec![Markable::Desecrated, Markable::Crafted];
    on.extend(m.targets.iter().map(|t| Markable::LowTier(t.group)));
    let mut ops = vec![reforge((0, 0), (0, 0))];
    for min_level in MARK_GRADES {
        ops.extend(on.iter().map(|&on| Op::Forgemark { on, min_level }));
    }
    ops
}

/// Reforges with every number of marks per side and a spread of grades.
pub fn reforge_ops(m: &Model) -> Vec<Op> {
    let mut ops = Vec::new();
    let [most_prefixes, most_suffixes] = m.options.max_affixes.map(|n| n as u8);
    for np in 0..=most_prefixes {
        for ns in 0..=most_suffixes {
            for (lp, ls) in [(0, 0), (35, 50), (50, 35)] {
                ops.push(reforge((np, lp), (ns, ls)));
            }
        }
    }
    ops
}

/// Every operation of `03_systems.md` §3 with every parameter combination it lists. Essences
/// only for mods with a class of their own (`Model::with_essences`), as the modeler requires. Reforging: `reforge_ops`.
pub fn all_ops(m: &Model, whittle: bool) -> Vec<Op> {
    let mut ops = vec![
        Op::Alchemy,
        Op::Fracture,
        Op::CraftedRune,
        light(),
        Op::Restart,
    ];
    for l in [0, 44, 70] {
        ops.push(Op::Transmute(min(l)));
        ops.push(Op::Augment(min(l)));
    }
    let shares_class = |gi: usize| {
        m.classes
            .iter()
            .any(|c| c.units.len() > 1 && c.groups().any(|g| g == gi))
    };
    for (gi, g) in m
        .pool
        .groups
        .iter()
        .enumerate()
        .filter(|x| !shares_class(x.0))
    {
        ops.extend(
            g.tiers
                .iter()
                .filter(|t| t.level <= m.ilvl)
                .map(|t| Op::Essence {
                    group: gi,
                    level: t.level,
                }),
        );
    }
    for l in [0, 35, 50] {
        ops.push(Op::Regal(min(l)));
        for side in SIDES {
            ops.push(exalt(l, side, 1));
            ops.push(exalt(l, side, 2));
            ops.push(chaos(l, side, false));
            if whittle {
                ops.push(chaos(l, side, true));
            }
        }
    }
    for side in SIDES {
        ops.push(annul(side));
        ops.push(Op::EssenceOfAbyss { side });
        for l in [0, 40] {
            for echoes in [false, true] {
                for lich in [None, Some(0), Some(1), Some(2)] {
                    ops.push(bone(l, side, echoes, lich));
                }
            }
        }
    }
    ops
}

/// Difference between two distributions over states, or None if they agree.
pub fn diff(a: &HashMap<State, f64>, b: &HashMap<State, f64>) -> Option<String> {
    for s in a.keys().chain(b.keys()) {
        let (x, y) = (
            a.get(s).copied().unwrap_or(0.0),
            b.get(s).copied().unwrap_or(0.0),
        );
        if (x - y).abs() > EPS {
            return Some(format!("{s:?}: rules {x}, modeler {y}"));
        }
    }
    None
}

/// Probability that the outcome of `op` on `s` satisfies `f`. Panics if the op is refused.
pub fn prob(m: &Model, s: &State, op: &Op, f: impl Fn(&State) -> bool) -> f64 {
    let d = m
        .apply(s, op)
        .unwrap_or_else(|| panic!("{op:?} refused on {}", m.describe(s)));
    d.iter().filter(|(x, _)| f(x)).map(|(_, p)| p).sum()
}

pub fn assert_close(got: f64, want: f64) {
    assert!((got - want).abs() < EPS, "got {got}, want {want}");
}

/// The same options with catalysts of these types, each with factor 5.
pub fn with_catalysts(options: ModelOptions, tags: &[&str]) -> ModelOptions {
    let catalysts = tags.iter().map(|t| Catalyst {
        tag: t.to_string(),
        quality: 20,
        factor: 5.0,
    });
    ModelOptions {
        catalysts: catalysts.collect(),
        ..options
    }
}

/// Give the tiers of these families from this level on a tag.
pub fn tag(mut pool: ModPool, tags: &[(&str, u32, &str)]) -> ModPool {
    for (family, level, tag) in tags {
        let g = pool.group_index(family).unwrap();
        let tiers = pool.groups[g].tiers.iter_mut();
        tiers
            .filter(|t| t.level >= *level)
            .for_each(|t| t.tags.push(tag.to_string()));
    }
    pool
}

/// An Exalt with Omen of Catalysing Exaltation.
pub fn catalysed(level: u32, side: Option<Side>, count: u8, catalyst: usize) -> Op {
    Op::Exalt {
        filter: min(level).with_catalyst(Some(catalyst)),
        side,
        count,
    }
}
