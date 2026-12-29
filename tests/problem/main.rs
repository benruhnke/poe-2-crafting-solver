//! The general setup (`problem`) has to repeat the costs of the hand-written samples.
//! Since their first version, Greater Exaltation got cheaper (one orb) and Forgemarks can wait on the item.
//! The larger ones take up to a few minutes each: `cargo test --release -- --ignored`.

mod bases;
mod essences;
mod impossible;
mod keys;
mod open;
mod recipes;
mod runes;
mod samples;
mod sides;
mod size;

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
        open: [0; 2],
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
        open: [0; 2],
        lines,
        methods,
        detail: Detail::Fast,
    }
}

const T3: [u32; 3] = [60, 60, 65];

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
        open: [0; 2],
        lines,
        methods,
        detail: Detail::Fast,
    }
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

fn target(class: &str, methods: Methods, lines: Vec<Line>) -> Problem {
    Problem {
        class: class.into(),
        ilvl: 82,
        base: None,
        base_price: 1.0,
        rising: None,
        open: [0; 2],
        lines,
        methods,
        detail: Detail::Fast,
    }
}

fn cost(d: &GameData, p: &Problem) -> f64 {
    solve(d, p, Arc::new(Control::default())).unwrap().cost()
}

fn solved(p: &Problem) -> Solved {
    solve(&data(""), p, Arc::new(Control::default())).unwrap()
}

fn uses(s: &Solved, currency: &str) -> bool {
    s.recipes
        .iter()
        .any(|r| r.items.iter().any(|i| i.item == currency))
}
