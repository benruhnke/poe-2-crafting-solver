//! Essences, alloys and catalysts.

use super::*;

#[test]
fn essences_are_matched_to_tiers() {
    let d = data("");
    let names = |class: &str| -> Vec<String> {
        let c = d.class(class).unwrap();
        c.essences
            .iter()
            .map(|e| {
                format!(
                    "{} = {}",
                    e.currency, c.pool.groups[e.group].tiers[e.tier].stat
                )
            })
            .collect()
    };
    let has = |class: &str, text: &str| {
        assert!(
            names(class).iter().any(|n| n == text),
            "{text}: {:#?}",
            names(class)
        )
    };
    has(
        "crossbow",
        "Greater Essence of Haste = (14—16)% increased Attack Speed",
    );
    has(
        "crossbow",
        "Greater Essence of Abrasion = Adds (21—32) to (36—54) Physical Damage",
    );
    has(
        "boots_str",
        "Essence of Hysteria = 30% increased Movement Speed",
    );
    has(
        "boots_str",
        "Greater Essence of Insulation = +(31—35)% to Fire Resistance",
    );
    has(
        "quiver",
        "Essence of Hysteria = (36—40)% increased Damage with Bow Skills",
    );
    // Mods that only an essence adds are targets of their own.
    has(
        "crossbow",
        "Perfect Essence of Battle = +3 to Level of all Attack Skills",
    );
    // Random attribute.
    for class in ["crossbow", "boots_str", "quiver"] {
        assert!(
            !names(class).iter().any(|n| n.contains("Infinite")),
            "{class}"
        );
    }
}

/// Two essence-only mods, but only one of them is needed: the solver has to find a plan at all.
#[test]
fn an_alternative_essence_does_not_block_the_needed_one() {
    let d = data("");
    let level = "Perfect Essence of Battle: +3 to Level of all Attack Skills";
    let onslaught = "Perfect Essence of Haste: (20—25)% chance to gain Onslaught on Killing Hits with this Weapon";
    let methods = Methods {
        essences: true,
        desecration: true,
        forgemarks: true,
        ..NONE
    };
    let p = Problem {
        class: "crossbow".into(),
        ilvl: 82,
        base: None,
        base_price: 1.0,
        rising: None,
        open: [0; 2],
        lines: vec![
            line(1, &[(level, 1)]),
            line(1, &[(onslaught, 1), ("Dexterity", 1)]),
        ],
        methods,
        detail: Detail::Fast,
    };
    let cost = |p: &Problem| solve(&d, p, Arc::new(Control::default())).unwrap().cost();
    // The alternative can never be used, because the item has room for one crafted mod.
    let simple = Problem {
        lines: vec![line(1, &[(level, 1)]), line(1, &[("Dexterity", 1)])],
        ..p.clone()
    };
    assert!((cost(&p) / cost(&simple) - 1.0).abs() < 0.01);
}

/// Catalysts are only offered where they can enhance a wanted mod, and cost a full set each time.
#[test]
fn catalysts_for_amulets() {
    let on = Methods {
        catalysts: true,
        ..NONE
    };
    let amulet = |family: &str, methods| Problem {
        class: "amulet".into(),
        ilvl: 82,
        base: None,
        base_price: 1.0,
        rising: None,
        open: [0; 2],
        lines: vec![line(1, &[(family, 1)])],
        methods,
        detail: Detail::Fast,
    };
    let d = data("");
    let life = amulet("IncreasedLife", on);
    let recipes = life.recipes(&d).unwrap();
    let extra = recipes.len() - amulet("IncreasedLife", NONE).recipes(&d).unwrap().len();
    // 3 grades, 3 sides, 1 or 2 mods, 20% or 40% quality; the Essence of the Breach for any side.
    assert_eq!(extra, 36 + 3);
    let name = "Greater Exalt + 20% Flesh Catalyst + Catalysing Exaltation + Sinistral Exaltation";
    let r = recipes.iter().find(|r| r.action.name == name).unwrap();
    let p = |x| d.prices.get(x).unwrap();
    let cost = p("Greater Exalted Orb")
        + 16.0 * p("Flesh Catalyst")
        + p("Omen of Catalysing Exaltation")
        + p("Omen of Sinistral Exaltation");
    assert!((r.action.cost - cost).abs() < 1e-9);
    // Spirit has no tag, and crossbows take no catalysts: then the switch changes nothing.
    let n = |x: Problem| x.recipes(&d).unwrap().len();
    assert_eq!(n(amulet("BaseSpirit", on)), n(amulet("BaseSpirit", NONE)));
    let [a, b] = [on, NONE].map(|m| crossbow([1; 3], m).key(&d).unwrap());
    assert_eq!(a, b);
    assert!(!b.contains("catalysts"));
}

