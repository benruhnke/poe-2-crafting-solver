//! Craft along: concrete items against the modeler, and whole crafts that follow the advice.

mod results;
mod saved;
mod starts;
mod whole_crafts;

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
        open: [0; 2],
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
                        ("IncreaseSocketedGemLevel: to Level of all Spell Skills", 41),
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
        // Slots that must stay open.
        Problem {
            open: [1, 2],
            ..problem(
                "boots_str",
                ALL,
                &[
                    (1, &[("IncreasedLife", 38)]),
                    (1, &[("FireResistance", 60)]),
                ],
            )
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
