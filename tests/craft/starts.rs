//! What bought Magic and fractured items are worth.

use super::*;

/// Solve again with an item on offer at the start: is it bought at this price, and what does a
/// finished item cost then?
fn offer(solved: &mut Solved, dist: &[(State, f64)], price: f64) -> (bool, f64) {
    let base_price = solved.problem.base_price;
    let mdp = &mut solved.mdp;
    let (start, transitions) = (mdp.start, mdp.next_state.len());
    for (s, p) in dist {
        mdp.next_state.push(mdp.index[s] as u32);
        mdp.next_prob.push(*p as f32);
    }
    let choice = Choice {
        action: 0,
        cost: price - base_price, // instead of the base
        start: transitions,
        end: mdp.next_state.len(),
    };
    mdp.choices[start].push(choice);
    let (policy, values, _) = mdp.optimize(solved.policy.clone()).unwrap();
    mdp.choices[start].pop();
    mdp.next_state.truncate(transitions);
    mdp.next_prob.truncate(transitions);
    let bought = policy[start] == mdp.choices[start].len();
    (bought, values[start] + base_price)
}

/// The break-even prices, against solving again with the Magic item on offer at the start, a little
/// cheaper and a little dearer than that.
#[test]
fn magic_starts_break_even_at_their_price() {
    let methods = Methods { rune: false, ..ALL };
    let lines: [(usize, &[(&str, u32)]); 3] = [
        (1, &[("PhysicalDamage", 60)]),
        (1, &[("LocalPhysicalDamagePercent", 60)]),
        (1, &[("IncreasedAttackSpeed", 30)]),
    ];
    let p = problem("crossbow", methods, &lines);
    let b = bench(&p);
    let fresh = b.solution.header.overview.expected;
    let starts = b.magic_starts();
    // Three single mods, and each prefix with the suffix.
    assert_eq!(starts.len(), 5, "{starts:#?}");
    assert!(starts.is_sorted_by(|x, y| x.price >= y.price));
    // The items to start with are the ones the prices are for.
    for s in &starts {
        let Worth {
            price: worth,
            exact,
            ..
        } = b.worth(&s.item);
        assert!(exact && (worth - s.price.max(0.0)).abs() < 1e-3 * fresh);
    }

    let mut solved = solve(data(), &p, Arc::new(Control::default())).unwrap();
    let mut offer = |dist: &[(State, f64)], price: f64| offer(&mut solved, dist, price);
    let mut check = |dist: &[(State, f64)], price: f64| {
        let (bought, cost) = offer(dist, 0.99 * price);
        assert!(bought && cost < fresh, "{cost} instead of {fresh}");
        let (bought, cost) = offer(dist, 1.01 * price);
        assert!(!bought && (cost / fresh - 1.0).abs() < 1e-6);
    };
    for (family, level, name) in [
        ("PhysicalDamage", 60, "Adds Physical Damage T3+"),
        (
            "LocalPhysicalDamagePercent",
            60,
            "increased Physical Damage T3+",
        ),
        ("IncreasedAttackSpeed", 30, "increased Attack Speed T2+"),
    ] {
        let wanted = |family: &str, level: u32| {
            let group = b.class.pool.group_index(family).unwrap();
            let tiers = &b.class.pool.groups[group].tiers;
            let tier = tiers.iter().position(|t| t.level >= level).unwrap();
            ItemMod::new(Kind::Regular { group, tier })
        };
        let state = |mods: Vec<ItemMod>| {
            b.state(&Item {
                rarity: ItemRarity::Magic,
                mods,
                rune: false,
                foresight: false,
                runes: 0,
            })
        };
        let a = wanted(family, level);
        let Kind::Regular { group, .. } = a.kind else {
            unreachable!()
        };
        let single = starts.iter().find(|s| s.mods == [name]).unwrap();
        check(&[(state(vec![a]), 1.0)], single.price);
        let spoiled = b
            .model
            .magic_with_unwanted(b.model.target_of_group(group).unwrap());
        check(&spoiled.unwrap(), single.price_with_unwanted.unwrap());
        if family != "IncreasedAttackSpeed" {
            let pair = starts
                .iter()
                .find(|s| s.mods.len() == 2 && s.mods[0] == name);
            let speed = wanted("IncreasedAttackSpeed", 30);
            check(&[(state(vec![a, speed]), 1.0)], pair.unwrap().price);
        }
    }
}

/// How many mods a Magic item has room for depends on the base.
#[test]
fn magic_starts_fit_the_base() {
    let lines: [(usize, &[(&str, u32)]); 3] = [
        (1, &[("IncreasedLife", 38)]),
        (1, &[("IncreasedMana", 60)]),
        (1, &[("FireResistance", 48)]),
    ];
    let starts = |class: &str, base: Option<&str>| {
        let p = Problem {
            base: base.map(String::from),
            ..problem(class, ALL, &lines)
        };
        let mut mods: Vec<usize> = bench(&p)
            .magic_starts()
            .iter()
            .map(|s| s.mods.len())
            .collect();
        mods.sort_unstable();
        mods
    };
    // Life, Mana, fire; Life or Mana with fire.
    assert_eq!(starts("ring", None), [1, 1, 1, 2, 2]);
    // No prefix on a Magic item.
    assert_eq!(starts("amulet", Some("Twisted Amulet")), [1]);
    // No suffix on a Magic item: Life or Mana.
    assert_eq!(starts("amulet", Some("Distorted Amulet")), [1, 1]);
    // Never Magic.
    assert!(starts("ring", Some("Penumbra Ring")).is_empty());
}

