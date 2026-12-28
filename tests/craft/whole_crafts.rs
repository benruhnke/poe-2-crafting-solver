//! Whole crafts on concrete items, against the solver's expected cost.

use super::*;

/// What the Well of Souls offers, and what a player who follows the advice takes.
fn reveal(
    b: &Bench,
    it: &Item,
    ans: &Answers,
    action: usize,
    options: &[Candidate],
    reveal: &Reveal,
    rng: &mut Rng,
) -> ItemMod {
    let Op::Desecrate { side, .. } = b.recipes[action].action.op else {
        unreachable!()
    };
    // Side without an omen: weighted by the pool, as in 03_systems.md.
    let weight = |o: &Candidate| {
        if let Kind::Regular { group, tier } = o.new.kind {
            b.model.pool.groups[group].tiers[tier].weight
        } else {
            0.0
        }
    };
    let total = |s: Side| {
        options
            .iter()
            .filter(|o| b.side(o.new.kind) == s)
            .map(weight)
            .sum::<f64>()
    };
    let side = side.filter(|&s| total(s) > 0.0).unwrap_or(
        if rng.next() < total(Side::Prefix) / (total(Side::Prefix) + total(Side::Suffix)) {
            Side::Prefix
        } else {
            Side::Suffix
        },
    );
    let cost = |m: ItemMod| {
        let mut a = ans.clone();
        a.added.push(m);
        let Step::Done(x) = b.step(it, action, &a) else {
            unreachable!()
        };
        b.advise(&x).cost
    };
    let mut best = (f64::INFINITY, options[0].new);
    for attempt in 0..2 {
        let mut pool: Vec<(ItemMod, f64)> = options
            .iter()
            .filter(|o| b.side(o.new.kind) == side)
            .map(|o| {
                (
                    o.new,
                    if matches!(o.new.kind, Kind::Special(_)) {
                        b.model.options.exclusive_weight
                    } else {
                        weight(o)
                    },
                )
            })
            .collect();
        best = (f64::INFINITY, options[0].new);
        for k in 0..3 {
            // The first option is a desecration-only mod, if there are any.
            let forced = k == 0 && pool.iter().any(|x| matches!(x.0.kind, Kind::Special(_)));
            let ok = |x: &(ItemMod, f64)| !forced || matches!(x.0.kind, Kind::Special(_));
            let mut u = rng.next() * pool.iter().filter(|x| ok(x)).map(|x| x.1).sum::<f64>();
            let i = pool
                .iter()
                .position(|x| {
                    ok(x) && {
                        u -= x.1;
                        u <= 0.0
                    }
                })
                .unwrap();
            let (m, _) = pool[i];
            // Of equally useless mods, take a desecration-only one.
            let c = cost(m)
                * if matches!(m.kind, Kind::Special(_)) {
                    0.99
                } else {
                    1.0
                };
            if c < best.0 {
                best = (c, m);
            }
            pool.retain(|x| match (x.0.kind, m.kind) {
                (Kind::Regular { group: a, .. }, Kind::Regular { group: b, .. }) => a != b,
                (a, b) => a != b,
            });
        }
        match reveal.reroll_above[side as usize] {
            Some(limit) if attempt == 0 && best.0 > limit => {}
            _ => break,
        }
    }
    best.1
}

const RUNS: usize = 4000;

