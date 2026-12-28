//! Numbers that `03_systems.md` quotes from the PoE2DB data.

mod common;

use common::oracle::{Item, Oracle};
use common::*;
use poe_calc::data::{ModPool, ModRow, Side, UNKNOWN_WEIGHT};
use poe_calc::moddata::{ModData, repo_db};
use poe_calc::model::{EXCLUSIVE_LEVEL, LevelFilter, MARK_LEVEL, Rarity};

/// The rows of the normal pool.
fn normal(class: &str) -> Vec<ModRow> {
    let mut rows = rows(class);
    rows.retain(|r| r.section == "normal");
    rows
}

#[test]
fn unknown_weights_become_1000() {
    assert_eq!(UNKNOWN_WEIGHT, 1000.0);
    let text =
        "side\tfamily\tlevel\tweight\tname\tstat\nprefix\tA\t1\t1\ta\tx\nprefix\tA\t2\t500\tb\tx\n";
    let pool = ModPool::from_tsv(text).unwrap();
    let weights: Vec<_> = pool.groups[0].tiers.iter().map(|t| t.weight).collect();
    assert_eq!(weights, [1000.0, 500.0]);
}

/// With the weights of Craft of Exile, no normal pool has an unknown weight.
#[test]
fn normal_weights_are_known() {
    for class in [CROSSBOW, QUIVER, BOOTS, AMULET] {
        assert!(normal(class).iter().all(|r| r.weight > 1.0), "{class}");
    }
}

#[test]
fn attack_speed_share_of_crossbow_suffix_rolls() {
    let sum = |family: &str| {
        normal(CROSSBOW)
            .iter()
            .filter(|r| r.side == "suffix" && r.level <= 82 && r.family.contains(family))
            .map(|r| r.weight)
            .sum::<f64>()
    };
    let share = 100.0 * sum("IncreasedAttackSpeed") / sum("");
    assert_eq!(format!("{share:.1}"), "6.8");
}

#[test]
fn greater_essence_of_haste_is_the_level_30_tier() {
    let pool = real_pool(CROSSBOW);
    let g = &pool.groups[pool.group_index("IncreasedAttackSpeed").unwrap()];
    let t = g.tiers.iter().find(|t| t.level == 30).unwrap();
    assert_eq!(t.name, "of Renown");
    assert!(t.stat.starts_with("(14—16)%"));
    let special = rows(CROSSBOW);
    let essence = special
        .iter()
        .find(|r| r.name == "Greater Essence of Haste")
        .unwrap();
    assert_eq!(
        (essence.family.as_str(), essence.level),
        ("IncreasedAttackSpeed", 30)
    );
    assert_eq!(essence.stat, t.stat);
}

/// Desecration-only mods per Lich [Amanamu, Ulaman, Kurgal].
fn per_lich(class: &str, side: &str) -> [usize; 3] {
    ["Amanamu", "Ulaman", "Kurgal"].map(|l| {
        rows(class)
            .iter()
            .filter(|r| r.section == "desecrated" && r.side == side && r.name.contains(l))
            .count()
    })
}

#[test]
fn desecration_only_mod_counts() {
    assert_eq!(per_lich(CROSSBOW, "prefix"), [3, 2, 2]);
    assert_eq!(per_lich(CROSSBOW, "suffix"), [2, 3, 3]);
    assert_eq!(per_lich(QUIVER, "prefix"), [1, 1, 1]);
    assert_eq!(per_lich(QUIVER, "suffix").iter().sum::<usize>(), 5);
}

/// Regular groups that share a family with desecration-only mods.
#[test]
fn shared_families() {
    let clashes = |class| {
        let m = real_model(class, &[]);
        m.clashes
            .iter()
            .map(|c| (m.pool.groups[c.groups[0]].name.clone(), c.side, c.per_lich))
            .collect::<Vec<_>>()
    };
    let s = String::from;
    assert_eq!(
        clashes(CROSSBOW),
        [
            (s("GrenadeCooldownUse"), Side::Prefix, [1, 0, 0]),
            (s("CriticalStrikeMultiplier"), Side::Suffix, [0, 1, 0])
        ]
    );
    assert_eq!(
        clashes(QUIVER),
        [
            (s("CriticalStrikeMultiplier"), Side::Suffix, [1, 0, 0]),
            (s("CriticalStrikeChanceIncrease"), Side::Suffix, [0, 0, 1])
        ]
    );
    assert_eq!(
        clashes(BOOTS),
        [
            (s("Strength"), Side::Suffix, [1, 1, 0]),
            (
                s("ReducedAilmentDuration: reduced Shock duration on you"),
                Side::Suffix,
                [0, 1, 1]
            )
        ]
    );
}

