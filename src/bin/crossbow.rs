//! Sample calculation: physical crossbow with three physical damage prefixes + attack speed.
//!
//! Run from the `poe_calc` folder:  cargo run --release --bin crossbow [SCENARIO LETTERS]
//! e.g. `cargo run --release --bin crossbow AB` runs scenarios A and B only (default: all).
//! Results are written up in `research/crossbow_sample.md`.

use poe_calc::data::{ModPool, ModRow, Prices, Side, exclusives_from_rows};
use poe_calc::moddata::{ModData, repo_db};
use poe_calc::model::{
    ABSENT, Action, BAD, GOOD, LevelFilter, Marks, Model, ModelOptions, NO_FRACTURE,
    NORMAL_AFFIXES, Op, Rarity, State, TargetMod,
};
use poe_calc::solve::{Choice, Mdp};
use std::collections::BTreeMap;

const PRICES: &str = include_str!("../../data/prices/prices_poe_ninja_2026-12-21.tsv");

const FLAT: &str = "PhysicalDamage";
const PCT: &str = "LocalPhysicalDamagePercent";
const HYB: &str = "LocalIncreasedPhysicalDamagePercentAndAccuracyRating";
const AS: &str = "IncreasedAttackSpeed";
const BASE: &str = "Base: Crossbow ilvl82 Normal";

const T3: [(&str, u32); 4] = [(FLAT, 60), (PCT, 60), (HYB, 65), (AS, 30)];
const T2: [(&str, u32); 4] = [(FLAT, 65), (PCT, 75), (HYB, 70), (AS, 30)];
/// Level buckets for Whittling: the Mark (level 1) alone, low mods (< 35, below Greater
/// currency), mid (35-59) and high (>= 60, where all good target tiers are). Mods within one
/// bucket count as tied (approximation). Finer cuts ran out of memory.
const LEVEL_CUTS: [u32; 3] = [2, 35, 60];
const LABELS: [&str; 4] = ["flat phys", "% phys", "hybrid", "attack speed"];