/// Whole crafts on concrete items, always taking the suggested action. The average cost has to be
/// the solver's expected cost, and the solution has to know every item on the way.
#[test]
fn following_the_advice_costs_what_the_solver_says() {
    std::thread::scope(|scope| {
        for p in problems().into_iter().chain([many_alternatives()]) {
            scope.spawn(move || {
                let b = bench(&p);
                let t = std::time::Instant::now();
                let workers: Vec<Vec<f64>> = std::thread::scope(|scope| {
                    let run = |w: u64| {
                        let b = &b;
                        move || {
                            let mut rng = Rng(1234 + w);
                            (0..RUNS)
                                .map(|_| {
                                    let (mut it, mut cost) = (Item::base(), 0.0);
                                    loop {
                                        let advice = b.advise(&it);
                                        assert!(advice.exact, "not in the solution: {it:?}");
                                        let Some(a) = advice.action else { return cost };
                                        cost += b.recipes[a].action.cost;
                                        let mut ans = Answers::default();
                                        it = loop {
                                            match b.step(&it, a, &ans) {
                                                Step::Done(x) => break x,
                                                Step::Add {
                                                    options,
                                                    reveal: Some(r),
                                                    ..
                                                } => ans.added.push(reveal(
                                                    b, &it, &ans, a, &options, &r, &mut rng,
                                                )),
                                                Step::Pick { from, .. }
                                                    if matches!(
                                                        b.recipes[a].action.op,
                                                        Op::Reforge { .. }
                                                    ) =>
                                                {
                                                    ans.picked.push(from[0])
                                                }
                                                Step::Pick { from, .. } => {
                                                    ans.picked.push(from[rng.below(from.len())])
                                                }
                                                Step::Add { options, .. } => {
                                                    let odds: Vec<f64> = options
                                                        .iter()
                                                        .map(|o| o.chance.unwrap_or(0.0))
                                                        .collect();
                                                    let mut u =
                                                        rng.next() * odds.iter().sum::<f64>();
                                                    let i = odds.iter().position(|w| {
                                                        u -= w;
                                                        u <= 0.0 && *w > 0.0
                                                    });
                                                    ans.added.push(
                                                        options[i.unwrap_or(options.len() - 1)].new,
                                                    );
                                                }
                                            }
                                        };
                                    }
                                })
                                .collect()
                        }
                    };
                    let h: Vec<_> = (0..2).map(|w| scope.spawn(run(w))).collect();
                    h.into_iter().map(|h| h.join().unwrap()).collect()
                });
                let costs: Vec<f64> = workers.concat();
                let n = costs.len() as f64;
                let mean = costs.iter().sum::<f64>() / n;
                let error = (costs.iter().map(|c| (c - mean).powi(2)).sum::<f64>() / n / n).sqrt();
                let expected = b.solution.header.overview.expected - p.base_price; // the simulated crafts begin with a base
                println!(
                    "{:?} {}: {mean:.1} +- {error:.1} Ex, solver {expected:.1}",
                    t.elapsed(),
                    p.class
                );
                assert!(
                    (mean - expected).abs() < 4.0 * error + 0.01 * expected,
                    "{}: {mean} +- {error}, solver {expected}",
                    p.class
                );
            });
        }
    });
}

/// A player can leave the plan in any way the game allows and still gets advice.
#[test]
fn there_is_advice_off_the_plan() {
    let b = bench(&problems()[2]);
    let mut rng = Rng(77);
    let (mut exact, mut estimated) = (0, 0);
    let mut it = Item::base();
    for _ in 0..3000 {
        let a = b.advise(&it);
        assert!(a.cost.is_finite() && a.cost >= 0.0);
        if a.exact {
            exact += 1
        } else {
            estimated += 1
        }
        if let Some(best) = a.action {
            // Prices of the essences for interchangeable targets differ a little.
            let list = b.alternatives(&it);
            assert!(
                !a.exact || a.cost <= list[0].1 + 0.5,
                "{} better than {}",
                list[0].1,
                a.cost
            );
            assert!(
                list.iter().any(|x| x.0 == best),
                "{} on {it:?}",
                b.recipes[best].action.name
            );
            let odds: f64 = b.outcomes(&it, best).iter().map(|o| o.chance).sum();
            assert!((odds - 1.0).abs() < 1e-4);
        }
        let usable: Vec<usize> = (0..b.recipes.len()).filter(|&a| b.usable(&it, a)).collect();
        it = if a.action.is_none() {
            Item::base()
        } else {
            random_result(&b, &it, usable[rng.below(usable.len())], &mut rng)
        };
    }
    println!("{exact} items in the solution, {estimated} estimated");
    assert!(exact > 3 * estimated);
}

