//! What the base item changes.

use super::*;

/// Crimson Iron, Scarlet Hide and Vermilion Gold can't be used above item level 64.
#[test]
fn normal_forgemarks_need_a_low_item_level() {
    let d = data("");
    let methods = Methods {
        forgemarks: true,
        ..NONE
    };
    for (class, normal, greater, perfect) in [
        (
            "crossbow",
            "Crimson Iron",
            "Sanguine Iron",
            "Sovereign Iron",
        ),
        (
            "boots_str",
            "Scarlet Hide",
            "Incurable Hide",
            "Undying Hide",
        ),
        ("amulet", "Vermilion Gold", "Auric Gold", "Eternal Gold"),
    ] {
        for (ilvl, allowed) in [(64, true), (65, false), (82, false)] {
            let p = Problem {
                class: class.into(),
                ilvl,
                base: None,
                base_price: 1.0,
                rising: None,
                open: [0; 2],
                lines: vec![line(1, &[("Dexterity", 1)])],
                methods,
                detail: Detail::Fast,
            };
            let p = if class == "boots_str" {
                Problem {
                    lines: vec![line(1, &[("Strength", 1)])],
                    ..p
                }
            } else {
                p
            };
            let list = p.recipes(&d).unwrap();
            let used = |item: &str| list.iter().any(|r| r.items.iter().any(|i| i.item == item));
            assert_eq!(used(normal), allowed, "{normal} at item level {ilvl}");
            assert!(used(greater) && used(perfect));
        }
    }
}

/// Maximum quality from the base item, and from the Essence of the Breach.
#[test]
fn maximum_quality() {
    let mut d = data("");
    let base = |name: &str, max_quality| BaseItem {
        name: name.into(),
        level: 1,
        implicits: vec![],
        max_quality,
        max_prefixes: 3,
        max_suffixes: 3,
        rare_only: false,
        unsupported: None,
    };
    let amulet = d.classes.iter_mut().find(|c| c.id == "amulet").unwrap();
    amulet.bases = vec![base("Plain", 20), base("High", 40), base("Higher", 45)];
    let class = d.class("amulet").unwrap().clone();
    let problem = |families: &[(&str, u32)], base: Option<&str>, essences| Problem {
        class: "amulet".into(),
        ilvl: 82,
        base: base.map(String::from),
        base_price: 1.0,
        rising: None,
        open: [0; 2],
        lines: families.iter().map(|&f| line(1, &[f])).collect(),
        methods: Methods {
            catalysts: true,
            lock: false,
            essences,
            ..NONE
        },
        detail: Detail::Fast,
    };
    let life = [("IncreasedLife", 60), ("MaximumLifeIncreasePercent", 75)];
    let all = [life[0], life[1], ("BaseSpirit", 54)];
    let qualities = |p: &Problem| {
        let o = p.build_model(&d, &p.tuning(&class)).unwrap().options;
        o.catalysts
            .iter()
            .map(|c| (c.quality, c.factor))
            .collect::<Vec<_>>()
    };
    assert_eq!(qualities(&problem(&life, None, false)), [(20, 5.0)]);
    assert_eq!(
        qualities(&problem(&life, None, true)),
        [(20, 5.0), (40, 7.5)]
    );
    assert_eq!(
        qualities(&problem(&life, Some("High"), false)),
        [(20, 5.0), (40, 7.5)]
    );
    assert_eq!(
        qualities(&problem(&life, Some("High"), true)),
        [(20, 5.0), (40, 7.5), (50, 8.75)]
    );
    assert_eq!(
        qualities(&problem(&life, Some("Higher"), false)),
        [(20, 5.0), (40, 7.5), (45, 8.125)]
    );
    // Three wanted prefixes leave no room for the essence.
    assert_eq!(qualities(&problem(&all, None, true)), [(20, 5.0)]);
    let has_breach = |p: &Problem| {
        let r = p.recipes(&d).unwrap();
        r.iter()
            .any(|r| r.action.name.starts_with("Essence of the Breach"))
    };
    assert!(has_breach(&problem(&life, None, true)));
    assert!(!has_breach(&problem(&all, None, true)));

    // The key only holds what matters.
    let key = |p: Problem| p.key(&d).unwrap();
    let plain = key(problem(&life, None, true));
    assert_eq!(plain, key(problem(&life, Some("Plain"), true)));
    assert_ne!(plain, key(problem(&life, Some("High"), true)));
    let spirit = [("BaseSpirit", 54)];
    assert_eq!(
        key(problem(&spirit, None, true)),
        key(problem(&spirit, Some("High"), true))
    );
    assert!(problem(&life, Some("Unknown"), true).check(&d).is_err());

    // Three mana mods, one of them a prefix: the essence and the better base both pay off.
    let mana = [
        ("PercentDamageGoesToMana", 80),
        ("ManaRegeneration", 79),
        ("IncreasedMana", 82),
    ];
    let cost = |base, essences| {
        let p = problem(&mana, Some(base), essences);
        let tuning = Tuning {
            split_by_side: false,
            ..p.tuning(&class)
        };
        let s = solve_with(&d, &p, &tuning, Arc::new(Control::default())).unwrap();
        s.cost().round()
    };
    let all = [
        ("Plain", false),
        ("Plain", true),
        ("High", false),
        ("High", true),
    ];
    assert_eq!(
        all.map(|x| cost(x.0, x.1)),
        [9702.0, 8470.0, 8350.0, 7719.0]
    );
}

