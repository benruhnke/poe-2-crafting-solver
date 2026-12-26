//! Items as the game copies them.

use poe_calc::craft::{ItemMod, ItemRarity, Kind, SideRef};
use poe_calc::data::{Side, Source};
use poe_calc::import::{Imported, read_item};
use poe_calc::moddata::repo_db;
use poe_calc::prices::PriceSet;
use poe_calc::problem::{Detail, GameData, ItemClass, Line, Methods, Problem, Wanted};
use std::sync::OnceLock;

fn data() -> &'static GameData {
    static DATA: OnceLock<GameData> = OnceLock::new();
    DATA.get_or_init(|| GameData::load(&repo_db(), &PriceSet::built_in()).unwrap())
}

fn read(class: &str, text: &str) -> Result<Imported, String> {
    read_item(text, data().class(class).unwrap(), data())
}

fn text(class: &ItemClass, m: &ItemMod) -> String {
    match m.kind {
        Kind::Regular { group, tier } => class.pool.groups[group].tiers[tier].stat.clone(),
        Kind::Special(i) => class.exclusives[i].stat.clone(),
        k => format!("{k:?}"),
    }
}

/// The stat as the game writes it, with a roll before each range: "+(36—40)%" becomes "+37(36-40)%".
/// `last` rolls the end of each range. Without `details` the ranges are left out.
fn rolled(stat: &str, last: bool, details: bool) -> String {
    let mut out = String::new();
    let mut rest = stat;
    while let Some((before, after)) = rest.split_once('(') {
        let (range, tail) = after.split_once(')').unwrap();
        out += before;
        match range.split_once('—') {
            Some((a, b)) => {
                out += if last { b } else { a };
                if details {
                    out += &format!("({a}-{b})");
                }
            }
            None => out += &format!("({range})"),
        }
        rest = tail;
    }
    out + rest
}

/// Every tier of every mod of every class is found again, with and without the details.
#[test]
fn every_mod_is_recognised() {
    let (mut total, mut plain_wrong, mut wrong) = (0, 0, Vec::new());
    for class in &data().classes {
        let base = &class.bases[0].name;
        let base = base.split(" (").next().unwrap();
        for (gi, g) in class.pool.groups.iter().enumerate() {
            let (head, tag) = match g.source {
                Source::Transformed => continue,
                Source::Desecration(_) => ("Desecrated ", " (desecrated)"),
                Source::Essence => ("Crafted ", " (crafted)"),
                _ => ("", ""),
            };
            let side = if g.side == Side::Prefix {
                "Prefix"
            } else {
                "Suffix"
            };
            for (t, tier) in g.tiers.iter().enumerate() {
                let stat = |details| rolled(&tier.stat, t % 2 == 0, details);
                let start = format!(
                    "Item Class: X\nRarity: Rare\nDoom Bite\n{base}\n--------\nItem Level: 82\n--------\n"
                );
                let detailed = format!(
                    "{start}{{ {head}{side} Modifier \"Some Name\" (Tier: {}) — Tag }}\n{}\n",
                    g.tiers.len() - t,
                    stat(true)
                );
                let found = |text: &str, exact: bool| {
                    let r = read_item(text, class, data()).unwrap();
                    let special = class.exclusive_groups.iter().position(|&x| x == gi);
                    let kind = special.map_or(Kind::Regular { group: gi, tier: t }, Kind::Special);
                    let found = r.item.mods.first();
                    // Some mods are listed twice, e.g. once more for a rune.
                    let same = |m: &ItemMod| !exact && crate::text(class, m) == tier.stat;
                    found.is_some_and(|m| m.kind == kind || same(m))
                };
                total += 1;
                if !found(&detailed, true) {
                    wrong.push(format!("{}: {}", class.id, tier.stat));
                }
                if !found(&format!("{start}{}{tag}\n", stat(false)), false) {
                    plain_wrong += 1;
                }
            }
        }
    }
    println!("{total} mods, {plain_wrong} not found without details");
    assert!(
        wrong.is_empty(),
        "{} wrong: {:#?}",
        wrong.len(),
        &wrong[..wrong.len().min(20)]
    );
    assert!(plain_wrong * 50 < total);
}