/// What a Lock shows on a concrete item: a result for every currency. A side omen shows the same as
/// the currency without it, unless it forces the change to the other side.
fn shown(b: &Bench, it: &Item, rng: &mut Rng) -> Vec<(usize, Item)> {
    let op = |a: usize| &b.recipes[a].action.op;
    let side = |a: usize| match op(a) {
        Op::Exalt { side, .. } | Op::Annul { side, .. } | Op::Chaos { side, .. } => *side,
        _ => None,
    };
    let key = |a: usize| {
        let mut o = op(a).clone();
        if let Op::Exalt { side, .. } | Op::Annul { side, .. } | Op::Chaos { side, .. } = &mut o {
            *side = None;
        }
        format!("{o:?}")
    };
    let usable: Vec<usize> = (0..b.recipes.len())
        .filter(|&a| can_foresee(op(a)) && b.usable(it, a))
        .collect();
    let mut plain: HashMap<String, Item> = HashMap::new();
    let open = [Side::Prefix, Side::Suffix]
        .iter()
        .all(|&s| b.count(it, s) < b.capacity(it.rarity, s, it.runes, &it.mods));
    // The mod that `x` has more or less than `y`.
    let differs = |x: &Item, y: &Item| x.mods.iter().find(|m| !y.mods.contains(m)).copied();
    let mut out = Vec::new();
    for &a in usable.iter().filter(|&&a| side(a).is_none()) {
        let x = random_result(b, it, a, rng);
        plain.insert(key(a), x.clone());
        out.push((a, x));
    }
    for &a in usable.iter().filter(|&&a| side(a).is_some()) {
        // Sides of the removed mod, or else of the added ones.
        let same = plain.get(&key(a)).filter(|x| {
            let gone = it.mods.iter().find(|m| !x.mods.contains(m));
            let changed: Vec<Side> = match gone {
                Some(m) => vec![b.side(m.kind)],
                None => x.mods[it.mods.len()..]
                    .iter()
                    .map(|m| b.side(m.kind))
                    .collect(),
            };
            changed.iter().all(|s| Some(*s) == side(a))
        });
        let mut x = same
            .cloned()
            .unwrap_or_else(|| random_result(b, it, a, rng));
        // With room on both sides, a Chaos Orb adds the same mod whatever it removes.
        if same.is_none()
            && open
            && matches!(op(a), Op::Chaos { .. })
            && let Some(new) = plain.get(&key(a)).and_then(|p| differs(p, it))
            && let Some(gone) = differs(it, &x)
        {
            let mut rest = it.clone();
            rest.mods.retain(|m| *m != gone);
            let group = b.group_data(new.kind).unwrap();
            let blocked = rest.mods.iter().any(|m| {
                b.group_data(m.kind)
                    .is_some_and(|g| g.shares_family(&group.families))
            });
            if !blocked {
                rest.foresight = false;
                rest.mods.push(new);
                x = rest;
            }
        }
        out.push((a, x));
    }
    out
}

