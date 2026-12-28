//! The results of single actions on concrete items, against the modeler.

use super::*;

/// All results with their odds. Only for actions that add at most two mods.
fn all_results(b: &Bench, it: &Item, action: usize) -> HashMap<State, f64> {
    let reforge = matches!(b.recipes[action].action.op, Op::Reforge { .. });
    let mut out = HashMap::new();
    let mut todo = vec![(Answers::default(), 1.0)];
    while let Some((ans, p)) = todo.pop() {
        match b.step(it, action, &ans) {
            Step::Done(x) => *out.entry(b.state(&x)).or_default() += p,
            Step::Pick { from, .. } => {
                let n = if reforge { 1 } else { from.len() };
                for &i in &from[..n] {
                    let mut a = ans.clone();
                    a.picked.push(i);
                    todo.push((a, p / n as f64));
                }
            }
            Step::Add { options, .. } => {
                for o in options {
                    let mut a = ans.clone();
                    a.added.push(o.new);
                    todo.push((a, p * o.chance.unwrap()));
                }
            }
        }
    }
    out
}

/// Random crafts through every action. The odds shown to the player have to add up to the
/// modeler's kernel, and every result has to be one the modeler expects.
#[test]
fn concrete_results_match_the_modeler() {
    std::thread::scope(|scope| {
        for (k, p) in problems().into_iter().enumerate() {
            scope.spawn(move || {
                let b = exact_bench(&p);
                let mut rng = Rng(99 + k as u64);
                let (mut compared, mut sampled) = (HashMap::new(), HashMap::new());
                let mut tried: HashMap<String, usize> = HashMap::new();
                for _ in 0..40 {
                    let mut it = Item::base();
                    for _ in 0..14 {
                        let usable: Vec<usize> = (0..b.recipes.len())
                            .filter(|&a| {
                                b.usable(&it, a) && !matches!(b.recipes[a].action.op, Op::Restart)
                            })
                            .collect();
                        if usable.is_empty() {
                            break;
                        }
                        // First a kind of action, then one of that kind: there are many Reforges.
                        let kind = |a: usize| {
                            format!("{:?}", std::mem::discriminant(&b.recipes[a].action.op))
                        };
                        let first = usable[rng.below(usable.len())];
                        let mut kinds: Vec<String> = usable.iter().map(|&a| kind(a)).collect();
                        kinds.sort();
                        kinds.dedup();
                        // Some kinds need a rare kind of item: often take the least tried one.
                        let chosen = if rng.next() < 0.3 {
                            kinds
                                .iter()
                                .min_by_key(|&k| tried.get(k).copied().unwrap_or(0))
                                .unwrap()
                        } else {
                            &kinds[rng.below(kinds.len())]
                        };
                        let same: Vec<usize> = usable
                            .iter()
                            .copied()
                            .filter(|&a| kind(a) == *chosen)
                            .collect();
                        let a = if rng.next() < 0.2 {
                            first
                        } else {
                            same[rng.below(same.len())]
                        };
                        *tried.entry(kind(a)).or_insert(0) += 1;
                        let op = &b.recipes[a].action.op;
                        let name = &b.recipes[a].action.name;
                        let expected: HashMap<State, f64> =
                            b.kernel(&it, a).unwrap().into_iter().collect();
                        let adds = match op {
                            Op::Alchemy | Op::Desecrate { .. } => 9,
                            Op::Reforge {
                                prefix,
                                suffix,
                                bloodmark,
                            } => prefix.count + suffix.count + u8::from(!bloodmark.is_empty()),
                            _ => 1,
                        };
                        if adds <= 1 {
                            let got = all_results(&b, &it, a);
                            for (s, p) in expected.iter().chain(&got) {
                                let (x, y) = (
                                    expected.get(s).copied().unwrap_or(0.0),
                                    got.get(s).copied().unwrap_or(0.0),
                                );
                                assert!(
                                    (x - y).abs() < 1e-9,
                                    "{name} on {it:?}: modeler {x}, craft along {y}, {p}\n{}",
                                    b.model.describe(s)
                                );
                            }
                            *compared.entry(kind(a)).or_insert(0) += 1;
                        }
                        let next = random_result(&b, &it, a, &mut rng);
                        // At the Well of Souls a player may take something the modeler never would.
                        if !matches!(op, Op::Desecrate { .. }) {
                            assert!(
                                expected.contains_key(&b.state(&next)),
                                "{name}: {it:?} to {next:?}"
                            );
                            *sampled.entry(kind(a)).or_insert(0) += 1;
                        }
                        it = next;
                    }
                }
                // Without room for mods, or on a base that is always Rare, no action uses a Magic item.
                let magic = |side| b.capacity(ItemRarity::Magic, side, 0, &[]);
                let magic = magic(Side::Prefix) + magic(Side::Suffix) > 0
                    && b.start_rarity() != ItemRarity::Rare;
                // Jewels have fewer currencies.
                let least = match magic && p.methods.desecration {
                    true if b.class.is_jewel() => 8,
                    true => 9,
                    false => 7,
                };
                assert!(
                    compared.len() >= least,
                    "{}: only {} kinds of actions compared",
                    p.class,
                    compared.len()
                );
                // A rune of Aldur needs a nearly finished item, which random crafts rarely make.
                sampled.remove(&format!("{:?}", std::mem::discriminant(&Op::AldurRune)));
                // On jewels, the only mod to put a single Forgemark on is an unwanted one of an emotion.
                let on = Markable::Crafted;
                let single = std::mem::discriminant(&Op::Forgemark { on, min_level: 0 });
                let rare = |k: &str| b.class.is_jewel() && k == format!("{single:?}");
                assert!(
                    (sampled.iter()).all(|(k, &n)| n >= if rare(k) { 1 } else { 3 }),
                    "{}: {sampled:?}",
                    p.class
                );
            });
        }
    });
}