fn describe(class: &str, r: &Imported) -> Vec<String> {
    let class = data().class(class).unwrap();
    let flags = |m: &ItemMod| {
        [
            (m.fractured, "fractured "),
            (m.desecrated, "desecrated "),
            (m.crafted, "crafted "),
        ]
        .iter()
        .filter(|f| f.0)
        .map(|f| f.1)
        .collect::<String>()
    };
    let mods = r.item.mods.iter();
    mods.map(|m| flags(m) + &text(class, m)).collect()
}

const CROSSBOW: &str = r#"Item Class: Crossbows
Rarity: Rare
Test Subject
Siege Crossbow
--------
Quality: +20% (augmented)
Physical Damage: 414-1,043 (augmented)
--------
Requires: Level 79, 89 (unmet) Str, 89 Dex
--------
Sockets: S S
--------
Item Level: 81
--------
36% increased Physical Damage (rune)
--------
{ Implicit Modifier }
Grenade Skills Fire an additional Projectile
--------
{ Fractured Prefix Modifier "Merciless" (Tier: 1) — Damage, Physical, Attack }
173(170-179)% increased Physical Damage
{ Prefix Modifier "Dictator's" (Tier: 1) — Damage, Physical, Attack }
78(75-79)% increased Physical Damage
+180(175-200) to Accuracy Rating
(Accuracy Rating is opposed by Evasion Rating,
and then decides whether an Attack hits)
{ Desecrated Suffix Modifier "of Ease" (Tier: 7) — Attack, Speed }
9(8-10)% increased Attack Speed
{ Crafted Suffix Modifier "of Shelling" (Tier: 2) — Attack }
Loads an additional bolt
--------
Fractured Item
--------
Note: ~b/o 1.5 divine
"#;

#[test]
fn a_rare_item() {
    let r = read("crossbow", &CROSSBOW.replace('\n', "\r\n")).unwrap();
    assert_eq!(r.item.rarity, ItemRarity::Rare);
    assert_eq!(r.base.as_deref(), Some("Siege Crossbow"));
    assert_eq!(r.item_level, Some(81));
    assert_eq!(r.price, Some((1.5, "divine".into())));
    assert_eq!(r.notes, [""; 0]);
    let mods = [
        "fractured (170—179)% increased Physical Damage",
        "(75—79)% increased Physical Damage, +(175—200) to Accuracy Rating",
        "desecrated (8—10)% increased Attack Speed",
        "crafted Loads an additional bolt",
    ];
    assert_eq!(describe("crossbow", &r), mods);

    // The older way to mark the mods, and no mark at all.
    let old = CROSSBOW
        .replace("Desecrated Suffix", "Suffix")
        .replace("Attack Speed\n", "Attack Speed (desecrated)\n")
        .replace("Fractured Prefix", "Prefix");
    let r = read("crossbow", &old).unwrap();
    assert_eq!(describe("crossbow", &r)[2], mods[2]);
    assert!(r.notes.len() == 1 && r.notes[0].contains("fractured"));
}

