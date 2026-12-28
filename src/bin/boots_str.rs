//! Sample calculation: strength (pure armour) boots.
//!
//! Target: movement speed T2+, any 2 of {T1 % armour, T1 flat armour, T1 life},
//! "armour applies to elemental damage" T2+, any 2 of {T1 fire, cold, lightning, chaos resistance}.
//!
//! Run from the `poe_calc` folder:  cargo run --release --bin boots_str [SCENARIO LETTERS]
//! Results are written up in `research/boots_str_sample.md`.

use poe_calc::data::{ModPool, ModRow, Prices, Side, exclusives_from_rows};
use poe_calc::moddata::{ModData, repo_db};
use poe_calc::model::{
    Action, LevelFilter, Marks, Model, ModelOptions, NORMAL_AFFIXES, Op, Rarity, Requirement,
    State, TargetMod,
};
use poe_calc::solve::{Choice, Mdp, Policy};
use std::collections::BTreeMap;

const PRICES: &str = include_str!("../../data/prices/prices_poe_ninja_2026-12-22.tsv");
const BASE: &str = "Base: Strength boots ilvl82 Normal";
const ILVL: u32 = 82;

/// (group, minimum modifier level, label). Order matters for the index constants below.
const TARGETS: [(&str, u32, &str); 9] = [
    ("MovementVelocity", 65, "move speed"),
    ("DefencesPercent", 65, "% armour"),
    ("BaseLocalDefences", 54, "flat armour"),
    ("IncreasedLife", 60, "life"),
    ("ArmourAppliesToElementalDamage", 48, "armour to ele"),
    ("ChaosResistance", 81, "chaos res"),
    ("FireResistance", 82, "ele res"),
    ("ColdResistance", 82, "ele res"),
    ("LightningResistance", 82, "ele res"),
];

struct Scenario {
    id: char,
    name: &'static str,
    fracture: bool,
    /// Forgemarks (mark and reforge in one step).
    forgemarks: bool,
    /// Bones, their omens and Essence of the Abyss.
    desecrate: bool,
    /// Essence of Hysteria (30% movement speed).
    hysteria: bool,
    /// Rule "only 1 crafted modifier" (Hysteria mod and Abyssal Mark exclude each other).
    one_crafted: bool,
    /// Offer Astrid's Creativity (rune that allows a second crafted mod).
    rune: bool,
    /// Pick reveal options by value instead of the fixed rule.
    best_pick: bool,
    /// Treat fire/cold/lightning as one symmetric set (cold's level-50 tier is moved to 49).
    symmetric: bool,
    lump_suffix: bool,
    /// Desecration-only and regular mods of one family exclude each other (strength, ailment
    /// duration). Needs about 3x the states; the effect is under 1%.
    families: bool,
    base_price: Option<f64>,
}

const MAIN: Scenario = Scenario {
    id: 'A',
    name: "Everything",
    fracture: true,
    forgemarks: false,
    desecrate: true,
    hysteria: true,
    one_crafted: true,
    rune: false,
    best_pick: true,
    symmetric: true,
    lump_suffix: true,
    families: false,
    base_price: None,
};

fn rows() -> Result<Vec<ModRow>, String> {
    ModData::open(&repo_db())?.rows("boots_str")
}

