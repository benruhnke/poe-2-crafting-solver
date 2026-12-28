//! Fluxes and runes that change crafting.

use super::*;

/// The conversions are those of the game's data (PoE2DB, "Mod Equivalencies").
#[test]
fn what_turns_into_what() {
    let d = data("");
    let conversions = |class: &str, element: usize| -> Vec<(String, String, Vec<usize>)> {
        let c = d.class(class).unwrap();
        let name = |g: usize| c.pool.groups[g].name.clone();
        let all = c.conversions[element].iter();
        all.map(|x| (name(x.from), name(x.to), x.tiers.clone()))
            .collect()
    };
    let has = |class: &str, element: usize, from: &str, to: &str, tiers: &[usize]| {
        let wanted = (from.to_string(), to.to_string(), tiers.to_vec());
        assert!(conversions(class, element).contains(&wanted), "{wanted:?}");
    };
    let same: Vec<usize> = (0..8).collect();
    has("ring", 0, "ColdResistance", "FireResistance", &same);
    // Fire resistance has 8 tiers, chaos resistance 6.
    let chaos = [0, 1, 2, 3, 3, 4, 4, 5];
    has("ring", 3, "FireResistance", "ChaosResistance", &chaos);
    let hybrid = "Desecrated: +(13—17)% to Cold and Chaos Resistances";
    has("ring", 3, hybrid, "ChaosResistance", &[5]);
    let same: Vec<usize> = (0..10).collect();
    has("crossbow", 1, "FireDamage", "ColdDamage", &same);
    has("crossbow", 3, "FireDamage", ADDED_CHAOS, &same);
    let same: Vec<usize> = (0..5).collect();
    has(
        "wand",
        2,
        "FreezeDamageIncrease",
        "ShockChanceIncrease",
        &same,
    );
    // Nothing turns chaos into another element, and "all elemental" mods stay as they are.
    for element in 0..4 {
        for (from, ..) in conversions("ring", element) {
            assert!(!["ChaosResistance", "AllResistances"].contains(&from.as_str()));
        }
    }
}

const ADDED_CHAOS: &str = "Transformed: Adds to Chaos damage";

#[test]
fn fluxes_make_resistances_cheaper() {
    let d = data("");
    let fluxes = Methods {
        fluxes: true,
        ..NONE
    };
    let ring = |methods| {
        let chaos = line(1, &[("ChaosResistance", 68)]);
        target(
            "ring",
            methods,
            vec![chaos, line(1, &[("FireResistance", 71)])],
        )
    };
    let [with, without] = [fluxes, NONE].map(|m| cost(&d, &ring(m)));
    assert!(with < 0.5 * without, "{with} {without}");
    // Without a resistance in the target, the method changes neither the result nor the key.
    let life = |methods| target("ring", methods, vec![line(1, &[("IncreasedLife", 46)])]);
    assert_eq!(life(fluxes).key(&d), life(NONE).key(&d));
    assert_ne!(ring(fluxes).key(&d), ring(NONE).key(&d));
    // A flux that would hit another wanted mod as well is not offered while that is on the item.
    let hybrid = "Desecrated: +(13—17)% to Cold and Chaos Resistances";
    let mut p = ring(Methods {
        desecration: true,
        ..fluxes
    });
    p.lines = vec![line(1, &[("FireResistance", 71)]), line(1, &[(hybrid, 1)])];
    let recipes = p.recipes(&d).unwrap();
    let hybrid = d.class("ring").unwrap().pool.group_index(hybrid).unwrap();
    let blazing = recipes.iter().find(|r| r.action.name == "Blazing Flux");
    match &blazing.expect("Blazing Flux").action.op {
        Op::Flux { not_with, .. } => assert!(not_with.contains(&hybrid)),
        op => panic!("{op:?}"),
    }
}