struct Scenario {
    id: char,
    name: &'static str,
    /// (group, min modifier level)
    reqs: [(&'static str, u32); 4],
    fracture: bool,
    /// Desecration (bones, omens) and Essence of the Abyss available.
    desecrate: bool,
    /// Approximate lumping of all junk suffixes into one class.
    lump: bool,
    /// Approximate lumping of all junk prefixes into one class as well.
    lump_prefix: bool,
    /// Track modifier levels and offer Omen of Whittling.
    whittle: bool,
    /// Offer Forgemarks (mark + reforge in one step).
    forgemarks: bool,
    /// Offer Astrid's Creativity (rune that allows a second crafted mod).
    rune: bool,
    base_price: Option<f64>,
}

fn rows() -> Result<Vec<ModRow>, String> {
    ModData::open(&repo_db())?.rows("crossbow")
}

fn main() -> Result<(), String> {
    let pool = ModPool::from_rows(&rows()?)?;
    let prices = Prices::from_tsv(PRICES)?;
    let div = prices.get("Divine Orb")?;
    let only: String = std::env::args().skip(1).collect::<String>().to_uppercase();

    let scenarios = [
        Scenario {
            id: 'A',
            name: "T3+ prefixes, no Fracturing",
            reqs: T3,
            fracture: false,
            desecrate: false,
            lump: false,
            lump_prefix: false,
            whittle: false,
            forgemarks: false,
            rune: false,
            base_price: None,
        },
        Scenario {
            id: 'B',
            name: "T3+ prefixes, with Fracturing",
            reqs: T3,
            fracture: true,
            desecrate: false,
            lump: false,
            lump_prefix: false,
            whittle: false,
            forgemarks: false,
            rune: false,
            base_price: None,
        },
        Scenario {
            id: 'C',
            name: "T2+ prefixes, no Fracturing",
            reqs: T2,
            fracture: false,
            desecrate: false,
            lump: false,
            lump_prefix: false,
            whittle: false,
            forgemarks: false,
            rune: false,
            base_price: None,
        },
        Scenario {
            id: 'D',
            name: "T2+ prefixes, with Fracturing",
            reqs: T2,
            fracture: true,
            desecrate: false,
            lump: false,
            lump_prefix: false,
            whittle: false,
            forgemarks: false,
            rune: false,
            base_price: None,
        },
        Scenario {
            id: 'E',
            name: "T3+ prefixes, with Fracturing, base costs 20 Ex",
            reqs: T3,
            fracture: true,
            desecrate: false,
            lump: false,
            lump_prefix: false,
            whittle: false,
            forgemarks: false,
            rune: false,
            base_price: Some(20.0),
        },
        Scenario {
            id: 'F',
            name: "= A, junk suffixes lumped (approximation check)",
            reqs: T3,
            fracture: false,
            desecrate: false,
            lump: true,
            lump_prefix: false,
            whittle: false,
            forgemarks: false,
            rune: false,
            base_price: None,
        },
        Scenario {
            id: 'G',
            name: "= D, junk suffixes lumped (approximation check)",
            reqs: T2,
            fracture: true,
            desecrate: false,
            lump: true,
            lump_prefix: false,
            whittle: false,
            forgemarks: false,
            rune: false,
            base_price: None,
        },
        Scenario {
            id: 'H',
            name: "T3+ prefixes, Fracturing + desecration + Essence of the Abyss (lumped)",
            reqs: T3,
            fracture: true,
            desecrate: true,
            lump: true,
            lump_prefix: false,
            whittle: false,
            forgemarks: false,
            rune: false,
            base_price: None,
        },
        Scenario {
            id: 'I',
            name: "T2+ prefixes, Fracturing + desecration + Essence of the Abyss (lumped)",
            reqs: T2,
            fracture: true,
            desecrate: true,
            lump: true,
            lump_prefix: false,
            whittle: false,
            forgemarks: false,
            rune: false,
            base_price: None,
        },
        Scenario {
            id: 'K',
            name: "= H + Omen of Whittling (levels tracked)",
            reqs: T3,
            fracture: true,
            desecrate: true,
            lump: true,
            lump_prefix: true,
            whittle: true,
            forgemarks: false,
            rune: false,
            base_price: None,
        },
        Scenario {
            id: 'L',
            name: "= I + Omen of Whittling (levels tracked)",
            reqs: T2,
            fracture: true,
            desecrate: true,
            lump: true,
            lump_prefix: true,
            whittle: true,
            forgemarks: false,
            rune: false,
            base_price: None,
        },
        Scenario {
            id: 'M',
            name: "= J + Omen of Whittling (levels tracked)",
            reqs: T2,
            fracture: false,
            desecrate: true,
            lump: true,
            lump_prefix: true,
            whittle: true,
            forgemarks: false,
            rune: false,
            base_price: None,
        },
        Scenario {
            id: 'N',
            name: "= H with junk prefixes lumped too (approximation check for K)",
            reqs: T3,
            fracture: true,
            desecrate: true,
            lump: true,
            lump_prefix: true,
            whittle: false,
            forgemarks: false,
            rune: false,
            base_price: None,
        },
        Scenario {
            id: 'O',
            name: "= I with junk prefixes lumped too (approximation check for L)",
            reqs: T2,
            fracture: true,
            desecrate: true,
            lump: true,
            lump_prefix: true,
            whittle: false,
            forgemarks: false,
            rune: false,
            base_price: None,
        },
        Scenario {
            id: 'J',
            name: "T2+ prefixes, desecration + Essence of the Abyss, no Fracturing (lumped)",
            reqs: T2,
            fracture: false,
            desecrate: true,
            lump: true,
            lump_prefix: false,
            whittle: false,
            forgemarks: false,
            rune: false,
            base_price: None,
        },
        Scenario {
            id: 'P',
            name: "= N + Forgemarks",
            reqs: T3,
            fracture: true,
            desecrate: true,
            lump: true,
            lump_prefix: true,
            whittle: false,
            forgemarks: true,
            rune: false,
            base_price: None,
        },
        Scenario {
            id: 'Q',
            name: "= O + Forgemarks",
            reqs: T2,
            fracture: true,
            desecrate: true,
            lump: true,
            lump_prefix: true,
            whittle: false,
            forgemarks: true,
            rune: false,
            base_price: None,
        },
        Scenario {
            id: 'R',
            name: "= H + Forgemarks",
            reqs: T3,
            fracture: true,
            desecrate: true,
            lump: true,
            lump_prefix: false,
            whittle: false,
            forgemarks: true,
            rune: false,
            base_price: None,
        },
        Scenario {
            id: 'S',
            name: "= I + Forgemarks",
            reqs: T2,
            fracture: true,
            desecrate: true,
            lump: true,
            lump_prefix: false,
            whittle: false,
            forgemarks: true,
            rune: false,
            base_price: None,
        },
        Scenario {
            id: 'T',
            name: "= H + rune for a second crafted mod",
            reqs: T3,
            fracture: true,
            desecrate: true,
            lump: true,
            lump_prefix: false,
            whittle: false,
            forgemarks: false,
            rune: true,
            base_price: None,
        },
        Scenario {
            id: 'U',
            name: "= J + rune for a second crafted mod",
            reqs: T2,
            fracture: false,
            desecrate: true,
            lump: true,
            lump_prefix: false,
            whittle: false,
            forgemarks: false,
            rune: true,
            base_price: None,
        },
        Scenario {
            id: 'V',
            name: "= P + rune for a second crafted mod",
            reqs: T3,
            fracture: true,
            desecrate: true,
            lump: true,
            lump_prefix: true,
            whittle: false,
            forgemarks: true,
            rune: true,
            base_price: None,
        },
        Scenario {
            id: 'W',
            name: "= Q + rune for a second crafted mod",
            reqs: T2,
            fracture: true,
            desecrate: true,
            lump: true,
            lump_prefix: true,
            whittle: false,
            forgemarks: true,
            rune: true,
            base_price: None,
        },
    ];

    for sc in scenarios
        .iter()
        .filter(|s| only.is_empty() || only.contains(s.id))
    {
        let mut prices = prices.clone();
        if let Some(b) = sc.base_price {
            prices.set(BASE, b);
        }
        let targets = sc
            .reqs
            .iter()
            .zip(LABELS)
            .map(|((g, lvl), label)| {
                Ok(TargetMod {
                    group: pool.group_index(g)?,
                    min_level: *lvl,
                    label: label.to_string(),
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        // PoE2DB desecration-only mods for crossbows, per Lich [Amanamu, Ulaman, Kurgal] (none targeted).
        let options = ModelOptions {
            lump_suffix_junk: sc.lump,
            lump_prefix_junk: sc.lump_prefix,
            exclusive_prefix: [3, 2, 2],
            exclusive_suffix: [2, 3, 3],
            exclusive_weight: 1000.0,
            level_cuts: if sc.whittle {
                LEVEL_CUTS.to_vec()
            } else {
                vec![]
            },
            catalysts: vec![],
            split_by_side: false,
            prefix_sets: None,
            max_quality: 20,
            max_affixes: NORMAL_AFFIXES,
            jewel: false,
        };
        let mut model = Model::new(pool.clone(), 82, targets, options);
        if sc.desecrate {
            model = model.with_exclusive_families(&exclusives_from_rows(&rows()?)?)?;
        }
        let actions = build_actions(
            &model,
            &prices,
            sc.fracture,
            sc.desecrate,
            sc.whittle,
            sc.forgemarks,
            sc.rune,
        )?;
        let t0 = std::time::Instant::now();
        let mdp = Mdp::build(&model, &actions);
        eprintln!(
            "scenario {}: built {} states in {:.0?}",
            sc.id,
            mdp.states.len(),
            t0.elapsed()
        );
        println!("\n## {}. {}\n", sc.id, sc.name);
        println!(
            "Targets (min mod level): flat phys {}, % phys {}, hybrid {}, attack speed {}. Base price {} Ex. States: {}, transitions: {}.\n",
            sc.reqs[0].1,
            sc.reqs[1].1,
            sc.reqs[2].1,
            sc.reqs[3].1,
            prices.get(BASE)?,
            mdp.states.len(),
            mdp.n_transitions()
        );

        let prefixes = |s: &State| model.count(s, Side::Prefix);
        let as_status = |s: &State| s.tgt[3];
        let bad_prefix_target = |s: &State| (0..3).any(|i| s.tgt[i] == BAD);

        // Guide: transmute -> essence of haste -> sinistral exalts, restart on a miss.
        let guide = mdp.policy_from_rule(|s| {
            if model.is_dead(s) {
                return "Restart";
            }
            match s.rarity {
                Rarity::Normal => "Transmute",
                Rarity::Magic => {
                    if as_status(s) == ABSENT {
                        "Greater Essence of Haste"
                    } else {
                        "Regal"
                    }
                }
                Rarity::Rare => {
                    if as_status(s) == GOOD && prefixes(s) < 3 && !bad_prefix_target(s) {
                        "Exalt + Sinistral Exaltation"
                    } else {
                        "Restart"
                    }
                }
            }
        })?;
        // Proper starting policy for policy iteration: short cycles (exalt until full, then
        // restart), so the first evaluation is fast.
        let init = mdp.policy_from_rule(|s| {
            if model.is_dead(s) {
                return "Restart";
            }
            match s.rarity {
                Rarity::Normal => "Transmute",
                Rarity::Magic => "Regal",
                Rarity::Rare => {
                    if model.total_mods(s) < 6 {
                        "Exalt"
                    } else {
                        "Restart"
                    }
                }
            }
        })?;
        let (opt, v_opt, iters) = mdp.optimize(init)?;

        println!(
            "| Strategy | E[cost] Ex | E[cost] Div | sim runs | sim mean Ex | median | p90 | p99 |"
        );
        println!("|---|---|---|---|---|---|---|---|");
        // The guide policy succeeds so rarely that its evaluation is numerically fragile on the
        // larger approximate models; it is skipped there (its cost is known from A-J).
        let rows: Vec<(&str, &Vec<usize>)> = if sc.lump_prefix {
            vec![("Optimal", &opt)]
        } else {
            vec![
                ("Guide: essence + sinistral exalts, restart on miss", &guide),
                ("Optimal", &opt),
            ]
        };
        for (name, pol) in rows {
            let mask = mdp.reachable(pol);
            let v = mdp.evaluate(pol, &mask)?;
            let sim = mdp.simulate(pol, 20_000, 200_000_000, 12345);
            println!(
                "| {} | {:.0} | {:.1} | {} | {:.0} | {:.0} | {:.0} | {:.0} |",
                name,
                v[mdp.start],
                v[mdp.start] / div,
                sim.runs,
                sim.mean,
                sim.median,
                sim.p90,
                sim.p99
            );
        }
        println!("\nPolicy iteration: {iters} iterations.");

        let sim = mdp.simulate(&opt, 20_000, 200_000_000, 777);
        println!("\nOptimal policy, average uses per finished item (cost share):\n");
        let mut uses: Vec<(usize, f64)> = sim
            .action_uses
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, u)| *u > 0.0)
            .collect();
        uses.sort_by(|a, b| {
            (b.1 * actions[b.0].cost)
                .partial_cmp(&(a.1 * actions[a.0].cost))
                .unwrap()
        });
        for (ai, u) in uses {
            let share = 100.0 * u * actions[ai].cost / sim.mean;
            if share >= 0.5 {
                println!(
                    "- {}: {:.2} uses, {:.0} Ex ({:.0}%)",
                    actions[ai].name,
                    u,
                    u * actions[ai].cost,
                    share
                );
            }
        }

        println!(
            "\nWhere the optimal policy spends its money (top states by expected spend, simulated):\n"
        );
        println!("| Item state | visits per finished item | action | spend Ex |");
        println!("|---|---|---|---|");
        // Aggregate over states that look the same in the report (junk classes are summed up).
        let mut spend: BTreeMap<(String, String), (f64, f64)> = BTreeMap::new();
        for si in 0..mdp.states.len() {
            if sim.visits[si] > 0.0 && !mdp.terminal[si] {
                let key = (
                    model.describe(&mdp.states[si]),
                    mdp.action_name(&opt, si).to_string(),
                );
                let e = spend.entry(key).or_insert((0.0, 0.0));
                e.0 += sim.visits[si];
                e.1 += sim.visits[si] * mdp.choices[si][opt[si]].cost;
            }
        }
        let mut spend: Vec<_> = spend.into_iter().collect();
        spend.sort_by(|a, b| (b.1).1.partial_cmp(&(a.1).1).unwrap());
        for ((desc, action), (visits, sp)) in spend.into_iter().take(12) {
            println!("| {desc} | {visits:.2} | {action} | {sp:.0} |");
        }

        // Miss categories: expected number of items discarded per finished item, by category.
        // One exact evaluation per category: too slow on the level-tracked models.
        if !sc.whittle {
            let mut cats: BTreeMap<String, Vec<usize>> = BTreeMap::new();
            for (si, s) in mdp.states.iter().enumerate() {
                if !mdp.terminal[si] && s.rarity != Rarity::Normal {
                    cats.entry(model.miss_category(s)).or_default().push(si);
                }
            }
            let restart = actions.iter().position(|a| a.name == "Restart").unwrap();
            let mask = mdp.reachable(&opt);
            println!(
                "\nDiscarded items per finished item, by miss category (optimal policy, exact):\n"
            );
            println!("| Miss category | expected count |");
            println!("|---|---|");
            let mut rows = Vec::new();
            for (cat, members) in &cats {
                let mut is_member = vec![false; mdp.states.len()];
                for &m in members {
                    is_member[m] = true;
                }
                let ind = |si: usize, c: &Choice| {
                    if c.action == restart && is_member[si] {
                        1.0
                    } else {
                        0.0
                    }
                };
                let v = mdp.evaluate_with(&opt, &mask, &ind)?;
                if v[mdp.start] >= 0.005 {
                    rows.push((cat.clone(), v[mdp.start]));
                }
            }
            rows.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
            for (cat, n) in rows {
                println!("| {cat} | {n:.2} |");
            }
        }
        println!("\nExpected remaining cost under optimal play, and the optimal next action:\n");
        println!("| Item state | V (Ex) | Worth vs. fresh base (Ex) | Next action |");
        println!("|---|---|---|---|");
        // frac codes: 0 = none, 1 + i = target i fractured (0 flat, 1 %, 2 hybrid, 3 attack speed).
        let probes: Vec<(Rarity, [u8; 4], u8)> = vec![
            (Rarity::Magic, [ABSENT, GOOD, ABSENT, ABSENT], NO_FRACTURE),
            (Rarity::Rare, [ABSENT, GOOD, ABSENT, GOOD], NO_FRACTURE),
            (Rarity::Rare, [ABSENT, GOOD, ABSENT, GOOD], 2),
            (Rarity::Rare, [GOOD, GOOD, ABSENT, GOOD], NO_FRACTURE),
            (Rarity::Rare, [GOOD, GOOD, ABSENT, GOOD], 2),
            (Rarity::Rare, [GOOD, ABSENT, GOOD, GOOD], 1),
            (Rarity::Rare, [ABSENT, GOOD, GOOD, GOOD], 2),
            (Rarity::Rare, [ABSENT, GOOD, GOOD, GOOD], 3),
        ];
        for (r, tg, frac) in probes {
            let mut st = model.start();
            st.rarity = r;
            st.tgt = tg.to_vec().into();
            st.frac = frac;
            if let Some(&si) = mdp.index.get(&st) {
                println!(
                    "| {} | {:.0} | {:.0} | {} |",
                    model.describe(&st),
                    v_opt[si],
                    v_opt[mdp.start] - v_opt[si],
                    mdp.action_name(&opt, si)
                );
            }
        }
    }
    Ok(())
}

fn build_actions(
    model: &Model,
    prices: &Prices,
    fracture: bool,
    desecrate: bool,
    whittle: bool,
    forgemarks: bool,
    rune: bool,
) -> Result<Vec<Action>, String> {
    let p = |n: &str| prices.get(n);
    let f = |lvl: u32| LevelFilter::min(lvl, false);
    let none = LevelFilter::NONE;
    let as_group = model.pool.group_index(AS)?;
    let mut a = vec![
        Action {
            name: "Transmute".into(),
            op: Op::Transmute(none),
            cost: p("Orb of Transmutation")?,
        },
        Action {
            name: "Greater Transmute".into(),
            op: Op::Transmute(f(44)),
            cost: p("Greater Orb of Transmutation")?,
        },
        Action {
            name: "Perfect Transmute".into(),
            op: Op::Transmute(f(70)),
            cost: p("Perfect Orb of Transmutation")?,
        },
        Action {
            name: "Augment".into(),
            op: Op::Augment(none),
            cost: p("Orb of Augmentation")?,
        },
        Action {
            name: "Greater Augment".into(),
            op: Op::Augment(f(44)),
            cost: p("Greater Orb of Augmentation")?,
        },
        Action {
            name: "Perfect Augment".into(),
            op: Op::Augment(f(70)),
            cost: p("Perfect Orb of Augmentation")?,
        },
        Action {
            name: "Regal".into(),
            op: Op::Regal(none),
            cost: p("Regal Orb")?,
        },
        Action {
            name: "Greater Regal".into(),
            op: Op::Regal(f(35)),
            cost: p("Greater Regal Orb")?,
        },
        Action {
            name: "Perfect Regal".into(),
            op: Op::Regal(f(50)),
            cost: p("Perfect Regal Orb")?,
        },
        Action {
            name: "Alchemy".into(),
            op: Op::Alchemy,
            cost: p("Orb of Alchemy")?,
        },
        // Greater Essence of Haste on bows/crossbows: (14-16)% attack speed = tier "of Renown", level 30.
        Action {
            name: "Greater Essence of Haste".into(),
            op: Op::Essence {
                group: as_group,
                level: 30,
            },
            cost: p("Greater Essence of Haste")?,
        },
        Action {
            name: "Restart".into(),
            op: Op::Restart,
            cost: p(BASE)?,
        },
    ];
    if fracture {
        a.push(Action {
            name: "Fracturing Orb".into(),
            op: Op::Fracture,
            cost: p("Fracturing Orb")?,
        });
    }
    let exalts = [
        ("Exalt", none, "Exalted Orb"),
        ("Greater Exalt", f(35), "Greater Exalted Orb"),
        ("Perfect Exalt", f(50), "Perfect Exalted Orb"),
    ];
    for (name, filt, item) in exalts {
        let c = p(item)?;
        a.push(Action {
            name: name.into(),
            op: Op::Exalt {
                filter: filt,
                side: None,
                count: 1,
            },
            cost: c,
        });
        a.push(Action {
            name: format!("{name} + Sinistral Exaltation"),
            op: Op::Exalt {
                filter: filt,
                side: Some(Side::Prefix),
                count: 1,
            },
            cost: c + p("Omen of Sinistral Exaltation")?,
        });
        a.push(Action {
            name: format!("{name} + Dextral Exaltation"),
            op: Op::Exalt {
                filter: filt,
                side: Some(Side::Suffix),
                count: 1,
            },
            cost: c + p("Omen of Dextral Exaltation")?,
        });
        a.push(Action {
            name: format!("{name} + Greater Exaltation"),
            op: Op::Exalt {
                filter: filt,
                side: None,
                count: 2,
            },
            cost: c + p("Omen of Greater Exaltation")?,
        });
        a.push(Action {
            name: format!("{name} + Greater + Sinistral Exaltation"),
            op: Op::Exalt {
                filter: filt,
                side: Some(Side::Prefix),
                count: 2,
            },
            cost: c + p("Omen of Greater Exaltation")? + p("Omen of Sinistral Exaltation")?,
        });
        a.push(Action {
            name: format!("{name} + Greater + Dextral Exaltation"),
            op: Op::Exalt {
                filter: filt,
                side: Some(Side::Suffix),
                count: 2,
            },
            cost: c + p("Omen of Greater Exaltation")? + p("Omen of Dextral Exaltation")?,
        });
    }
    let annul = p("Orb of Annulment")?;
    a.push(Action {
        name: "Annul".into(),
        op: Op::Annul {
            side: None,
            desecrated_only: false,
        },
        cost: annul,
    });
    a.push(Action {
        name: "Annul + Sinistral Annulment".into(),
        op: Op::Annul {
            side: Some(Side::Prefix),
            desecrated_only: false,
        },
        cost: annul + p("Omen of Sinistral Annulment")?,
    });
    a.push(Action {
        name: "Annul + Dextral Annulment".into(),
        op: Op::Annul {
            side: Some(Side::Suffix),
            desecrated_only: false,
        },
        cost: annul + p("Omen of Dextral Annulment")?,
    });
    if desecrate {
        a.push(Action {
            name: "Annul + Omen of Light".into(),
            op: Op::Annul {
                side: None,
                desecrated_only: true,
            },
            cost: annul + p("Omen of Light")?,
        });
        // Gnawed Jawbone (max ilvl 64) cannot be used on an ilvl 82 item.
        for (bone, min_level) in [("Preserved Jawbone", 0), ("Ancient Jawbone", 40)] {
            let bc = p(bone)?;
            for (omen, side) in [
                ("", None),
                (" + Sinistral Necromancy", Some(Side::Prefix)),
                (" + Dextral Necromancy", Some(Side::Suffix)),
            ] {
                let oc = if side.is_some() {
                    p(&format!("Omen of{}", &omen[2..]))?
                } else {
                    0.0
                };
                for echoes in [false, true] {
                    let ec = if echoes {
                        p("Omen of Abyssal Echoes")?
                    } else {
                        0.0
                    };
                    let en = if echoes { " + Abyssal Echoes" } else { "" };
                    // Lich omens: Liege = Amanamu (0), Sovereign = Ulaman (1), Blackblooded = Kurgal (2).
                    for (lich, lname) in [
                        (None, ""),
                        (Some(0), " + Liege"),
                        (Some(1), " + Sovereign"),
                        (Some(2), " + Blackblooded"),
                    ] {
                        let lc = match lname {
                            "" => 0.0,
                            l => p(&format!("Omen of the{}", &l[2..]))?,
                        };
                        a.push(Action {
                            name: format!("{bone}{omen}{en}{lname}"),
                            op: Op::Desecrate {
                                min_level,
                                side,
                                echoes,
                                lich,
                            },
                            cost: bc + oc + ec + lc,
                        });
                    }
                }
            }
        }
        let ea = p("Essence of the Abyss")?;
        a.push(Action {
            name: "Essence of the Abyss".into(),
            op: Op::EssenceOfAbyss { side: None },
            cost: ea,
        });
        a.push(Action {
            name: "Essence of the Abyss + Sinistral Crystallisation".into(),
            op: Op::EssenceOfAbyss {
                side: Some(Side::Prefix),
            },
            cost: ea + p("Omen of Sinistral Crystallisation")?,
        });
        a.push(Action {
            name: "Essence of the Abyss + Dextral Crystallisation".into(),
            op: Op::EssenceOfAbyss {
                side: Some(Side::Suffix),
            },
            cost: ea + p("Omen of Dextral Crystallisation")?,
        });
    }
    let chaos = [
        ("Chaos", none, "Chaos Orb"),
        ("Greater Chaos", f(35), "Greater Chaos Orb"),
        ("Perfect Chaos", f(50), "Perfect Chaos Orb"),
    ];
    for (name, filt, item) in chaos {
        let c = p(item)?;
        let wh: &[bool] = if whittle { &[false, true] } else { &[false] };
        for &w in wh {
            let (wn, wc) = if w {
                (" + Whittling", p("Omen of Whittling")?)
            } else {
                ("", 0.0)
            };
            a.push(Action {
                name: format!("{name}{wn}"),
                op: Op::Chaos {
                    filter: filt,
                    side: None,
                    whittle: w,
                },
                cost: c + wc,
            });
            a.push(Action {
                name: format!("{name} + Sinistral Erasure{wn}"),
                op: Op::Chaos {
                    filter: filt,
                    side: Some(Side::Prefix),
                    whittle: w,
                },
                cost: c + wc + p("Omen of Sinistral Erasure")?,
            });
            a.push(Action {
                name: format!("{name} + Dextral Erasure{wn}"),
                op: Op::Chaos {
                    filter: filt,
                    side: Some(Side::Suffix),
                    whittle: w,
                },
                cost: c + wc + p("Omen of Dextral Erasure")?,
            });
        }
    }
    if rune {
        a.push(Action {
            name: "Astrid's Creativity".into(),
            op: Op::CraftedRune,
            cost: p("Astrid's Creativity")?,
        });
    }
    if forgemarks {
        // One grade per side; every combination of how many mods to mark on each side.
        let mut sides = vec![(Marks::NONE, 0.0, String::new())];
        for (item, min_level) in [
            // Crimson Iron (max ilvl 64) cannot be used on an ilvl 82 item.
            ("Sanguine Iron", 35),
            ("Sovereign Iron", 50),
        ] {
            for count in 1..=3u8 {
                sides.push((
                    Marks { count, min_level },
                    count as f64 * p(item)?,
                    format!("{count} {item}"),
                ));
            }
        }
        for (prefix, pc, pn) in &sides {
            for (suffix, sc, sn) in &sides {
                let parts: Vec<String> = [(pn, "prefix"), (sn, "suffix")]
                    .iter()
                    .filter(|x| !x.0.is_empty())
                    .map(|x| format!("{} on {}", x.0, x.1))
                    .collect();
                if !parts.is_empty() {
                    a.push(Action {
                        name: format!("Reforge ({})", parts.join(", ")),
                        op: Op::Reforge {
                            prefix: *prefix,
                            suffix: *suffix,
                            bloodmark: vec![],
                        },
                        cost: pc + sc,
                    });
                }
            }
        }
    }
    Ok(a)
}

/// The action table against the currency tables in `03_systems.md` §3: minimum levels, omens, and
/// "an action's cost is the currency plus all omens used".
#[cfg(test)]
mod tests {
    use super::*;

    const P: Option<Side> = Some(Side::Prefix);
    const S: Option<Side> = Some(Side::Suffix);

    /// Every action with its operation (as debug text) and what it consumes, straight from 03_systems.md.
    fn expected(haste: usize) -> Vec<(Op, Vec<&'static str>)> {
        let f = |l| LevelFilter::min(l, false);
        let sided = |side: Option<Side>, l: &'static str, r: &'static str| match side {
            None => vec![],
            Some(Side::Prefix) => vec![l],
            Some(Side::Suffix) => vec![r],
        };
        let mut e: Vec<(Op, Vec<&'static str>)> = vec![
            (Op::Transmute(f(0)), vec!["Orb of Transmutation"]),
            (Op::Transmute(f(44)), vec!["Greater Orb of Transmutation"]),
            (Op::Transmute(f(70)), vec!["Perfect Orb of Transmutation"]),
            (Op::Augment(f(0)), vec!["Orb of Augmentation"]),
            (Op::Augment(f(44)), vec!["Greater Orb of Augmentation"]),
            (Op::Augment(f(70)), vec!["Perfect Orb of Augmentation"]),
            (Op::Regal(f(0)), vec!["Regal Orb"]),
            (Op::Regal(f(35)), vec!["Greater Regal Orb"]),
            (Op::Regal(f(50)), vec!["Perfect Regal Orb"]),
            (Op::Alchemy, vec!["Orb of Alchemy"]),
            (
                Op::Essence {
                    group: haste,
                    level: 30,
                },
                vec!["Greater Essence of Haste"],
            ),
            (Op::Restart, vec![BASE]),
            (Op::Fracture, vec!["Fracturing Orb"]),
            (
                Op::Annul {
                    side: None,
                    desecrated_only: true,
                },
                vec!["Orb of Annulment", "Omen of Light"],
            ),
        ];
        for side in [None, P, S] {
            for (l, orb, chaos) in [
                (0, "Exalted Orb", "Chaos Orb"),
                (35, "Greater Exalted Orb", "Greater Chaos Orb"),
                (50, "Perfect Exalted Orb", "Perfect Chaos Orb"),
            ] {
                let omen = sided(
                    side,
                    "Omen of Sinistral Exaltation",
                    "Omen of Dextral Exaltation",
                );
                e.push((
                    Op::Exalt {
                        filter: f(l),
                        side,
                        count: 1,
                    },
                    [vec![orb], omen.clone()].concat(),
                ));
                e.push((
                    Op::Exalt {
                        filter: f(l),
                        side,
                        count: 2,
                    },
                    [vec![orb, "Omen of Greater Exaltation"], omen].concat(),
                ));
                let omen = sided(side, "Omen of Sinistral Erasure", "Omen of Dextral Erasure");
                e.push((
                    Op::Chaos {
                        filter: f(l),
                        side,
                        whittle: false,
                    },
                    [vec![chaos], omen.clone()].concat(),
                ));
                e.push((
                    Op::Chaos {
                        filter: f(l),
                        side,
                        whittle: true,
                    },
                    [vec![chaos, "Omen of Whittling"], omen].concat(),
                ));
            }
            e.push((
                Op::Annul {
                    side,
                    desecrated_only: false,
                },
                [
                    vec!["Orb of Annulment"],
                    sided(
                        side,
                        "Omen of Sinistral Annulment",
                        "Omen of Dextral Annulment",
                    ),
                ]
                .concat(),
            ));
            e.push((
                Op::EssenceOfAbyss { side },
                [
                    vec!["Essence of the Abyss"],
                    sided(
                        side,
                        "Omen of Sinistral Crystallisation",
                        "Omen of Dextral Crystallisation",
                    ),
                ]
                .concat(),
            ));
            for (min_level, bone) in [(0, "Preserved Jawbone"), (40, "Ancient Jawbone")] {
                for echoes in [false, true] {
                    for (lich, omen) in [
                        (None, None),
                        (Some(0), Some("Omen of the Liege")),
                        (Some(1), Some("Omen of the Sovereign")),
                        (Some(2), Some("Omen of the Blackblooded")),
                    ] {
                        let mut items = [
                            vec![bone],
                            sided(
                                side,
                                "Omen of Sinistral Necromancy",
                                "Omen of Dextral Necromancy",
                            ),
                        ]
                        .concat();
                        items.extend(echoes.then_some("Omen of Abyssal Echoes"));
                        items.extend(omen);
                        e.push((
                            Op::Desecrate {
                                min_level,
                                side,
                                echoes,
                                lich,
                            },
                            items,
                        ));
                    }
                }
            }
        }
        e
    }

    #[test]
    fn action_table_matches_03_systems() {
        let pool = ModPool::from_rows(&rows().unwrap()).unwrap();
        let prices = Prices::from_tsv(PRICES).unwrap();
        let haste = pool.group_index(AS).unwrap();
        let options = ModelOptions {
            lump_suffix_junk: true,
            lump_prefix_junk: true,
            exclusive_prefix: [3, 2, 2],
            exclusive_suffix: [2, 3, 3],
            exclusive_weight: 1000.0,
            level_cuts: LEVEL_CUTS.to_vec(),
            catalysts: vec![],
            split_by_side: false,
            prefix_sets: None,
            max_quality: 20,
            max_affixes: NORMAL_AFFIXES,
            jewel: false,
        };
        let model = Model::new(
            pool,
            82,
            vec![TargetMod {
                group: haste,
                min_level: 30,
                label: "as".into(),
            }],
            options,
        );
        let actions = build_actions(&model, &prices, true, true, true, true, true).unwrap();
        let mut expected = expected(haste);
        expected.push((Op::CraftedRune, vec!["Astrid's Creativity"]));
        let irons = [(35, "Sanguine Iron"), (50, "Sovereign Iron")];
        let marks = |count: usize, l| {
            if count == 0 {
                Marks::NONE
            } else {
                Marks {
                    count: count as u8,
                    min_level: l,
                }
            }
        };
        for (np, ns) in (0..=3)
            .flat_map(|p| (0..=3).map(move |s| (p, s)))
            .filter(|x| *x != (0, 0))
        {
            // Without marks on a side, its grade does not matter.
            for &(lp, ip) in &irons[..if np == 0 { 1 } else { 2 }] {
                for &(ls, is) in &irons[..if ns == 0 { 1 } else { 2 }] {
                    expected.push((
                        Op::Reforge {
                            prefix: marks(np, lp),
                            suffix: marks(ns, ls),
                            bloodmark: vec![],
                        },
                        [vec![ip; np], vec![is; ns]].concat(),
                    ));
                }
            }
        }
        for (op, items) in expected {
            let found: Vec<&Action> = actions
                .iter()
                .filter(|a| format!("{:?}", a.op) == format!("{op:?}"))
                .collect();
            assert_eq!(found.len(), 1, "{op:?}");
            let cost: f64 = items.iter().map(|i| prices.get(i).unwrap()).sum();
            assert!(
                (found[0].cost - cost).abs() < 1e-9,
                "{}: costs {}, expected {cost} for {items:?}",
                found[0].name,
                found[0].cost
            );
        }
    }
}