/// A mod that blocks a wanted one is not just another unwanted mod: the solver must know that the
/// wanted one can't be added next to it.
#[test]
fn blocking_mods_block_the_wanted_one() {
    let wanted = [
        ("two_hand_mace", "PhysicalDamage", 75),
        ("two_hand_mace", "LocalPhysicalDamagePercent", 60),
        ("ring", "FireResistance", 60),
        ("amulet", "IncreasedLife", 60),
    ];
    let (mut low, mut others) = (0, 0);
    for (class, family, level) in wanted {
        let b = exact_bench(&problem(class, ALL, &[(1, &[(family, level)])]));
        let exalt = (0..b.recipes.len()).find(|&a| b.recipes[a].action.name == "Exalt");
        let exalt = exalt.expect("Exalt is always offered");
        let hit = |m: ItemMod| {
            let it = Item {
                rarity: ItemRarity::Rare,
                mods: vec![m],
                ..Item::base()
            };
            let after = b.kernel(&it, exalt).expect("there is room");
            after.iter().any(|(s, _)| s.tgt[0] == GOOD)
        };
        let side = b.model.pool.groups[b.model.targets[0].group].side;
        assert!(hit(ItemMod::new(Kind::Other(side.into()))));
        for (group, g) in b.class.pool.groups.iter().enumerate() {
            for tier in 0..g.tiers.len() {
                let kind = Kind::Regular { group, tier };
                match b.wanted(kind) {
                    Some(true) => continue,
                    Some(false) => low += 1,
                    None if b.blocks(kind) => others += 1,
                    None => continue,
                }
                let text = b.mod_text(kind);
                assert!(!hit(ItemMod::new(kind)), "{class}: {text} blocks {family}");
            }
        }
    }
    println!("{low} low tiers, {others} other mods");
    assert!(low > 20 && others > 0);
}

