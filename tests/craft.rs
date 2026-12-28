//! Craft along: concrete items against the modeler, and whole crafts that follow the advice.

use poe_calc::craft::*;
use poe_calc::data::Side;
use poe_calc::lock::can_foresee;
use poe_calc::moddata::repo_db;
use poe_calc::model::{GOOD, Markable, Op, State};
use poe_calc::prices::PriceSet;
use poe_calc::problem::*;
use poe_calc::solution::{Cache, Solution, Status};
use poe_calc::solve::{Choice, Control};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

const ALL: Methods = Methods {
    essences: true,
    desecration: true,
    forgemarks: true,
    fracturing: true,
    rune: false,
    catalysts: true,
    lock: false,
    fluxes: false,
    aldur: false,
    extra_suffix: false,
};

fn data() -> &'static GameData {
    static DATA: OnceLock<GameData> = OnceLock::new();
    DATA.get_or_init(|| GameData::load(&repo_db(), &PriceSet::built_in()).unwrap())
}

fn problem(class: &str, methods: Methods, lines: &[(usize, &[(&str, u32)])]) -> Problem {
    let lines = lines
        .iter()
        .map(|(count, mods)| Line {
            count: *count,
            mods: mods
                .iter()
                .map(|m| Wanted {
                    group: m.0.into(),
                    min_level: m.1,
                })
                .collect(),
        })
        .collect();
    Problem {
        class: class.into(),
        ilvl: 82,
        base: None,
        base_price: 1.0,
        rising: None,
        lines,
        methods,
        detail: Detail::Fast,
    }
}