/// A rune of Aldur as the last step: any elements in, copies of one element out.
#[test]
fn runes_of_aldur() {
    let d = data("");
    let aldur = Methods {
        aldur: true,
        ..NONE
    };
    let speed = || line(1, &[("IncreasedAttackSpeed", 22)]);
    let any = [
        ("FireDamage", 60),
        ("ColdDamage", 60),
        ("LightningDamage", 60),
    ];
    let three = target("crossbow", NONE, vec![line(3, &any), speed()]);
    let copies = |family: &str| target("crossbow", aldur, vec![line(3, &[(family, 60)]), speed()]);
    let natural = cost(&d, &three);
    for (family, rune) in [
        ("ColdDamage", "Breath of Aldur"),
        (ADDED_CHAOS, "Betrayal of Aldur"),
    ] {
        let p = copies(family);
        let rune = d.prices.get(rune).unwrap();
        let c = cost(&d, &p);
        assert!(
            (c - natural - rune).abs() < 0.01 * natural,
            "{family}: {c} {natural}"
        );
    }
    // Only on weapons, and only if the method is allowed.
    let mut p = copies("ColdDamage");
    p.methods = NONE;
    assert!(p.check(&d).is_err());
    p.lines = vec![line(1, &[(ADDED_CHAOS, 60)])];
    assert!(p.check(&d).unwrap_err().contains("Betrayal"));
    let all = d.classes.iter();
    let transformed = all.filter(|c| c.pool.groups.iter().any(|g| g.name.starts_with("Transf")));
    assert!(transformed.clone().count() > 20);
    assert!(transformed.clone().all(|c| c.category.ends_with("Weapons")));
}

/// Mods of Thrud's Might and the like: each rune only brings its own.
#[test]
fn runes_that_add_modifiers() {
    let d = data("");
    let with = |c: &str| d.class(c).unwrap().pool_runes.clone();
    assert_eq!(with("bow"), ["Thrud's Might"]);
    assert_eq!(with("body_armour_int"), ["Medved's Tending"]);
    assert_eq!(with("gloves_str"), ["Kolr's Hunt", "Katla's Gloom"]);
    assert_eq!(with("boots_dex"), ["Uhtred's Sidereus"]);
    assert_eq!(with("helmet_dex_int"), ["Vorana's Carnage"]);
    for class in ["ring", "quiver", "focus", "shield_str"] {
        assert!(with(class).is_empty());
    }
    let kolr = "Kolr's Hunt: Surpassing chance to fire an additional Projectile";
    let katla = "Katla's Gloom: increased Exposure Effect";
    let gloves = |mods: &[&str]| {
        let lines = mods.iter().map(|m| line(1, &[(m, 45)])).collect();
        target("gloves_dex", NONE, lines)
    };
    for (family, rune) in [(kolr, "Kolr's Hunt"), (katla, "Katla's Gloom")] {
        let p = gloves(&[family]);
        let names = p.recipes(&d).unwrap().into_iter().map(|r| r.action.name);
        let runes: Vec<String> = names.filter(|n| with("gloves_dex").contains(n)).collect();
        assert_eq!(runes, [rune]);
        // The rune is paid once per item that is started.
        assert!(cost(&d, &p) > d.prices.get(rune).unwrap());
    }
    let err = gloves(&[kolr, katla]).check(&d).unwrap_err();
    assert!(err.contains("2 different runes"), "{err}");
    // The key has the mods of the rune, but only if one is wanted.
    assert!(gloves(&[kolr]).key(&d).unwrap().contains("Kolr's Hunt: "));
    assert!(!gloves(&[kolr]).key(&d).unwrap().contains("Katla's Gloom: "));
    assert!(!gloves(&["IncreasedLife"]).key(&d).unwrap().contains("Hunt"));
}

#[test]
fn a_fourth_suffix() {
    let d = data("");
    let four = vec![
        line(1, &[("Strength", 1)]),
        line(
            3,
            &[
                ("FireResistance", 1),
                ("ColdResistance", 1),
                ("LightningResistance", 1),
            ],
        ),
    ];
    let p = target("boots_str", NONE, four.clone());
    let recipes = p.recipes(&d).unwrap();
    assert!(recipes.iter().any(|r| r.action.name == "Serle's Triumph"));
    assert!(cost(&d, &p) > d.prices.get("Serle's Triumph").unwrap());
    // Rings have no sockets.
    let err = target("ring", NONE, four).check(&d).unwrap_err();
    assert!(err.contains("suffixes"), "{err}");
}