/// A Magic item, whose name has the affixes around the base. Its copy from Ctrl+C has no details.
#[test]
fn magic_items() {
    let start = "Item Class: Rings\nRarity: Magic\nCrackling Sapphire Ring of the Brute\n--------\nItem Level: 80\n--------\n+23% to Cold Resistance (implicit)\n--------\n";
    let r = read(
        "ring",
        &format!("{start}+85 to maximum Life\n+7 to Strength\n"),
    )
    .unwrap();
    assert_eq!(r.item.rarity, ItemRarity::Magic);
    assert_eq!(r.base.as_deref(), Some("Sapphire Ring"));
    let life = "+(80—99) to maximum Life";
    assert_eq!(describe("ring", &r), [life, "+(5—8) to Strength"]);
    assert_eq!(r.notes.len(), 1); // says that it is not sure

    // Two lines of one mod, not next to each other.
    let two = format!(
        "{start}5% increased Light Radius\n+85 to maximum Life\n10% increased Mana Regeneration Rate\n"
    );
    let two = read("ring", &two).unwrap();
    assert_eq!(two.item.mods.len(), 2);
    assert_eq!(describe("ring", &two)[1], life);

    // A sum of two mods, or something new.
    let sum = read(
        "ring",
        &format!("{start}+85 to maximum Life\n+999 to Strength\n"),
    )
    .unwrap();
    assert_eq!(sum.item.mods.len(), 1);
    assert!(sum.notes.iter().any(|n| n.contains("+999 to Strength")));
}

#[test]
fn what_is_not_in_the_database() {
    let item = |mods: &str| {
        let start = "Rarity: Rare\nTest Subject\nGold Amulet\n--------\nItem Level: 80\n--------\n";
        read("amulet", &format!("{start}{mods}")).unwrap()
    };
    let r = item("{ Prefix Modifier \"New\" (Tier: 1) }\n12(10-20)% increased Cake\n");
    assert_eq!(r.item.mods, [ItemMod::new(Kind::Other(SideRef::Prefix))]);
    assert!(r.notes.iter().any(|n| n.contains("Cake")));
    // Other ranges: the roll counts, and the closest tier if no tier has it.
    for (roll, tier) in [("37(37-41)", "+(36—40)%"), ("90(80-90)", "+(41—45)%")] {
        let r = item(&format!(
            "{{ Suffix Modifier \"of the Ice\" (Tier: 9) }}\n+{roll}% to Cold Resistance\n"
        ));
        assert!(describe("amulet", &r)[0].starts_with(tier), "{r:?}");
        assert_eq!(r.notes.len(), 1);
    }
    let r = item("{ Suffix Modifier \"\" }\nBears the Mark of the Abyssal Lord\n");
    assert_eq!(r.item.mods[0].kind, Kind::Mark(SideRef::Suffix));
}

#[test]
fn items_that_cannot_be_used() {
    let error = |class, text: &str| read(class, text).unwrap_err();
    assert!(error("quiver", CROSSBOW).contains("Crossbow"));
    assert!(error("crossbow", "hello").contains("Ctrl+Alt+C"));
    let corrupted = CROSSBOW.replace("Fractured Item", "Corrupted");
    assert!(error("crossbow", &corrupted).contains("corrupted"));
    let unique = CROSSBOW.replace("Rarity: Rare", "Rarity: Unique");
    assert!(error("crossbow", &unique).contains("Unique"));
    let hidden = CROSSBOW.replace("Loads an additional bolt", "Desecrated Suffix");
    assert!(error("crossbow", &hidden).contains("Well of Souls"));
}

/// The plan is for one item level and one kind of base.
#[test]
fn differences_from_the_plan() {
    let class = data().class("crossbow").unwrap();
    let plan = |ilvl, min_level| Problem {
        class: "crossbow".into(),
        ilvl,
        base: None,
        base_price: 1.0,
        rising: None,
        lines: vec![Line {
            count: 1,
            mods: vec![Wanted {
                family: "IncreasedAttackSpeed".into(),
                min_level,
            }],
        }],
        methods: Methods::default(),
        detail: Detail::Fast,
    };
    let r = read("crossbow", CROSSBOW).unwrap();
    let of = |ilvl, min_level| r.differences(&plan(ilvl, min_level), class).unwrap();
    assert_eq!(of(81, 1), [""; 0]);
    assert!(of(82, 1)[0].contains("differ a bit"));
    assert!(of(60, 1)[0].contains("differ a bit"));
    let low = read("crossbow", &CROSSBOW.replace("Level: 81", "Level: 20")).unwrap();
    let low = low.differences(&plan(82, 37), class).unwrap();
    assert!(low[0].contains("need"), "{low:?}");
}