/// An essence can be used at any item level and always gives the mod it names (tested by Ben).
#[test]
fn essences_work_at_any_item_level() {
    let recouped = |level| line(1, &[("DamageTakenGainedAsLife", level)]);
    let mut p = Problem {
        class: "amulet".into(),
        ilvl: 65,
        lines: vec![line(1, &[("IncreasedLife", 60)]), recouped(68)],
        ..crossbow(T3, NONE)
    };
    // The mod can't roll below item level 68, but the Essence of Hysteria gives it.
    assert_eq!(p.min_ilvl(data("").class("amulet").unwrap()), 60);
    let s = solved(&p);
    assert!(s.cost().is_finite() && uses(&s, "Essence of Hysteria"));
    p.methods.desecration = true;
    solved(&p);
    // Nothing gives the best tier.
    p.lines[1] = recouped(79);
    assert!(p.check(&data("")).unwrap_err().contains("item level"));
    p.lines[1] = recouped(68);
    p.methods.essences = false;
    assert!(p.check(&data("")).unwrap_err().contains("item level"));
    // It takes the place of the only crafted mod, like one that only an essence gives.
    p.methods.essences = true;
    p.lines.push(line(
        1,
        &[("Essence of the Breach: +20% to Maximum Quality", 0)],
    ));
    assert!(
        p.check(&data(""))
            .unwrap_err()
            .contains("one mod from an essence")
    );
    // The same for a mod that nothing else gives, on every base.
    p.class = "two_hand_mace".into();
    let family = "Perfect Essence of Flames: Gain (25—33)% of Damage as Extra Fire Damage";
    p.lines = vec![line(1, &[(family, 72)])];
    assert!(uses(&solved(&p), "Perfect Essence of Flames"));
}

#[test]
fn alloys_work_like_perfect_essences() {
    let d = data("");
    let mut alloys = 0;
    for class in &d.classes {
        for e in class.essences.iter().filter(|e| is_alloy(&e.currency)) {
            assert!(e.perfect && d.prices.get(&e.currency).is_ok());
            alloys += 1;
        }
    }
    assert!(alloys > 200, "{alloys}");
    let family = "The Runebinder's Alloy: +2 to Ballista Totem Limit";
    let p = Problem {
        lines: vec![line(1, &[("PhysicalDamage", 54)]), line(1, &[(family, 65)])],
        ..crossbow(T3, NONE)
    };
    let s = solved(&p);
    assert!(uses(&s, "The Runebinder's Alloy"));
    assert!(uses(&s, "Omen of Dextral Crystallisation"));
}

/// Every essence is linked to a mod with its own text and side.
#[test]
fn essences_give_the_mod_they_name() {
    let db = ModData::open(&repo_db()).unwrap();
    // PoE2DB names all three defences on bases that only have armour.
    let plain = |s: &str| {
        s.replace(", Evasion and Energy Shield", "")
            .replace('\n', ", ")
    };
    let (d, mut n) = (data(""), 0);
    for class in &d.classes {
        let rows = db.rows(&class.id).unwrap();
        for e in &class.essences {
            let g = &class.pool.groups[e.group];
            let t = &g.tiers[e.tier];
            let named = rows.iter().any(|r| {
                r.name == e.currency
                    && plain(&r.stat) == plain(&t.stat)
                    && r.side().unwrap() == g.side
            });
            assert!(named, "{}: {} gives {}", class.id, e.currency, t.stat);
            // A mod that also rolls is not listed a second time.
            let twice = |x: &poe_calc::data::Group| {
                x.source == Source::Normal
                    && x.side == g.side
                    && x.families == g.families
                    && x.tiers.iter().any(|y| y.stat == t.stat)
            };
            assert!(g.source == Source::Normal || !class.pool.groups.iter().any(twice));
            n += 1;
        }
    }
    println!("{n} essences");
}

#[test]
fn catalysts_give_more_than_one_percent() {
    assert_eq!([20, 40, 50].map(catalyst_count), [16, 32, 40]);
}