/// What bought fractured items are worth: against solving again with the item on offer, and against
/// simulated crafts that start from it. With and without methods that fracture mods themselves.
#[test]
fn fractured_starts_break_even_at_their_price() {
    let spirit: &[(usize, &[(&str, u32)])] = &[
        (1, &[("IncreasedLife", 60)]),
        (1, &[("MaximumLifeIncreasePercent", 75)]),
        (1, &[("BaseSpirit", 54)]),
    ];
    let only_orbs = Methods {
        forgemarks: false,
        fracturing: false,
        ..ALL
    };
    let base = |name: &str, methods| Problem {
        base: Some(name.into()),
        ..problem("amulet", methods, &spirit[..2])
    };
    for (p, counts) in [
        (problem("amulet", ALL, spirit), vec![0, 3, 5]),
        (problem("amulet", only_orbs, spirit), vec![0, 3, 5]),
        (base("Penumbra Amulet", only_orbs), vec![0, 3, 5]),
        (base("Twisted Amulet", only_orbs), vec![0, 3, 4]),
        (base("Absent Amulet", only_orbs), vec![0, 3]),
    ] {
        let b = bench(&p);
        let fresh = b.solution.header.overview.expected;
        let starts = b.fractured_starts();
        println!("{:?}: {fresh:.0} Ex", p.base);
        assert_eq!(starts.len(), p.lines.len());
        assert!(starts.is_sorted_by(|x, y| x.offers[0].price >= y.offers[0].price));
        let mut solved = solve(data(), &p, Arc::new(Control::default())).unwrap();
        for s in &starts {
            let list = s.offers.iter();
            assert!(list.clone().map(|o| o.unwanted).eq(counts.iter().copied()));
            let texts = list.map(|o| {
                let action = &b.recipes[o.action].action.name;
                format!("{} unwanted: {:.1} Ex, {action}", o.unwanted, o.price)
            });
            println!(
                "  {}: {}",
                s.fractured,
                texts.collect::<Vec<_>>().join("; ")
            );
        }
        let i = (0..b.model.targets.len())
            .find(|&i| {
                let group = &b.class.pool.groups[b.model.targets[i].group];
                starts[0].fractured.starts_with(&group_label(group))
            })
            .unwrap();
        for (s, o) in starts
            .iter()
            .flat_map(|s| s.offers.iter().map(move |o| (s, o)))
        {
            let mut item = s.item.clone();
            b.add_unwanted(&mut item, o.unwanted);
            assert_eq!(item.mods.len(), 1 + o.unwanted);
            // The price is for the worst split of the unwanted mods.
            let Worth {
                price: worth,
                exact,
                ..
            } = b.worth(&item);
            assert!(
                exact && worth > o.price - 1e-3 * fresh,
                "{worth} {}",
                o.price
            );
        }
        for o in &starts[0].offers {
            assert!(o.price > 0.01 * fresh && o.price < fresh);
            // The worst split is the one that breaks even; the others are worth a little more.
            let splits = (0..=o.unwanted)
                .filter_map(|n| b.model.fractured_start(i, [n, o.unwanted - n]))
                .map(|d| {
                    assert!((d.iter().map(|x| x.1).sum::<f64>() - 1.0).abs() < 1e-9);
                    let (cheap, _) = offer(&mut solved, &d, 0.99 * o.price);
                    let (dear, cost) = offer(&mut solved, &d, 1.01 * o.price);
                    assert!(cheap);
                    assert!(dear || (cost / fresh - 1.0).abs() < 1e-6);
                    dear
                });
            assert!(!splits.collect::<Vec<_>>().iter().all(|&dear| dear));
        }
        // From the clean item, with a new base after a Restart.
        let clean = b.model.fractured_start(i, [0, 0]).unwrap();
        let start = std::mem::replace(&mut solved.mdp.start, solved.mdp.index[&clean[0].0]);
        let sim = solved.mdp.simulate(&solved.policy, 20_000, 40_000_000, 7);
        solved.mdp.start = start;
        let price = fresh - sim.mean;
        println!("  simulated: {price:.1} Ex");
        assert!((price - starts[0].offers[0].price).abs() < 0.04 * fresh);
        // The same through "Set item".
        let group = b.model.targets[i].group;
        let tiers = &b.class.pool.groups[group].tiers;
        let tier = tiers
            .iter()
            .position(|t| t.level >= b.model.targets[i].min_level);
        let kind = Kind::Regular {
            group,
            tier: tier.unwrap(),
        };
        let Worth {
            price: worth,
            exact,
            ..
        } = b.worth(&Item {
            rarity: ItemRarity::Rare,
            mods: vec![ItemMod {
                fractured: true,
                ..ItemMod::new(kind)
            }],
            ..Item::base()
        });
        assert!(exact && (worth - starts[0].offers[0].price).abs() < 1e-3 * worth);
    }
    let key = |methods| problem("amulet", methods, spirit).key(data()).unwrap();
    assert!(key(only_orbs).contains("fractured starts") && !key(ALL).contains("fractured starts"));
}