/// Bases that allow more or fewer prefixes and suffixes.
#[test]
fn other_affix_limits() {
    let d = data("");
    let methods = Methods {
        essences: true,
        desecration: true,
        forgemarks: true,
        fracturing: true,
        ..NONE
    };
    let ring = |base: Option<&str>, families: &[(&str, u32)]| Problem {
        class: "ring".into(),
        ilvl: 82,
        base: base.map(String::from),
        base_price: 1.0,
        rising: None,
        open: [0; 2],
        lines: families.iter().map(|&f| line(1, &[f])).collect(),
        methods,
        detail: Detail::Fast,
    };
    let life = ("IncreasedLife", 38);
    let mana = ("IncreasedMana", 60);
    let fire = ("FireResistance", 60);
    let cold = ("ColdResistance", 60);
    let cost = |base, families: &[(&str, u32)]| {
        let s = solve(&d, &ring(base, families), Arc::new(Control::default())).unwrap();
        s.cost()
    };
    // More room on the wanted side makes the item cheaper.
    let prefixes = [life, mana];
    let costs = ["Gloam Ring", "Dusk Ring", "Penumbra Ring"].map(|b| cost(Some(b), &prefixes));
    println!("two prefixes: {costs:.1?}");
    assert!(costs.is_sorted_by(|a, b| a > b));
    // These rings are always Rare: each start is a bought one with 4 random mods.
    for base_price in [1.0, 10_000.0] {
        let p = Problem {
            base_price,
            rising: None,
            ..ring(Some("Penumbra Ring"), &prefixes)
        };
        let s = solve(&d, &p, Arc::new(Control::default())).unwrap();
        let rarity = |i: usize| s.mdp.states[i].rarity;
        assert!((0..s.mdp.states.len()).all(|i| rarity(i) != poe_calc::model::Rarity::Magic));
        let start = &s.mdp.choices[s.mdp.start];
        assert_eq!(start.len(), 1 + 1); // and the pointless Restart
        let first = &start[s.policy[s.mdp.start]];
        assert_eq!(s.recipes[first.action].action.name, BUY_RARE);
        for &n in &s.mdp.next_state[first.start..first.end] {
            assert_eq!(s.model.total_mods(&s.mdp.states[n as usize]), 4);
        }
        let o = &poe_calc::solution::Solution::new(&s, &d, 0.0)
            .unwrap()
            .header
            .overview;
        assert!((o.expected - s.cost() - base_price).abs() < 1e-6);
        let of = |name| o.shopping.iter().find(|p| p.item == name).map(|p| p.count);
        assert_eq!(of(BASE_ITEM), None);
        let bases = of(RARE_BASE_ITEM).unwrap();
        println!(
            "base {base_price} Ex: {:.1} Ex, {bases:.2} bases",
            o.expected
        );
        // An expensive one is worth repairing.
        assert!(bases >= 1.0 && (base_price < 100.0 || bases < 1.1));
    }

    // A bloodforged mod takes the only suffix, or one of several on a base that can start as Normal.
    for base in ["Penumbra Amulet", "Twisted Amulet"] {
        let spellslinger = ("Bloodforged: Grants Skill: Spellslinger", 1);
        let p = Problem {
            class: "amulet".into(),
            ..ring(Some(base), &[life, spellslinger])
        };
        let s = solve(&d, &p, Arc::new(Control::default())).unwrap();
        println!("{base} with Spellslinger: {:.0}", s.cost());
        let sim = s.mdp.simulate(&s.policy, 20_000, 50_000_000, 5);
        assert!((sim.mean / s.cost() - 1.0).abs() < 0.05);
    }

    // The limits belong to the target check and the key.
    let check = |base, families: &[(&str, u32)]| ring(base, families).check(&d);
    assert!(check(None, &[fire, cold]).is_ok());
    let e = check(Some("Penumbra Ring"), &[fire, cold]).unwrap_err();
    assert_eq!(
        e,
        poe_calc::tr!(
            "error.no_room",
            needed = 2,
            side = poe_calc::tr!("common.suffixes"),
            room = 1
        )
    );
    let key = |base| ring(base, &prefixes).key(&d).unwrap();
    assert_eq!(key(None), key(Some("Iron Ring")));
    let amulet = |base: &str| Problem {
        class: "amulet".into(),
        ..ring(Some(base), &prefixes)
    };
    let amulet = |base| amulet(base).key(&d).unwrap();
    assert_ne!(amulet("Distorted Amulet"), amulet("Amber Amulet"));
    assert_ne!(amulet("Distorted Amulet"), amulet("Twisted Amulet"));
    assert_ne!(key(None), key(Some("Penumbra Ring")));
    assert_ne!(key(Some("Dusk Ring")), key(Some("Penumbra Ring")));
}
