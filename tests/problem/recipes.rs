//! Prices, texts and the mods of some currencies.

use super::*;

#[test]
fn cost_of_a_recipe_is_the_sum_of_its_items() {
    let d = data("");
    let all = Methods {
        essences: true,
        desecration: true,
        forgemarks: true,
        fracturing: true,
        rune: true,
        catalysts: false,
        lock: false,
        fluxes: false,
        aldur: false,
        extra_suffix: false,
    };
    for p in [crossbow(T3, all), boots(all)] {
        let list = p.recipes(&d).unwrap();
        for r in &list {
            if !matches!(r.action.op, Op::Restart) {
                let sum: f64 = r
                    .items
                    .iter()
                    .map(|i| d.prices.get(&i.item).unwrap() * f64::from(i.count))
                    .sum();
                assert!((sum - r.action.cost).abs() < 1e-9, "{}", r.action.name);
            }
        }
        let mut names: Vec<&str> = list.iter().map(|r| r.action.name.as_str()).collect();
        names.sort_unstable();
        let n = names.len();
        names.dedup();
        assert_eq!(names.len(), n, "two actions have the same name");
    }
}

#[test]
fn vaal_orb_outcomes() {
    use poe_calc::finish::{VaalWish, vaal_adds_socket, vaal_chance};
    let d = data("");
    let chance = |class: &str, wish| vaal_chance(d.class(class).unwrap(), 82, wish);
    let one = VaalWish {
        enchantments: 1,
        ..VaalWish::default()
    };
    // 11 enchantments on crossbows, 10 on boots.
    assert!((chance("crossbow", one) - 0.25 / 11.0).abs() < 1e-12);
    assert!((chance("boots_str", one) - 0.25 / 10.0).abs() < 1e-12);
    let socket = VaalWish {
        socket: true,
        ..VaalWish::default()
    };
    assert_eq!(chance("crossbow", socket), 0.25);
    assert_eq!(chance("amulet", socket), 0.0);
    assert!(vaal_adds_socket(d.class("quarterstaff").unwrap()));
    assert!(!vaal_adds_socket(d.class("staff_fire").unwrap()));
    assert!(d.classes.iter().all(|c| !c.corruptions.is_empty()));
}

#[test]
fn labels_are_readable() {
    let db = ModData::open(&repo_db()).unwrap();
    let pool = |class: &str| ModPool::from_rows(&db.rows(class).unwrap()).unwrap();
    let label = |p: &ModPool, f: &str| group_label(&p.groups[p.group_index(f).unwrap()]);
    let b = pool("boots_str");
    assert_eq!(label(&b, "FireResistance"), "Fire Resistance");
    assert_eq!(label(&b, "MovementVelocity"), "increased Movement Speed");
    for f in ["boots_str", "crossbow", "quiver"] {
        for g in &pool(f).groups {
            println!(
                "{f:10} {:50} {}{}",
                g.name,
                group_label(g),
                if is_mixed_group(g) { "  (mixed)" } else { "" }
            );
        }
    }
}

/// Bloodforged mods as targets: cost of the plain case, wrong targets, and what they do to the key.
#[test]
fn bloodforged_targets() {
    let d = data("");
    let problem = |class: &str, lines: &[Line], methods| Problem {
        class: class.into(),
        ilvl: 82,
        base: None,
        base_price: 1.0,
        rising: None,
        lines: lines.to_vec(),
        methods,
        detail: Detail::Fast,
    };
    let spellslinger = "Bloodforged: Grants Skill: Spellslinger";
    let cost = |p: &Problem| solve(&d, p, Arc::new(Control::default())).unwrap().cost();
    // One of the 6 mods of the Bloodvial of Rithva on amulets. Every try needs a new item with a
    // suffix: a Transmute, and an Augment if it gave a prefix.
    let vial = d.prices.get("Bloodvial of Rithva").unwrap();
    let plain = problem("amulet", &[line(1, &[(spellslinger, 1)])], NONE);
    let c = cost(&plain);
    assert!(c > 6.0 * (vial + 1.0) && c < 6.0 * (vial + 3.0), "{c}");
    // Only the Bloodvial that can give the mod is offered.
    let items = |p: &Problem| -> Vec<String> {
        let list = p.recipes(&d).unwrap();
        let all = list.iter().flat_map(|r| r.items.iter());
        all.map(|i| i.item.clone()).collect()
    };
    assert!(items(&plain).contains(&"Bloodvial of Rithva".to_string()));
    assert!(!items(&plain).contains(&"Bloodvial of Sevira".to_string()));
    let unleash = problem(
        "amulet",
        &[line(1, &[("Bloodforged: Grants Skill: Unleash", 1)])],
        NONE,
    );
    assert!(items(&unleash).contains(&"Bloodvial of Sevira".to_string()));
    let life = problem("amulet", &[line(1, &[("IncreasedLife", 60)])], NONE);
    assert!(!items(&life).iter().any(|i| i.contains("Bloodvial")));
    assert!(!life.key(&d).unwrap().contains("Bloodvial"));
    assert!(plain.key(&d).unwrap().contains("Bloodvial of Rithva: "));

    let two = [
        line(1, &[(spellslinger, 1)]),
        line(1, &[("Bloodforged: Warcries inflict Blind", 1)]),
    ];
    let error = problem("amulet", &two, NONE).check(&d).unwrap_err();
    assert!(error.contains("one bloodforged mod"), "{error}");
    let mut low = plain.clone();
    low.ilvl = 64;
    assert!(low.check(&d).unwrap_err().contains("item level"));

    // With Forgemarks, other targets and other special mods.
    let all = Methods {
        desecration: true,
        forgemarks: true,
        fracturing: true,
        ..NONE
    };
    let lines = [
        line(1, &[("IncreasedLife", 60)]),
        line(1, &[(spellslinger, 1)]),
    ];
    let with = cost(&problem("amulet", &lines, all));
    let without = cost(&problem("amulet", &lines, NONE));
    println!("life and Spellslinger: {with:.0} Ex, only orbs {without:.0} Ex");
    assert!(with <= without * (1.0 + 1e-6));
    let ice = "Bloodforged: Trigger Ice Fragments when you Hit a Frozen enemy";
    let lines = [line(1, &[("PhysicalDamage", 75)]), line(1, &[(ice, 1)])];
    println!(
        "crossbow: {:.0} Ex",
        cost(&problem("crossbow", &lines, all))
    );
}
