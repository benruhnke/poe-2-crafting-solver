//! Mods that exist as a prefix and as a suffix, and mods that rule each other out.

use super::*;
use poe_calc::data::Side;
use poe_calc::model::{ABSENT, Rarity, State};
use poe_calc::solution::describe;

const PREFIX: &str = "ItemFoundRarityIncreasePrefix";
const SUFFIX: &str = "ItemFoundRarityIncrease";

#[test]
fn item_rarity_counts_on_its_own_side() {
    for (group, side) in [(PREFIX, Side::Prefix), (SUFFIX, Side::Suffix)] {
        let s = solved(&target("ring", NONE, vec![line(1, &[(group, 1)])]));
        let other = match side {
            Side::Prefix => Side::Suffix,
            Side::Suffix => Side::Prefix,
        };
        assert_eq!(s.model.target_side(0), side);
        // A Magic item has room for one mod per side: with the wanted one, only the other is free.
        let with = |x: &&State| x.rarity == Rarity::Magic && x.tgt[0] != ABSENT;
        let items: Vec<&State> = s.mdp.states.iter().filter(with).collect();
        assert!(!items.is_empty());
        assert!(items.iter().all(|x| s.model.count(x, side) == 1));
        assert!(items.iter().any(|x| s.model.count(x, other) == 1));
    }
}

#[test]
fn both_kinds_of_item_rarity_are_told_apart() {
    let lines = vec![line(1, &[(PREFIX, 1)]), line(1, &[(SUFFIX, 1)])];
    let s = solved(&target("ring", NONE, lines));
    let only = |i: usize| {
        let with =
            |x: &&State| x.rarity == Rarity::Magic && x.tgt[i] != ABSENT && x.tgt[1 - i] == ABSENT;
        let item = s.mdp.states.iter().find(with).unwrap();
        describe(&s.model, item)
    };
    let names = [0, 1].map(|i| &s.model.targets[i].label);
    assert_ne!(names[0], names[1]);
    for i in [0, 1] {
        assert!(only(i).contains(names[i].as_str()), "{}", only(i));
    }
}

#[test]
fn mods_of_one_family_clash() {
    let d = data("");
    let class = d.class("ring").unwrap();
    let mut groups = class.pool.groups.iter();
    // A mod that only desecration gives, and a normal one of its family.
    let (special, normal) = groups
        .find_map(|g| {
            let twin = |o: &&poe_calc::data::Group| {
                o.source == Source::Normal && o.side == g.side && o.shares_family(&g.families)
            };
            let normal = class.pool.groups.iter().find(twin)?;
            matches!(g.source, Source::Desecration(_)).then_some((g, normal))
        })
        .unwrap();
    let wanted = |name: &str| Wanted {
        group: name.into(),
        min_level: 1,
    };
    let free = class.pool.groups.iter().find(|g| {
        g.source == Source::Normal && g.side == normal.side && !g.shares_family(&normal.families)
    });
    let free = &free.unwrap().name;
    let clash = |lines, own, name: &str| {
        let p = target("ring", NONE, lines);
        p.clash(class, own, &wanted(name)).is_some()
    };
    let alone = || vec![line(1, &[(&normal.name, 1)])];
    assert!(clash(alone(), None, &special.name));
    assert!(!clash(alone(), None, free));
    // As another choice for the same slot it is fine.
    assert!(!clash(alone(), Some(0), &special.name));
    // One of two is wanted: the other one is still possible, but not both.
    let of_two = |count| vec![line(count, &[(&normal.name, 1), (free, 1)])];
    assert!(!clash(of_two(1), None, &special.name));
    assert!(clash(of_two(2), None, &special.name));
}