fn bench(p: &Problem) -> Bench {
    let s = solve(data(), p, Arc::new(Control::default())).unwrap();
    let solution = Arc::new(Solution::new(&s, data(), 0.0).unwrap());
    Bench {
        class: Arc::new(data().class(&p.class).unwrap().clone()),
        model: solution.model(data()).unwrap(),
        recipes: Arc::new(s.problem.recipes(data()).unwrap()),
        solution,
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
    fn below(&mut self, n: usize) -> usize {
        ((self.next() * n as f64) as usize).min(n - 1)
    }
}

/// Small targets, one per class, with every kind of requirement; then targets with special
/// mods.
fn problems() -> Vec<Problem> {
    let chain = "Desecrated: Attacks Chain 1 additional times";
    let mut chained = problem(
        "crossbow",
        ALL,
        &[
            (1, &[("PhysicalDamage", 65)]),
            (1, &[(chain, 1)]),
            (1, &[("IncreasedAttackSpeed", 22)]),
        ],
    );
    chained.detail = Detail::Fine; // Fast says 3% too much here.
    let onslaught = "Perfect Essence of Haste: (20—25)% chance to gain Onslaught on Killing Hits with this Weapon";
    let flames = "Perfect Essence of Flames: Gain (25—33)% of Damage as Extra Fire Damage";
    let close = "Desecrated: Projectiles have (27—38)% increased Critical Damage Bonus against Enemies within 2m";
    let rune = Methods { rune: true, ..ALL };
    let small = Methods {
        essences: true,
        desecration: true,
        fluxes: true,
        aldur: true,
        extra_suffix: true,
        ..Methods::default()
    };
    let plain = Methods {
        desecration: false,
        ..small
    };
    let pierce = "Kolr's Hunt: Surpassing chance to Pierce a target";
    let magnitude = "Thrud's Might: increased Explicit Fire Modifier magnitudes";
    let jewel = Methods {
        forgemarks: true,
        fracturing: true,
        ..plain
    };
    let jewel = Methods {
        aldur: false,
        fluxes: false,
        extra_suffix: false,
        desecration: true,
        ..jewel
    };
    vec![
        // Jewels: with a mod that only an emotion gives, and with a third suffix.
        problem(
            "ruby",
            jewel,
            &[
                (
                    1,
                    &[(
                        "Potent Liquid Ferocity: (40—60)% increased Effect of Suffixes",
                        1,
                    )],
                ),
                (1, &[("CriticalStrikeMultiplier", 1), ("RageOnHit", 1)]),
            ],
        ),
        problem(
            "diamond",
            jewel,
            &[
                (1, &[("EnergyShieldPercent", 1)]),
                (
                    1,
                    &[(
                        "Concentrated Liquid Isolation: +1% to Maximum Chaos Resistance",
                        1,
                    )],
                ),
            ],
        ),
        problem(
            "sapphire",
            jewel,
            &[
                (1, &[("EnergyShieldPercent", 1)]),
                (
                    3,
                    &[
                        ("CriticalStrikeMultiplier", 1),
                        ("IncreasedCastSpeed", 1),
                        ("SkillEffectDuration", 1),
                        ("ManaGainedOnKillPercentage", 1),
                    ],
                ),
            ],
        ),
        problem(
            "emerald",
            jewel,
            &[
                (1, &[("Desecrated: (1—2)% increased Dexterity", 1)]),
                (
                    1,
                    &[(
                        "HazardRearmChance: Fragment Skills deal (10—15)% increased Damage",
                        1,
                    )],
                ),
            ],
        ),
        // Fluxes, runes of Aldur, Serle's Triumph and runes that add mods.
        problem(
            "ring",
            small,
            &[
                (1, &[("ChaosResistance", 68)]),
                (1, &[("FireResistance", 60)]),
            ],
        ),
        problem(
            "crossbow",
            plain,
            &[
                (2, &[("ColdDamage", 54)]),
                (1, &[("IncreasedAttackSpeed", 22)]),
            ],
        ),
        problem(
            "crossbow",
            plain,
            &[(1, &[("FireDamage", 54)]), (1, &[(magnitude, 65)])],
        ),
        problem(
            "gloves_dex",
            plain,
            &[(1, &[(pierce, 45)]), (1, &[("ColdResistance", 38)])],
        ),
        problem(
            "boots_str",
            plain,
            &[
                (1, &[("Strength", 22)]),
                (
                    3,
                    &[
                        ("FireResistance", 1),
                        ("ColdResistance", 1),
                        ("LightningResistance", 1),
                    ],
                ),
            ],
        ),
        problem(
            "crossbow",
            ALL,
            &[
                (1, &[("PhysicalDamage", 60)]),
                (1, &[("IncreasedAttackSpeed", 30)]),
            ],
        ),
        problem(
            "quiver",
            ALL,
            &[
                (1, &[("DamageWithWeaponTypeSkill", 60)]),
                (
                    1,
                    &[
                        ("CriticalStrikeMultiplier", 45),
                        ("CriticalStrikeChanceIncrease", 44),
                    ],
                ),
            ],
        ),
        problem(
            "boots_str",
            ALL,
            &[
                (1, &[("MovementVelocity", 65)]),
                (
                    2,
                    &[
                        ("FireResistance", 60),
                        ("ColdResistance", 60),
                        ("LightningResistance", 60),
                    ],
                ),
            ],
        ),
        chained,
        // A special mod that shares its family with a normal one.
        problem(
            "crossbow",
            ALL,
            &[
                (1, &[(flames, 1)]),
                (1, &[("CriticalStrikeMultiplier", 45), (close, 1)]),
            ],
        ),
        problem(
            "crossbow",
            rune,
            &[(1, &[(flames, 1)]), (1, &[(onslaught, 1)])],
        ),
        problem(
            "boots_str",
            ALL,
            &[
                (
                    1,
                    &[(
                        "Essence of Horror: 60% increased effect of Socketed Augment Items",
                        1,
                    )],
                ),
                (
                    1,
                    &[("Desecrated: +(13—17)% to Fire and Chaos Resistances", 1)],
                ),
                (1, &[("IncreasedLife", 38)]),
            ],
        ),
        // A bloodforged mod or a normal one. An unwanted one shares its family with a normal mod.
        problem(
            "amulet",
            Methods {
                catalysts: false,
                ..ALL
            },
            &[
                (1, &[("IncreasedLife", 33)]),
                (
                    1,
                    &[
                        ("Bloodforged: Grants Skill: Spellslinger", 1),
                        ("IncreaseSocketedGemLevel", 41),
                    ],
                ),
            ],
        ),
        // Catalysts, and special mods that share a family with two normal ones.
        problem(
            "amulet",
            ALL,
            &[(1, &[("IncreasedLife", 33)]), (1, &[("Strength", 22)])],
        ),
        // Room for 5 prefixes and 1 suffix, and for 2 and 2. Both are always Rare.
        Problem {
            base: Some("Penumbra Ring".into()),
            ..problem(
                "ring",
                ALL,
                &[(1, &[("IncreasedLife", 38)]), (1, &[("IncreasedMana", 60)])],
            )
        },
        Problem {
            base: Some("Absent Amulet".into()),
            ..problem("amulet", ALL, &[(1, &[("IncreasedLife", 33)])])
        },
    ]
}

/// Many alternatives, so that similar mods are only counted.
fn many_alternatives() -> Problem {
    let suffixes = [
        ("CriticalStrikeMultiplier", 59),
        ("IncreasedCastSpeed", 45),
        ("ChaosResistance", 44),
        ("AllResistances", 54),
        ("Intelligence", 55),
        ("LifeRegeneration", 58),
    ];
    let prefixes = [
        ("BaseSpirit", 25),
        ("IncreasedEnergyShield", 60),
        ("SpellDamage", 46),
        ("IncreasedMana", 60),
        ("IncreasedLife", 54),
    ];
    let methods = Methods {
        essences: true,
        desecration: true,
        fracturing: true,
        ..Methods::default()
    };
    problem("amulet", methods, &[(3, &suffixes), (2, &prefixes)])
}

/// A bench whose model tells all mods apart, so that its odds can be compared exactly.
fn exact_bench(p: &Problem) -> Bench {
    let normal = match p.class.as_str() {
        "boots_str" => "MovementVelocity",
        "amulet" | "ring" => "IncreasedLife",
        "ruby" | "emerald" | "sapphire" | "diamond" => "CriticalStrikeMultiplier",
        _ => "IncreasedAttackSpeed",
    };
    let mut b = bench(&problem(
        &p.class,
        Methods {
            essences: true,
            desecration: false,
            forgemarks: false,
            fracturing: false,
            rune: false,
            catalysts: false,
            lock: false,
            fluxes: false,
            aldur: false,
            extra_suffix: false,
        },
        &[(1, &[(normal, 1)])],
    ));
    let tuning = Tuning {
        lump_prefix: false,
        lump_suffix: false,
        all_families: true,
        max_kinds: None,
        split_by_side: false,
        prefix_sets: None,
        skip_expensive: true,
        refine_picks: false,
        only_essences: None,
    };
    b.model = Arc::new(p.build_model(data(), &tuning).unwrap());
    b.recipes = Arc::new(p.recipes(data()).unwrap());
    b
}

/// Answer the questions at random, weighted by the stated odds.
fn random_result(b: &Bench, it: &Item, action: usize, rng: &mut Rng) -> Item {
    let mut ans = Answers::default();
    let reforge = matches!(b.recipes[action].action.op, Op::Reforge { .. });
    loop {
        match b.step(it, action, &ans) {
            Step::Done(x) => return x,
            // Marks are the player's choice: follow the advice.
            Step::Pick { from, .. } => ans
                .picked
                .push(from[if reforge { 0 } else { rng.below(from.len()) }]),
            Step::Add { options, .. } => {
                let mut u = rng.next();
                let n = options.len();
                let pick = options.iter().position(|o| {
                    u -= o.chance.unwrap_or(1.0 / n as f64);
                    u <= 0.0
                });
                ans.added.push(options[pick.unwrap_or(n - 1)].new);
            }
        }
    }
}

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

#[test]
fn a_target_is_kept_until_it_is_solved() {
    let dir = std::env::temp_dir().join(format!("poe_calc_target_test_{}", std::process::id()));
    let cache = Cache { dir: dir.clone() };
    assert!(cache.targets().is_empty());
    let (a, b) = (&problems()[0], &problems()[1]);
    let path = cache.save_target(a).unwrap();
    // The same target again is no second one.
    assert_eq!(cache.save_target(a).unwrap(), path);
    cache.save_target(b).unwrap();
    assert_eq!(cache.targets().len(), 2);
    // A target is no solution.
    assert!(cache.find(a, data()).is_none());
    cache.remove_target(b);
    let left = cache.targets();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].0, path);
    assert_eq!(left[0].1.normalized(), a.normalized());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_solution_survives_the_cache() {
    let p = &problems()[0];
    let dir = std::env::temp_dir().join(format!("poe_calc_cache_test_{}", std::process::id()));
    let cache = Cache { dir: dir.clone() };
    assert!(cache.find(p, data()).is_none());
    let b = bench(p);
    let path = cache.store(&b.solution, data()).unwrap();
    assert_eq!(cache.find(p, data()).as_ref(), Some(&path));
    let loaded = Solution::load(&path).unwrap();
    // Same advice after a round trip, for items on and off the plan.
    let mut rng = Rng(5);
    let mut it = Item::base();
    for _ in 0..300 {
        let s = b.state(&it);
        assert_eq!(loaded.lookup(&b.model, &s), b.solution.lookup(&b.model, &s));
        let usable: Vec<usize> = (0..b.recipes.len()).filter(|&a| b.usable(&it, a)).collect();
        it = if usable.is_empty() {
            Item::base()
        } else {
            random_result(&b, &it, usable[rng.below(usable.len())], &mut rng)
        };
    }
    let list = cache.list(data());
    assert!(list.len() == 1 && list[0].status == Status::Current);
    // A damaged file is an error, not a crash.
    let bytes = std::fs::read(&path).unwrap();
    for n in [0, 10, 100, bytes.len() / 2, bytes.len() - 1] {
        std::fs::write(&path, &bytes[..n]).unwrap();
        assert!(Solution::load(&path).is_err(), "{n} bytes");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// A solution from before similar mods were only counted still belongs to a model that tells them
/// apart, and stays valid.
#[test]
fn older_solutions_tell_similar_mods_apart() {
    let mut p = many_alternatives();
    p.methods = Methods::default();
    p.lines[0].count = 2;
    p.lines[1].count = 1;
    let class = data().class(&p.class).unwrap();
    let key = p.key(data()).unwrap();
    assert!(key.contains(SIMILAR_RULE));
    let tuning = Tuning {
        max_kinds: None,
        ..p.tuning(class)
    };
    let s = solve_with(data(), &p, &tuning, Arc::new(Control::default())).unwrap();
    let mut old = Solution::new(&s, data(), 0.0).unwrap();
    Arc::get_mut(&mut old.header).unwrap().key = key.replace(SIMILAR_RULE, "");
    let old = Arc::new(old);
    let m = old.model(data()).unwrap();
    for (state, cost) in s.mdp.states.iter().zip(&s.values) {
        assert_eq!(m.project(state.clone()), *state);
        let found = old.lookup(&m, state).unwrap().0;
        assert!((found - cost).abs() <= 1e-6 * cost);
    }
    let dir = std::env::temp_dir().join(format!("poe_calc_similar_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    old.save(&dir.join("old.solution")).unwrap();
    let list = Cache { dir: dir.clone() }.list(data());
    std::fs::remove_dir_all(dir).unwrap();
    assert!(list.len() == 1 && list[0].status == Status::Current);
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

/// New prices may make the solver offer other essences and omens. The old plan must stay usable.
#[test]
fn a_solution_outlives_its_prices() {
    let p = &problems()[0];
    let b = bench(p);
    let dir = std::env::temp_dir().join(format!("poe_calc_price_test_{}", std::process::id()));
    let cache = Cache { dir: dir.clone() };
    cache.store(&b.solution, data()).unwrap();
    let mut prices = data().prices.clone();
    let all: Vec<(String, f64)> = prices.iter().map(|(n, x)| (n.to_string(), x)).collect();
    // Turn the order of all prices around.
    all.iter().for_each(|(n, x)| prices.set(n, 1000.0 / x));
    let new = data().with_prices(prices, "new".into());
    assert!(cache.find(p, &new).is_none());
    let list = cache.list(&new);
    assert!(list.len() == 1 && list[0].status == Status::OtherPrices);
    let header = &list[0].header;
    let names = |d: &GameData| -> Vec<String> {
        let list = header.problem.recipes(d).unwrap();
        list.into_iter().map(|r| r.action.name).collect()
    };
    assert_eq!(names(&header.data(&new)), header.actions);
    std::fs::remove_dir_all(&dir).unwrap();
}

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
