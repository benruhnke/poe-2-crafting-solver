//! Jewels: no tiers, 2 + 2 mods, liquid emotions, desecration without Liches.

use poe_calc::data::{Side, Source};
use poe_calc::moddata::repo_db;
use poe_calc::model::{Op, Rarity};
use poe_calc::prices::PriceSet;
use poe_calc::problem::*;
use poe_calc::solve::Control;
use std::collections::BTreeSet;
use std::sync::Arc;

fn data() -> GameData {
    GameData::load(&repo_db(), &PriceSet::built_in()).unwrap()
}

fn jewel(class: &str, forgemarks: bool, lines: &[(usize, &[&str])]) -> Problem {
    let wanted = |f: &&str| Wanted {
        group: f.to_string(),
        min_level: 1,
    };
    Problem {
        class: class.into(),
        ilvl: 82,
        base: None,
        base_price: 1.0,
        rising: None,
        open: [0; 2],
        lines: (lines.iter())
            .map(|(count, mods)| Line {
                count: *count,
                mods: mods.iter().map(wanted).collect(),
            })
            .collect(),
        methods: Methods {
            essences: true,
            desecration: true,
            forgemarks,
            ..Methods::default()
        },
        detail: Detail::Fast,
    }
}

const MORE_SUFFIXES: &str = "Potent Liquid Contempt: +1 Suffix Modifier allowed";
const SUFFIX_EFFECT: &str = "Potent Liquid Ferocity: (40—60)% increased Effect of Suffixes";

const CRIT: &[&str] = &["CriticalStrikeMultiplier"];
const SHIELD: &[&str] = &["EnergyShieldPercent"];
const CAST: &[&str] = &["IncreasedCastSpeed"];
const COLD: &[&str] = &["MaximumColdResist"];

fn cost(p: &Problem) -> f64 {
    let s = solve(&data(), p, Arc::new(Control::default())).unwrap();
    s.cost()
}

/// Every mod can be chosen on its own, and emotions give mods of the normal pool where they can.
#[test]
fn mods_of_jewels() {
    let d = data();
    for (id, normal, only_emotions) in [("ruby", 53, 5), ("emerald", 76, 6), ("sapphire", 60, 5)] {
        let c = d.class(id).unwrap();
        assert!(c.is_jewel());
        let count = |s: Source| c.pool.groups.iter().filter(|g| g.source == s).count();
        assert_eq!(count(Source::Normal), normal, "{id}");
        assert_eq!(count(Source::Essence), only_emotions, "{id}");
        assert_eq!(count(Source::Desecration(None)), 30, "{id}");
        assert!(c.pool.groups.iter().all(|g| g.tiers.len() == 1));
        assert_eq!(c.essences.len(), 15, "{id}");
        assert!(c.essences.iter().all(|e| e.perfect));
        assert_eq!(c.bases[0].max_affixes(), [2, 2]);
    }
    // One family with a prefix and a suffix.
    let emerald = d.class("emerald").unwrap();
    let hazards = emerald.pool.groups.iter();
    let hazards = hazards.filter(|g| g.families == ["HazardRearmChance"]);
    let sides: Vec<Side> = hazards.map(|g| g.side).collect();
    assert!(sides.contains(&Side::Prefix) && sides.contains(&Side::Suffix));
}

/// Only currencies that work on jewels are offered.
#[test]
fn methods_for_jewels() {
    let d = data();
    let p = jewel("sapphire", true, &[(1, SHIELD), (1, CRIT)]);
    let recipes = p.recipes(&d).unwrap();
    let mut items: Vec<&str> = recipes
        .iter()
        .flat_map(|r| &r.items)
        .map(|i| &i.item[..])
        .collect();
    items.sort_unstable();
    items.dedup();
    let has = |x: &str| items.iter().any(|i| i.contains(x));
    for x in [
        "Preserved Cranium",
        "Raw Bloodstone",
        "Diluted Liquid Ire",
        "Concentrated Liquid Fear",
    ] {
        assert!(has(x), "{x}");
    }
    for x in [
        "Greater ",
        "Perfect ",
        "Crystallisation",
        "Essence",
        "Liege",
        "Contempt",
    ] {
        let left = items.iter().filter(|i| **i != "Omen of Greater Exaltation");
        assert!(!left.into_iter().any(|i| i.contains(x)), "{x}");
    }
}

/// Potent Liquid Contempt is offered where a third mod on a side needs it, and only then.
#[test]
fn a_third_suffix() {
    let d = data();
    let three = [(1, SHIELD), (1, CRIT), (1, CAST), (1, COLD)];
    let p = jewel("sapphire", false, &three);
    p.check(&d).unwrap();
    let recipes = p.recipes(&d).unwrap();
    let both = |r: &Recipe| matches!(r.action.op, Op::PerfectEssence { or: Some(_), .. });
    assert_eq!(recipes.iter().filter(|r| both(r)).count(), 1);
    // The mod itself as a target changes nothing: the item has it anyway.
    let mut named = p.clone();
    named.lines.push(
        jewel("sapphire", false, &[(1, &[MORE_SUFFIXES])])
            .lines
            .remove(0),
    );
    let (a, b) = (cost(&p), cost(&named));
    assert!((a - b).abs() < 1e-3 * a, "{a} {b}");
    // Much harder than the same without the third suffix.
    assert!(a > 10.0 * cost(&jewel("sapphire", false, &three[..3])));

    let error = |lines: &[(usize, &[&str])]| jewel("sapphire", false, lines).check(&d).unwrap_err();
    let damage: &[&str] = &["WeaponCasterDamagePrefix"];
    let more = |x: &'static [&'static str]| [&three[..], &[(1, x)]].concat();
    assert!(error(&more(damage)).contains("no room"));
    assert!(error(&more(&["StunThresholdfromEnergyShield"])).contains("only has room for 3"));
    let effect: &[&str] = &[SUFFIX_EFFECT];
    assert!(error(&[(1, effect), three[1], three[2], three[3]]).contains("only have one mod"));
    assert!(error(&[(1, effect), (1, &[MORE_SUFFIXES])]).contains("only have one mod"));
}