#[test]
fn special_mod_levels() {
    for class in [CROSSBOW, QUIVER] {
        for r in rows(class) {
            if r.section == "desecrated" {
                assert_eq!(r.level, EXCLUSIVE_LEVEL, "{r:?}");
            }
            if r.name == "Essence of the Abyss" {
                assert_eq!(r.level, MARK_LEVEL);
            }
        }
    }
}

/// Percentages of 1 / 2 / 3 desecration-only options on an empty ilvl 82 quiver.
fn quiver_split(pool: ModPool) -> String {
    let m = model(
        pool,
        &[],
        options(per_lich(QUIVER, "prefix"), per_lich(QUIVER, "suffix"), &[]),
    );
    let o = Oracle::new(&m);
    let empty = Item {
        rarity: Rarity::Rare,
        mods: vec![],
        rune: false,
        runes: 0,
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

/// 03_systems.md quotes the second line. The first treats additional arrows as (almost) impossible, as
/// PoE2DB does.
#[test]
fn quiver_reveal_split() {
    let pool = real_pool(QUIVER);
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
    assert_eq!(quiver_split(pool), "82.4 17.0 0.6");
}

#[test]
fn amulet_target_tiers() {
    let pool = real_pool(AMULET);
    let best = |family: &str| {
        let t = pool.groups[pool.group_index(family).unwrap()]
            .tiers
            .last()
            .unwrap();
        (t.level, t.weight, t.stat.clone())
    };
    let s = String::from;
    assert_eq!(
        best("IncreasedLife"),
        (60, 1000.0, s("+(140—159) to maximum Life"))
    );
    assert_eq!(
        best("MaximumLifeIncreasePercent"),
        (75, 300.0, s("(7—8)% increased maximum Life"))
    );
    assert_eq!(best("BaseSpirit"), (54, 400.0, s("+(47—50) to Spirit")));
}

/// A family can have several mods, each with its own tiers.
#[test]
fn mods_of_one_family_are_told_apart() {
    let pool = real_pool(AMULET);
    let tiers = |name: &str| -> Vec<(u32, f64, String)> {
        let g = &pool.groups[pool.group_index(name).unwrap()];
        assert_eq!(g.families, ["IncreaseSocketedGemLevel"]);
        let tiers = g.tiers.iter();
        tiers.map(|t| (t.level, t.weight, t.stat.clone())).collect()
    };
    for (kind, first) in [
        ("Spell", 10),
        ("Melee", 5),
        ("Projectile", 5),
        ("Minion", 5),
    ] {
        let text = format!("to Level of all {kind} Skills");
        let want = [(first, 500.0, 1), (41, 250.0, 2), (75, 100.0, 3)];
        let want = want.map(|(level, weight, n)| (level, weight, format!("+{n} {text}")));
        assert_eq!(tiers(&format!("IncreaseSocketedGemLevel: {text}")), want);
    }
    // The same mod, although the text differs.
    let bolts = real_pool(CROSSBOW);
    let bolts = &bolts.groups[bolts.group_index("AdditionalAmmo").unwrap()];
    assert_eq!(bolts.tiers.len(), 2);
}

/// Each tier of a mod is better than the one before.
#[test]
fn better_tiers_have_higher_numbers() {
    let db = ModData::open(&repo_db()).unwrap();
    let highest = |stat: &str| -> f64 {
        let numbers = stat.split(|c: char| !(c.is_ascii_digit() || c == '.'));
        let numbers = numbers.filter_map(|n| n.parse().ok());
        numbers.fold(1.0, f64::max)
    };
    for class in db.solver_classes().unwrap() {
        if class.category == "Jewels" {
            continue;
        }
        for g in ModPool::from_rows(&db.rows(&class.id).unwrap())
            .unwrap()
            .groups
        {
            for t in g.tiers.windows(2) {
                let [a, b] = [&t[0], &t[1]].map(|t| highest(&t.stat));
                assert!(a <= b && t[0].level <= t[1].level, "{}: {t:?}", class.id);
            }
        }
    }
}
