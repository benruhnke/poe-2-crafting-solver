//! What a solution depends on.

use super::*;

#[test]
fn the_key_depends_on_what_matters() {
    let d = data("");
    let p = boots(NONE);
    let key = p.key(&d).unwrap();
    // The order of lines and mods does not matter.
    let mut q = p.clone();
    q.lines.reverse();
    q.lines[0].mods.reverse();
    assert_eq!(q.key(&d).unwrap(), key);
    // Prices of things the solver can't use don't matter, others do.
    let mut d2 = data("");
    d2.prices.set("Ancient Jawbone", 5.0);
    assert_eq!(p.key(&d2).unwrap(), key);
    d2.prices.set("Chaos Orb", 5.0);
    assert_ne!(p.key(&d2).unwrap(), key);
    for change in [
        Problem {
            base: None,
            base_price: 2.0,
            rising: None,
            ..p.clone()
        },
        Problem {
            ilvl: 83,
            ..p.clone()
        },
        Problem {
            detail: Detail::Fine,
            ..p.clone()
        },
        Problem {
            methods: Methods {
                desecration: true,
                ..NONE
            },
            ..p.clone()
        },
    ] {
        assert_ne!(change.key(&d).unwrap(), key);
    }
}

/// The bases that a player can choose from without solving again.
#[test]
fn equal_bases_share_the_solution() {
    let d = data("");
    let boots = boots(Methods::default());
    let all = boots.equal_bases(&d).unwrap();
    let class = d.class("boots_str").unwrap();
    println!("{} of {} boots", all.len(), class.bases.len());
    assert!(all.contains(&None) && all.len() > 2);
    let key = boots.key(&d).unwrap();
    for base in all {
        assert_eq!(
            Problem {
                base,
                ..boots.clone()
            }
            .key(&d)
            .unwrap(),
            key
        );
    }
    // Other limits for its mods.
    let ring = |base: &str| Problem {
        class: "ring".into(),
        base: Some(base.into()),
        lines: vec![line(1, &[("IncreasedLife", 1)])],
        ..quiver(Methods::default())
    };
    let ordinary = ring("Sapphire Ring").equal_bases(&d).unwrap();
    assert!(ordinary.contains(&None) && ordinary.contains(&Some("Ruby Ring".into())));
    assert!(!ordinary.contains(&Some("Penumbra Ring".into())));
    let special = ring("Penumbra Ring").equal_bases(&d).unwrap();
    assert!(special.contains(&Some("Penumbra Ring".into())) && !special.contains(&None));
}

/// Targets, items and solutions from when all mods of a family were one group.
#[test]
fn older_files_with_merged_families() {
    let d = data("");
    // The old groups: one per family, in the order of the rows, with the tiers sorted by level.
    let db = ModData::open(&repo_db()).unwrap();
    for class in d.classes.iter().filter(|c| !c.is_jewel()) {
        let rows = db.rows(&class.id).unwrap();
        let mut old: Vec<(&str, Vec<(u32, &str)>)> = Vec::new();
        for r in rows.iter().filter(|r| r.section == "normal") {
            let tier = (r.level, r.stat.as_str());
            match old.iter_mut().find(|x| x.0 == r.family) {
                Some(x) => x.1.push(tier),
                None => old.push((&r.family, vec![tier])),
            }
        }
        let update = class.from_merged_groups();
        for (g, (family, tiers)) in old.iter_mut().enumerate() {
            tiers.sort_by_key(|t| t.0);
            for (t, tier) in tiers.iter().enumerate() {
                let (mut group, mut now) = (g, t);
                update(&mut group, &mut now);
                let new = &class.pool.groups[group];
                assert_eq!(new.families, [*family]);
                assert_eq!((new.tiers[now].level, new.tiers[now].stat.as_str()), *tier);
            }
        }
        // The special mods come after them, in the same order.
        let first = class.exclusive_groups.first();
        if let Some(&first) = first {
            let (mut group, mut tier) = (old.len(), 0);
            update(&mut group, &mut tier);
            assert_eq!((group, tier), (first, 0), "{}", class.id);
        }
    }
    let class = d.class("amulet").unwrap();
    let life = || line(1, &[("IncreasedLife", 54)]);
    let old = target(
        "amulet",
        NONE,
        vec![life(), line(1, &[("IncreaseSocketedGemLevel", 75)])],
    );
    let new = old.with_mods_apart(class);
    assert_eq!(new.lines[0], old.lines[0]);
    assert_eq!((new.lines[1].count, new.lines[1].mods.len()), (1, 5));
    assert!(new.lines[1].mods.iter().all(|w| w.min_level == 75));
    assert_eq!(new.with_mods_apart(class), new);
    // Any of the five is as easy as it was, and one of them is five times as hard.
    let any = cost(&d, &target("amulet", NONE, vec![new.lines[1].clone()]));
    let one = Line {
        count: 1,
        mods: vec![new.lines[1].mods[0].clone()],
    };
    let one = cost(&d, &target("amulet", NONE, vec![one]));
    assert!((4.0..6.0).contains(&(one / any)), "{one} {any}");
    // Two mods of a family don't fit on one item.
    let two = |w: &Wanted| Line {
        count: 1,
        mods: vec![w.clone()],
    };
    let mods = &new.lines[1].mods;
    let two = target("amulet", NONE, vec![two(&mods[0]), two(&mods[1])]);
    assert!(two.check(&d).is_err());
}

/// Every mod that a rune of Aldur can make counts as elemental in the key.
#[test]
fn the_key_knows_the_runes_of_aldur() {
    let d = data("");
    let weapons = d.classes.iter().filter(|c| c.category.ends_with("Weapons"));
    for class in weapons {
        for c in class.conversions.iter().flatten() {
            let g = &class.pool.groups[c.to];
            if g.source != Source::Normal && g.source != Source::Transformed {
                continue;
            }
            let lines = vec![line(1, &[(&g.name, 1)])];
            let methods = Methods {
                aldur: true,
                ..NONE
            };
            let p = target(&class.id, methods, lines);
            assert!(p.normalized().methods.aldur, "{} {}", class.id, g.name);
        }
    }
}
