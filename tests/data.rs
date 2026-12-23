//! Numbers that `03_systems.md` quotes from the PoE2DB data.

mod common;

use common::oracle::{Item, Oracle};
use common::*;
use poe_calc::data::{ModPool, Side, UNKNOWN_WEIGHT};
use poe_calc::model::{EXCLUSIVE_LEVEL, LevelFilter, MARK_LEVEL, Rarity};

/// Data rows of a TSV file, split into columns.
fn rows(text: &str) -> Vec<Vec<&str>> {
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .skip(1)
        .map(|l| l.trim_end_matches('\r').split('\t').collect())
        .collect()
}

#[test]
fn unknown_weights_become_1000() {
    assert_eq!(UNKNOWN_WEIGHT, 1000.0);
    let pool = ModPool::from_tsv(CROSSBOW).unwrap();
    let mut changed = 0;
    for r in rows(CROSSBOW) {
        let g = &pool.groups[pool.group_index(r[1]).unwrap()];
        let t = g
            .tiers
            .iter()
            .find(|t| t.level.to_string() == r[2] && t.name == r[4])
            .unwrap();
        let raw: f64 = r[3].parse().unwrap();
        assert_eq!(t.weight, if raw <= 1.0 { 1000.0 } else { raw }, "{r:?}");
        if raw <= 1.0 {
            assert_eq!(g.side, Side::Suffix);
            changed += 1;
        }
    }
    assert_eq!(changed, 11);
}

#[test]
fn attack_speed_share_of_crossbow_suffix_rolls() {
    let share = |weight: &dyn Fn(f64) -> f64| {
        let suffixes: Vec<_> = rows(CROSSBOW)
            .into_iter()
            .filter(|r| r[0] == "suffix" && r[2].parse::<u32>().unwrap() <= 82)
            .collect();
        let sum = |all: bool| {
            suffixes
                .iter()
                .filter(|r| all || r[1] == "IncreasedAttackSpeed")
                .map(|r| weight(r[3].parse().unwrap()))
                .sum::<f64>()
        };
        100.0 * sum(false) / sum(true)
    };
    let (raw, fixed) = (share(&|w| w), share(&|w| if w <= 1.0 { 1000.0 } else { w }));
    assert_eq!(format!("{raw:.1} {fixed:.1}"), "7.8 6.4");
}

#[test]
fn greater_essence_of_haste_is_the_level_30_tier() {
    let pool = ModPool::from_tsv(CROSSBOW).unwrap();
    let g = &pool.groups[pool.group_index("IncreasedAttackSpeed").unwrap()];
    let t = g.tiers.iter().find(|t| t.level == 30).unwrap();
    assert_eq!(t.name, "of Renown");
    assert!(t.stat.starts_with("(14—16)%"));
    let special = rows(CROSSBOW_SPECIAL);
    let essence = special
        .iter()
        .find(|r| r[5] == "Greater Essence of Haste")
        .unwrap();
    assert_eq!((essence[2], essence[3]), ("IncreasedAttackSpeed", "30"));
    assert_eq!(essence[6], t.stat);
}

/// Desecration-only mods per Lich [Amanamu, Ulaman, Kurgal].
fn per_lich(text: &str, side: &str) -> [usize; 3] {
    ["Amanamu", "Ulaman", "Kurgal"].map(|l| {
        rows(text)
            .iter()
            .filter(|r| r[0] == "desecrated" && r[1] == side && r[5].contains(l))
            .count()
    })
}

#[test]
fn desecration_only_mod_counts() {
    assert_eq!(per_lich(CROSSBOW_SPECIAL, "prefix"), [3, 2, 2]);
    assert_eq!(per_lich(CROSSBOW_SPECIAL, "suffix"), [2, 3, 3]);
    assert_eq!(per_lich(QUIVER_SPECIAL, "prefix"), [1, 1, 1]);
    assert_eq!(per_lich(QUIVER_SPECIAL, "suffix").iter().sum::<usize>(), 5);
}

/// Regular groups that share a family with desecration-only mods.
#[test]
fn shared_families() {
    let clashes = |mods, special| {
        let m = real_model(mods, special, &[]);
        m.clashes
            .iter()
            .map(|c| (m.pool.groups[c.group].name.clone(), c.side, c.per_lich))
            .collect::<Vec<_>>()
    };
    let s = String::from;
    assert_eq!(
        clashes(CROSSBOW, CROSSBOW_SPECIAL),
        [
            (s("GrenadeCooldownUse"), Side::Prefix, [1, 0, 0]),
            (s("CriticalStrikeMultiplier"), Side::Suffix, [0, 1, 0])
        ]
    );
    assert_eq!(
        clashes(QUIVER, QUIVER_SPECIAL),
        [
            (s("CriticalStrikeMultiplier"), Side::Suffix, [1, 0, 0]),
            (s("CriticalStrikeChanceIncrease"), Side::Suffix, [0, 0, 1])
        ]
    );
    assert_eq!(
        clashes(BOOTS, BOOTS_SPECIAL),
        [
            (s("Strength"), Side::Suffix, [1, 1, 0]),
            (s("ReducedAilmentDuration"), Side::Suffix, [0, 1, 1])
        ]
    );
}

#[test]
fn special_mod_levels() {
    for text in [CROSSBOW_SPECIAL, QUIVER_SPECIAL] {
        for r in rows(text) {
            if r[0] == "desecrated" {
                assert_eq!(r[3], EXCLUSIVE_LEVEL.to_string(), "{r:?}");
            }
            if r[5] == "Essence of the Abyss" {
                assert_eq!(r[3], MARK_LEVEL.to_string());
            }
        }
    }
}

/// Percentages of 1 / 2 / 3 desecration-only options on an empty ilvl 82 quiver.
fn quiver_split(pool: ModPool) -> String {
    let m = model(
        pool,
        &[],
        options(
            per_lich(QUIVER_SPECIAL, "prefix"),
            per_lich(QUIVER_SPECIAL, "suffix"),
            &[],
        ),
    );
    let o = Oracle::new(&m);
    let empty = Item {
        rarity: Rarity::Rare,
        mods: vec![],
        rune: false,
    };
    let weight = |prefix: bool| -> f64 {
        let side = if prefix { Side::Prefix } else { Side::Suffix };
        m.pool
            .groups
            .iter()
            .filter(|g| g.side == side)
            .flat_map(|g| &g.tiers)
            .filter(|t| t.level <= 82)
            .map(|t| t.weight)
            .sum()
    };
    let total = weight(true) + weight(false);
    let mut pct = [0.0; 4];
    for prefix in [true, false] {
        o.reveal(
            &empty,
            prefix,
            LevelFilter::NONE,
            None,
            &mut |_, special, p| pct[special] += 100.0 * p * weight(prefix) / total,
        );
    }
    assert_eq!(pct[0], 0.0);
    format!("{:.1} {:.1} {:.1}", pct[1], pct[2], pct[3])
}

/// 03_systems.md quotes the second line. The first is with PoE2DB's raw weights, before unknown weights
/// (two quiver suffix tiers) were set to 1000.
#[test]
fn quiver_reveal_split() {
    let pool = ModPool::from_tsv(QUIVER).unwrap();
    let mut raw = pool.clone();
    for t in raw
        .groups
        .iter_mut()
        .filter(|g| g.name == "AdditionalArrows")
        .flat_map(|g| &mut g.tiers)
    {
        t.weight = 1.0;
    }
    assert_eq!(quiver_split(raw), "82.2 17.2 0.6");
    assert_eq!(quiver_split(pool), "82.7 16.7 0.6");
}