/// By hand: the emotion that gives a prefix or a suffix, and the prefix is wanted. Best is an item
/// with 2 suffixes and 1 prefix. If it loses the prefix (1/3), only a prefix fits, otherwise it is
/// 50:50. So 2/3 of the tries work, and the rest costs little.
#[test]
fn emotion_with_two_mods() {
    let d = data();
    let p = jewel("sapphire", false, &[(1, &[SUFFIX_EFFECT])]);
    let ferocity = d.prices.get("Potent Liquid Ferocity").unwrap();
    let c = cost(&p);
    assert!(c > 1.5 * ferocity && c < 1.5 * (ferocity + 5.0), "{c}");
}

/// "Fast" counts unwanted mods only per side, "Detailed" tells unwanted prefixes apart.
#[test]
fn fast_is_close() {
    for lines in [
        &[(1, SHIELD), (1, CRIT), (1, CAST)][..],
        &[
            (
                1,
                &["DamageForm: (5—15)% increased Damage with Plant Skills"][..],
            ),
            (1, CRIT),
        ],
    ] {
        let mut p = jewel("sapphire", true, lines);
        let fast = cost(&p);
        p.detail = Detail::Fine;
        let fine = cost(&p);
        assert!((fast / fine - 1.0).abs() < 0.02, "{fast} {fine}");
    }
}

/// A Diamond has the mods of the other three. Those that several of them have count once.
#[test]
fn diamond() {
    let d = data();
    let names = |id: &str| -> BTreeSet<String> {
        let groups = &d.class(id).unwrap().pool.groups;
        assert!(groups.iter().all(|g| match g.source {
            Source::Normal => g.tiers[0].weight == 100.0,
            _ => true,
        }));
        let normal = |s| matches!(s, Source::Normal | Source::Desecration(_));
        let groups = groups.iter().filter(|g| normal(g.source));
        // A family can have several mods, then the name contains the text.
        let name = |g: &poe_calc::data::Group| format!("{:?} {:?} {}", g.side, g.source, g.name);
        groups.map(name).collect()
    };
    let diamond = names("diamond");
    assert_eq!(diamond.len(), 158 + 30);
    let sum: usize = ["ruby", "emerald", "sapphire"]
        .iter()
        .map(|id| names(id).len())
        .sum();
    assert_eq!(sum, 189 + 90);
    let class = d.class("diamond").unwrap();
    assert_eq!(class.essences.len(), 5);
    assert_eq!(class.bases.len(), 1);
    assert_eq!(class.bases[0].name, "Diamond");
    // The bigger pool makes the same target harder.
    let target = [(1, SHIELD), (1, CRIT), (1, CAST)];
    let of = |class| cost(&jewel(class, false, &target));
    let (sapphire, diamond) = (of("sapphire"), of("diamond"));
    println!("Sapphire {sapphire:.1}, Diamond {diamond:.1}");
    assert!(diamond > 2.0 * sapphire);
}

/// Jewels are never Normal: every craft starts with a bought Magic one with 1 mod.
#[test]
fn starts_as_magic() {
    let d = data();
    for base_price in [1.0, 100.0] {
        let mut p = jewel("sapphire", false, &[(1, SHIELD), (1, CRIT)]);
        p.base_price = base_price;
        let s = solve(&d, &p, Arc::new(Control::default())).unwrap();
        let start = &s.mdp.choices[s.mdp.start];
        assert_eq!(start.len(), 1 + 1); // and the pointless Restart
        let first = &start[s.policy[s.mdp.start]];
        assert_eq!(s.recipes[first.action].action.name, BUY_MAGIC);
        for &n in &s.mdp.next_state[first.start..first.end] {
            let item = &s.mdp.states[n as usize];
            assert_eq!(item.rarity, Rarity::Magic);
            assert_eq!(s.model.total_mods(item), 1);
        }
        let o = poe_calc::solution::Solution::new(&s, &d, 0.0).unwrap();
        let o = &o.header.overview;
        assert!((o.expected - s.cost() - base_price).abs() < 1e-6);
        let of = |name| o.shopping.iter().find(|p| p.item == name).map(|p| p.count);
        assert_eq!(of(BASE_ITEM), None);
        assert_eq!(of("Orb of Transmutation"), None);
        println!(
            "{base_price} Ex: {:.1} Ex, {:.2} jewels",
            o.expected,
            of(MAGIC_BASE_ITEM).unwrap()
        );
    }
}