/// Many Chaos Orbs in one step: the results agree with rolling them one by one.
#[test]
fn repeated_chaos() {
    let methods = Methods {
        fracturing: true,
        desecration: true,
        ..Methods::default()
    };
    let all = [
        problem(
            "amulet",
            methods,
            &[
                (1, &[("IncreasedLife", 54)]),
                (1, &[("BaseSpirit", 54)]),
                (
                    1,
                    &[
                        ("FireResistance", 60),
                        ("ColdResistance", 60),
                        ("LightningResistance", 60),
                    ],
                ),
            ],
        ),
        problem(
            "crossbow",
            ALL,
            &[
                (1, &[("LocalPhysicalDamagePercent", 60)]),
                (1, &[("PhysicalDamage", 54)]),
                (1, &[("IncreasedAttackSpeed", 22)]),
            ],
        ),
    ];
    for p in all {
        let b = bench(&p);
        let mut rng = Rng(5);
        let (mut it, mut seen, mut single) = (Item::base(), 0, 0);
        let mut tried: Vec<State> = Vec::new();
        for _ in 0..400_000 {
            let Some(a) = b.advise(&it).action else {
                it = Item::base();
                continue;
            };
            let state = b.state(&it);
            if matches!(b.recipes[a].action.op, Op::Chaos { .. })
                && !tried.contains(&state)
                && seen < 6
            {
                tried.push(state);
                match b.repeat(&it, a) {
                    Some(r) => {
                        seen += 1;
                        check_repeat(&b, &it, &r, &mut rng);
                    }
                    None => single += 1,
                }
            }
            it = random_result(&b, &it, a, &mut rng);
        }
        println!("{}: {seen} repeated, {single} single", p.class);
        assert!(seen > 0);
    }
}

fn check_repeat(b: &Bench, it: &Item, r: &poe_calc::repeat::Repeat, rng: &mut Rng) {
    let price = b.recipes[r.action].action.cost;
    let cost = r.average * price + r.ends.iter().map(|e| e.chance * e.cost).sum::<f64>();
    let advice = b.advise(it).cost;
    println!(
        "{:?}\n  {:.1} uses, {cost:.1} Ex, {advice:.1} Ex",
        it.mods
            .iter()
            .map(|m| b.mod_text(m.kind))
            .collect::<Vec<_>>(),
        r.average
    );
    assert!((cost / advice - 1.0).abs() < 3e-3);
    for list in [&r.ends, &r.going] {
        assert!((list.iter().map(|e| e.chance).sum::<f64>() - 1.0).abs() < 1e-4);
        for e in list.iter().take(8) {
            println!(
                "  {:.4} {} {:?} then {:?}, {:.0} Ex, {:?}, {} mods",
                e.chance,
                e.text,
                e.affixes,
                e.next.map(|a| &b.recipes[a].action.name),
                e.cost,
                e.finish,
                e.new.iter().map(|n| n.1.len()).sum::<usize>()
            );
        }
        for e in list {
            let item = e
                .item
                .as_ref()
                .unwrap_or_else(|| panic!("no item: {}", e.text));
            assert_eq!(
                [b.count(item, Side::Prefix), b.count(item, Side::Suffix)],
                e.affixes
            );
            assert_eq!(item.mods.len(), it.mods.len());
            let next = b.advise(item);
            assert!(
                (next.cost - e.cost).abs() < 0.05 * e.cost + 0.02 * advice,
                "{} {}",
                next.cost,
                e.cost
            );
        }
    }
    // One by one.
    let n = 3000;
    let mut uses = 0.0;
    let mut after: HashMap<Option<usize>, [f64; 2]> = HashMap::new(); // by the next action
    for e in &r.ends {
        after.entry(e.next).or_default()[0] += e.chance;
    }
    for _ in 0..n {
        let mut x = it.clone();
        let next = loop {
            x = random_result(b, &x, r.action, rng);
            uses += 1.0;
            let next = b.advise(&x).action;
            if next != Some(r.action) {
                break next;
            }
        };
        after.entry(next).or_default()[1] += 1.0 / f64::from(n);
    }
    println!("  simulated: {:.1} uses, {after:?}", uses / f64::from(n));
    for [chance, share] in after.values() {
        assert!((chance - share).abs() < 0.05);
    }
    assert!((uses / f64::from(n) / r.average - 1.0).abs() < 0.1);
}