fn main() -> Result<(), String> {
    let only: String = std::env::args().skip(1).collect::<String>().to_uppercase();
    let scenarios = [
        MAIN,
        Scenario {
            id: 'B',
            name: "No Fracturing",
            fracture: false,
            ..MAIN
        },
        Scenario {
            id: 'C',
            name: "No desecration, no Essence of the Abyss",
            desecrate: false,
            ..MAIN
        },
        Scenario {
            id: 'D',
            name: "No Essence of Hysteria",
            hysteria: false,
            ..MAIN
        },
        Scenario {
            id: 'E',
            name: "Base costs 20 Ex",
            base_price: Some(20.0),
            ..MAIN
        },
        Scenario {
            id: 'F',
            name: "Without the one-crafted-mod rule",
            one_crafted: false,
            ..MAIN
        },
        Scenario {
            id: 'N',
            name: "With the rune for a second crafted mod",
            rune: true,
            ..MAIN
        },
        Scenario {
            id: 'G',
            name: "Fixed reveal rule (rarest needed target first)",
            best_pick: false,
            ..MAIN
        },
        Scenario {
            id: 'H',
            name: "Check: no Fracturing or desecration, both approximations",
            fracture: false,
            desecrate: false,
            ..MAIN
        },
        Scenario {
            id: 'I',
            name: "Check: = H, each element on its own (exact cold tiers)",
            fracture: false,
            desecrate: false,
            symmetric: false,
            ..MAIN
        },
        Scenario {
            id: 'J',
            name: "Check: = I, junk suffixes not lumped (fully exact)",
            fracture: false,
            desecrate: false,
            symmetric: false,
            lump_suffix: false,
            ..MAIN
        },
        Scenario {
            id: 'M',
            name: "Check: = B with the family rule",
            fracture: false,
            families: true,
            ..MAIN
        },
        Scenario {
            id: 'K',
            name: "Check: = B, each element on its own (exact cold tiers)",
            fracture: false,
            symmetric: false,
            ..MAIN
        },
    ];
    // Forgemarks and a Fracturing Orb exclude each other on one item; leaving the (barely used) Orb
    // out keeps the state space small enough.
    let forge = Scenario {
        id: 'L',
        name: "Forgemarks instead of Fracturing",
        fracture: false,
        forgemarks: true,
        ..MAIN
    };
    let forge_rune = Scenario {
        id: 'O',
        name: "= L with the rune for a second crafted mod",
        rune: true,
        ..forge
    };
    for sc in scenarios
        .iter()
        .chain([&forge, &forge_rune])
        .filter(|s| only.is_empty() || only.contains(s.id))
    {
        run(sc)?;
    }
    Ok(())
}