/// Whole crafts with cheap Locks: take the best result that is shown, if it is worth it.
#[test]
fn crafting_with_a_lock_costs_what_the_solver_says() {
    let mut prices = data().prices.clone();
    prices.set(LOCK, 60.0);
    prices.set(CLEAR_FORESIGHT, 20.0);
    let data = data().with_prices(prices, "cheap Locks".into());
    let mut p = problem(
        "crossbow",
        Methods {
            desecration: false,
            forgemarks: false,
            lock: true,
            ..ALL
        },
        &[
            (1, &[("PhysicalDamage", 54)]),
            (1, &[("LocalPhysicalDamagePercent", 60)]),
            (1, &[("IncreasedAttackSpeed", 30)]),
        ],
    );
    let expected = |p: &Problem| {
        let s = solve(&data, p, Arc::<Control>::default()).unwrap();
        (s.cost(), s)
    };
    let (cost, solved) = expected(&p);
    let solution = Arc::new(Solution::new(&solved, &data, 0.0).unwrap());
    let b = Bench {
        class: Arc::new(data.class(&p.class).unwrap().clone()),
        model: solution.model(&data).unwrap(),
        recipes: Arc::new(solution.header.problem.recipes(&data).unwrap()),
        solution: solution.clone(),
    };
    p.methods.lock = false;
    let (without, plain) = expected(&p);
    assert!(cost < 0.99 * without, "{cost} with, {without} without");
    let plain = Solution::new(&plain, &data, 0.0).unwrap();
    let limit = plain.header.overview.lock.as_ref().unwrap();
    assert!(limit.limit > 60.0);
    assert!(solution.header.overview.lock.is_none());
    let shopping = &solution.header.overview.shopping;
    let spent: f64 = shopping.iter().map(|x| x.count * x.price).sum();
    assert!((spent / solution.header.overview.expected - 1.0).abs() < 0.03);

    let clear = b.clear_action().unwrap();
    let price = |a: usize| b.recipes[a].action.cost;
    let mut rng = Rng(77);
    let (mut costs, mut locks) = (Vec::new(), 0);
    for _ in 0..3000 {
        let (mut it, mut spent) = (Item::base(), 0.0);
        loop {
            let advice = b.advise(&it);
            assert!(advice.exact);
            let Some(mut a) = advice.action else { break };
            spent += price(a);
            if matches!(b.recipes[a].action.op, Op::Lock) {
                locks += 1;
                let same = b.alternatives(&it).into_iter().find(|x| x.0 == a).unwrap();
                assert!((same.1 / advice.cost - 1.0).abs() < 1e-3);
                let Step::Done(ready) = b.step(&it, a, &Answers::default()) else {
                    panic!("a Lock asks nothing")
                };
                assert!(ready.foresight);
                assert!(!b.foreseen(&ready).is_empty());
                // The solver compares either single or double Exalts per Lock. For this target double
                // ones are better, so the player leaves out the others.
                let single =
                    |a: usize| matches!(b.recipes[a].action.op, Op::Exalt { count: 1, .. });
                let results = shown(&b, &ready, &mut rng)
                    .into_iter()
                    .filter(|x| !single(x.0));
                let (total, used, next) = results
                    .map(|(a, x)| (price(a) + b.advise(&x).cost, a, x))
                    .min_by(|x, y| x.0.total_cmp(&y.0))
                    .unwrap();
                assert!(!next.foresight);
                if total < price(clear) + advice.cost {
                    spent += price(used);
                    it = next;
                    continue;
                }
                a = clear;
                spent += price(clear);
                it = ready;
            }
            it = random_result(&b, &it, a, &mut rng);
        }
        costs.push(spent);
    }
    let n = costs.len() as f64;
    let mean = costs.iter().sum::<f64>() / n;
    let error = (costs.iter().map(|c| (c - mean).powi(2)).sum::<f64>() / n / n).sqrt();
    println!("{mean:.1} +- {error:.1}, solver {cost:.1}, {locks} Locks");
    assert!(locks > 100);
    assert!((mean - cost).abs() < 4.0 * error + 0.01 * cost);
}

/// The chance to finish an item agrees with simulated crafts that end when it is given up.
#[test]
fn chance_to_finish() {
    let small = [
        problem(
            "sapphire",
            ALL,
            &[
                (1, &[("EnergyShieldPercent", 1)]),
                (1, &[("CriticalStrikeMultiplier", 1)]),
            ],
        ),
        problem(
            "amulet",
            ALL,
            &[(1, &[("IncreasedLife", 60)]), (1, &[("BaseSpirit", 1)])],
        ),
    ];
    for p in small {
        let b = bench(&p);
        let mut rng = Rng(77);
        // From a new base, and from what the first two steps make of it.
        let mut it = Item::base();
        for _ in 0..3 {
            let chance = b.chance(&it).unwrap();
            let finished = |rng: &mut Rng| {
                let mut x = it.clone();
                loop {
                    match b.advise(&x).action {
                        None => return true,
                        Some(a) if b.is_restart(a) => return false,
                        Some(a) => x = random_result(&b, &x, a, rng),
                    }
                }
            };
            let n = 20_000;
            let share = (0..n).filter(|_| finished(&mut rng)).count() as f64 / f64::from(n);
            println!("{}: {chance:.4}, simulated {share:.4}", p.class);
            let error = (chance * (1.0 - chance) / f64::from(n)).sqrt();
            assert!((share - chance).abs() < 4.0 * error + 0.02 * chance);
            let action = b.advise(&it).action.unwrap();
            // The outcomes add up to it.
            let outcomes = b.outcomes(&it, action);
            let sum: f64 = outcomes.iter().map(|o| o.chance * o.finish.unwrap()).sum();
            assert!(
                (sum - chance).abs() < 1e-3 * chance.max(1e-3),
                "{sum} {chance}"
            );
            it = random_result(&b, &it, action, &mut rng);
        }
        let need = b.solution.header.need().average;
        let fresh = b.chance(&Item::base()).unwrap();
        assert!((need * fresh - 1.0).abs() < 0.05, "{need} bases, {fresh}");
    }
}