fn build_model(sc: &Scenario) -> Result<Model, String> {
    let mut pool = ModPool::from_rows(&rows()?)?;
    if sc.symmetric {
        // Only Perfect orbs (level >= 50) can tell cold's level-50 tier from fire's 48 / lightning's 49.
        let cold = pool.group_index("ColdResistance")?;
        for t in pool.groups[cold].tiers.iter_mut().filter(|t| t.level == 50) {
            t.level = 49;
        }
    }
    let targets = TARGETS
        .iter()
        .map(|(g, lvl, label)| {
            Ok(TargetMod {
                group: pool.group_index(g)?,
                min_level: *lvl,
                label: label.to_string(),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    // PoE2DB desecration-only mods for boots, per Lich: no prefixes, 5 suffixes each.
    let options = ModelOptions {
        lump_suffix_junk: sc.lump_suffix,
        lump_prefix_junk: false,
        exclusive_prefix: [0; 3],
        exclusive_suffix: [5; 3],
        exclusive_weight: 1000.0,
        level_cuts: vec![],
        catalysts: vec![],
        split_by_side: false,
        prefix_sets: None,
        max_quality: 20,
        max_affixes: NORMAL_AFFIXES,
        jewel: false,
    };
    let mut model = Model::new(pool, ILVL, targets, options);
    if sc.families {
        model = model.with_exclusive_families(&exclusives_from_rows(&rows()?)?)?;
    }
    let mut model = model.with_requirements(vec![
        Requirement {
            members: vec![0],
            count: 1,
        },
        Requirement {
            members: vec![1, 2, 3],
            count: 2,
        },
        Requirement {
            members: vec![4],
            count: 1,
        },
        Requirement {
            members: vec![5, 6, 7, 8],
            count: 2,
        },
    ])?;
    if sc.symmetric {
        model = model.with_interchangeable(vec![6, 7, 8])?;
    }
    if sc.forgemarks {
        model = model.with_merged_dead_states()?;
    }
    if sc.best_pick {
        model = model.with_explored_picks();
    }
    Ok(if sc.one_crafted {
        model
    } else {
        model.without_crafted_limit()
    })
}

fn run(sc: &Scenario) -> Result<(), String> {
    let mut prices = Prices::from_tsv(PRICES)?;
    if let Some(b) = sc.base_price {
        prices.set(BASE, b);
    }
    let div = prices.get("Divine Orb")?;
    let mut model = build_model(sc)?;
    let actions = build_actions(&model, &prices, sc)?;

    // Solve; then let reveals pick the option with the lowest remaining cost and solve again,
    // until the cost stops changing (policy iteration over the picks).
    let t0 = std::time::Instant::now();
    let mut mdp = Mdp::build(&model, &actions);
    eprintln!(
        "scenario {}: {} states, {} transitions, {:.0?}",
        sc.id,
        mdp.states.len(),
        mdp.n_transitions(),
        t0.elapsed()
    );
    let (mut opt, mut v, _) = mdp.optimize(initial_policy(&model, &mdp)?)?;
    let mut history = vec![v[mdp.start]];
    while sc.best_pick && sc.desecrate {
        if history.len() > 8 {
            return Err("reveal picks did not settle".into());
        }
        let names: std::collections::HashMap<State, usize> = mdp
            .states
            .iter()
            .cloned()
            .zip((0..mdp.states.len()).map(|s| {
                if mdp.terminal[s] {
                    0
                } else {
                    mdp.choices[s][opt[s]].action
                }
            }))
            .collect();
        model.set_pick_values(mdp.states.iter().cloned().zip(v.iter().copied()).collect());
        mdp = Mdp::build(&model, &actions);
        // Warm start from the previous policy.
        let fallback = initial_policy(&model, &mdp)?;
        let init: Policy = (0..mdp.states.len())
            .map(|s| {
                names
                    .get(&mdp.states[s])
                    .and_then(|a| mdp.choices[s].iter().position(|c| c.action == *a))
                    .unwrap_or(fallback[s])
            })
            .collect();
        (opt, v, _) = mdp.optimize(init)?;
        history.push(v[mdp.start]);
        let n = history.len();
        if (history[n - 2] - history[n - 1]).abs() < 1e-6 * history[n - 1] {
            break;
        }
    }
    eprintln!("scenario {}: solved in {:.0?}", sc.id, t0.elapsed());

    let sim = mdp.simulate(&opt, 20_000, 200_000_000, 777);
    println!("\n## {}. {}\n", sc.id, sc.name);
    println!(
        "Base price {} Ex. States: {}, transitions: {}. V(start) per reveal-pick round: {:.1?}\n",
        prices.get(BASE)?,
        mdp.states.len(),
        mdp.n_transitions(),
        history
    );
    println!("| E[cost] Ex | E[cost] Div | sim runs | sim mean Ex | p10 | median | p90 | p99 |");
    println!("|---|---|---|---|---|---|---|---|");
    println!(
        "| {:.0} | {:.1} | {} | {:.0} | {:.0} | {:.0} | {:.0} | {:.0} |",
        v[mdp.start],
        v[mdp.start] / div,
        sim.runs,
        sim.mean,
        sim.p10,
        sim.median,
        sim.p90,
        sim.p99
    );

    println!("\nAverage uses per finished item (cost share >= 0.5%):\n");
    let mut uses: Vec<(usize, f64)> = sim
        .action_uses
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, u)| *u > 0.0)
        .collect();
    uses.sort_by(|a, b| (b.1 * actions[b.0].cost).total_cmp(&(a.1 * actions[a.0].cost)));
    for (ai, u) in uses {
        let spend = u * actions[ai].cost;
        if spend >= 0.005 * sim.mean {
            println!(
                "- {}: {:.2} uses, {:.0} Ex ({:.0}%)",
                actions[ai].name,
                u,
                spend,
                100.0 * spend / sim.mean
            );
        }
    }

    println!("\nTop states by expected spend (simulated):\n");
    println!("| Item state | visits per finished item | action | spend Ex | remaining cost Ex |");
    println!("|---|---|---|---|---|");
    let mut spend: BTreeMap<(String, &str), (f64, f64, f64)> = BTreeMap::new();
    for s in (0..mdp.states.len()).filter(|&s| sim.visits[s] > 0.0 && !mdp.terminal[s]) {
        let e = spend
            .entry((model.describe(&mdp.states[s]), mdp.action_name(&opt, s)))
            .or_default();
        e.0 += sim.visits[s];
        e.1 += sim.visits[s] * mdp.choices[s][opt[s]].cost;
        e.2 += sim.visits[s] * v[s];
    }
    let mut spend: Vec<_> = spend.into_iter().collect();
    spend.sort_by(|a, b| (b.1).1.total_cmp(&(a.1).1));
    for ((desc, action), (visits, sp, val)) in spend.into_iter().take(25) {
        println!(
            "| {desc} | {visits:.2} | {action} | {sp:.0} | {:.0} |",
            val / visits
        );
    }

    // Expected discards per finished item, by category (exact). Rare categories only from the
    // simulation, to avoid one linear solve for each of them.
    let restart = actions
        .iter()
        .position(|a| matches!(a.op, Op::Restart))
        .unwrap();
    let mut cats: BTreeMap<String, (Vec<bool>, f64)> = BTreeMap::new();
    for s in (0..mdp.states.len())
        .filter(|&s| !mdp.terminal[s] && mdp.choices[s][opt[s]].action == restart)
    {
        let e = cats
            .entry(model.miss_category(&mdp.states[s]))
            .or_insert_with(|| (vec![false; mdp.states.len()], 0.0));
        e.0[s] = true;
        e.1 += sim.visits[s];
    }
    let total: f64 = cats.values().map(|c| c.1).sum();
    let mut cats: Vec<_> = cats.into_iter().filter(|c| (c.1).1 > 0.0).collect();
    cats.sort_by(|a, b| (b.1).1.total_cmp(&(a.1).1));
    println!("\nItems discarded per finished item: {total:.1} (simulated). Largest categories:\n");
    println!("| Category | discards |");
    println!("|---|---|");
    let mask = mdp.reachable(&opt);
    for (name, (member, _)) in cats.into_iter().take(8) {
        let n = mdp.evaluate_with(&opt, &mask, &|s, c: &Choice| {
            f64::from(u8::from(c.action == restart && member[s]))
        })?;
        println!("| {name} | {:.2} |", n[mdp.start]);
    }
    Ok(())
}

/// A proper policy to start policy iteration from: exalt until full, then restart.
fn initial_policy(model: &Model, mdp: &Mdp) -> Result<Policy, String> {
    mdp.policy_from_rule(|s| {
        if model.is_dead(s) {
            return "Restart";
        }
        match s.rarity {
            Rarity::Normal => "Transmute",
            Rarity::Magic => "Regal",
            Rarity::Rare if model.total_mods(s) < 6 => "Exalt",
            Rarity::Rare => "Restart",
        }
    })
}

fn build_actions(model: &Model, prices: &Prices, sc: &Scenario) -> Result<Vec<Action>, String> {
    let p = |n: &str| prices.get(n);
    let f = |lvl| LevelFilter::min(lvl, false);
    let mut a: Vec<Action> = Vec::new();
    let mut add = |name: String, op: Op, cost: f64| a.push(Action { name, op, cost });
    let sides = [None, Some(Side::Prefix), Some(Side::Suffix)];
    // "" / " + Sinistral X" / " + Dextral X" and the price of that omen.
    let omen = |side: Option<Side>, kind: &str| -> Result<(String, f64), String> {
        Ok(match side {
            None => (String::new(), 0.0),
            Some(s) => {
                let n = format!(
                    "{} {kind}",
                    if s == Side::Prefix {
                        "Sinistral"
                    } else {
                        "Dextral"
                    }
                );
                let c = p(&format!("Omen of {n}"))?;
                (format!(" + {n}"), c)
            }
        })
    };

    for (pre, t_lvl, r_lvl) in [("", 0, 0), ("Greater ", 44, 35), ("Perfect ", 70, 50)] {
        add(
            format!("{pre}Transmute"),
            Op::Transmute(f(t_lvl)),
            p(&format!("{pre}Orb of Transmutation"))?,
        );
        add(
            format!("{pre}Augment"),
            Op::Augment(f(t_lvl)),
            p(&format!("{pre}Orb of Augmentation"))?,
        );
        add(
            format!("{pre}Regal"),
            Op::Regal(f(r_lvl)),
            p(&format!("{pre}Regal Orb"))?,
        );
        let ex = p(&format!("{pre}Exalted Orb"))?;
        let ch = p(&format!("{pre}Chaos Orb"))?;
        for side in sides {
            let (n, c) = omen(side, "Exaltation")?;
            add(
                format!("{pre}Exalt{n}"),
                Op::Exalt {
                    filter: f(r_lvl),
                    side,
                    count: 1,
                },
                ex + c,
            );
            add(
                format!("{pre}Exalt + Greater Exaltation{n}"),
                Op::Exalt {
                    filter: f(r_lvl),
                    side,
                    count: 2,
                },
                ex + p("Omen of Greater Exaltation")? + c,
            );
            let (n, c) = omen(side, "Erasure")?;
            add(
                format!("{pre}Chaos{n}"),
                Op::Chaos {
                    filter: f(r_lvl),
                    side,
                    whittle: false,
                },
                ch + c,
            );
        }
    }
    add("Alchemy".into(), Op::Alchemy, p("Orb of Alchemy")?);
    add("Restart".into(), Op::Restart, p(BASE)?);
    for side in sides {
        let (n, c) = omen(side, "Annulment")?;
        add(
            format!("Annul{n}"),
            Op::Annul {
                side,
                desecrated_only: false,
            },
            p("Orb of Annulment")? + c,
        );
    }
    if sc.fracture {
        add("Fracturing Orb".into(), Op::Fracture, p("Fracturing Orb")?);
    }
    if sc.rune {
        add(
            "Astrid's Creativity".into(),
            Op::CraftedRune,
            p("Astrid's Creativity")?,
        );
    }
    if sc.forgemarks {
        // Up to 3 marks in total, one grade per side. Every new mod must hit a target, so more
        // marks than that almost always ruin the item.
        let mut options = vec![(Marks::NONE, String::new(), 0.0)];
        for (item, min_level) in [
            // Scarlet Hide (max ilvl 64) cannot be used on an ilvl 82 item.
            ("Incurable Hide", 35),
            ("Undying Hide", 50),
        ] {
            for count in 1..=3u8 {
                options.push((
                    Marks { count, min_level },
                    format!("{count} {item}"),
                    f64::from(count) * p(item)?,
                ));
            }
        }
        for (prefix, pn, pc) in &options {
            for (suffix, sn, sc) in &options {
                let parts: Vec<String> = [(pn, "prefix"), (sn, "suffix")]
                    .iter()
                    .filter(|x| !x.0.is_empty())
                    .map(|x| format!("{} on {}", x.0, x.1))
                    .collect();
                if (1..=3).contains(&(prefix.count + suffix.count)) {
                    add(
                        format!("Reforge ({})", parts.join(", ")),
                        Op::Reforge {
                            prefix: *prefix,
                            suffix: *suffix,
                            bloodmark: vec![],
                        },
                        pc + sc,
                    );
                }
            }
        }
    }
    if sc.hysteria {
        let group = model.targets[0].group;
        for side in sides {
            let (n, c) = omen(side, "Crystallisation")?;
            add(
                format!("Essence of Hysteria{n}"),
                Op::PerfectEssence {
                    group,
                    or: None,
                    level: 65,
                    side,
                },
                p("Essence of Hysteria")? + c,
            );
        }
    }
    if sc.desecrate {
        add(
            "Annul + Omen of Light".into(),
            Op::Annul {
                side: None,
                desecrated_only: true,
            },
            p("Orb of Annulment")? + p("Omen of Light")?,
        );
        for side in sides {
            let (n, c) = omen(side, "Crystallisation")?;
            add(
                format!("Essence of the Abyss{n}"),
                Op::EssenceOfAbyss { side },
                p("Essence of the Abyss")? + c,
            );
            let (n, c) = omen(side, "Necromancy")?;
            for (bone, min_level) in [("Preserved Rib", 0), ("Ancient Rib", 40)] {
                for echoes in [false, true] {
                    // Every Lich has 5 boot suffixes and no prefixes, so the three Lich omens are
                    // equivalent and only the cheapest (Sovereign = Ulaman) is offered.
                    for lich in [None, Some(1)] {
                        let mut name = format!("{bone}{n}");
                        let mut cost = p(bone)? + c;
                        if echoes {
                            name += " + Abyssal Echoes";
                            cost += p("Omen of Abyssal Echoes")?;
                        }
                        if lich.is_some() {
                            name += " + Sovereign";
                            cost += p("Omen of the Sovereign")?;
                        }
                        add(
                            name,
                            Op::Desecrate {
                                min_level,
                                side,
                                echoes,
                                lich,
                            },
                            cost,
                        );
                    }
                }
            }
        }
    }
    Ok(a)
}
