//! Sample craft: amulet with T1 life, T1 % life and T1 Spirit, any suffixes.
//!
//! Compares the methods, above all with and without Omens of Catalysing Exaltation. Arguments:
//! numbers of the scenarios to run (default: all), or `sensitivity`. See `research/amulet_sample.md`.

use poe_calc::moddata::repo_db;
use poe_calc::prices::PriceSet;
use poe_calc::problem::{
    CATALYST_FACTOR, Detail, GameData, Line, Methods, Problem, Tuning, Wanted, solve, solve_with,
};
use poe_calc::solution::Solution;
use std::sync::Arc;
use std::time::Instant;

/// T1 levels of the three prefixes.
const TARGETS: [(&str, u32); 3] = [
    ("IncreasedLife", 60),
    ("MaximumLifeIncreasePercent", 75),
    ("BaseSpirit", 54),
];

fn target(methods: Methods) -> Problem {
    let wanted = |t: &(&str, u32)| Wanted {
        family: t.0.into(),
        min_level: t.1,
        buy: None,
    };
    let line = |t| Line {
        count: 1,
        mods: vec![wanted(t)],
    };
    Problem {
        class: "amulet".into(),
        ilvl: 82,
        base_price: 1.0,
        lines: TARGETS.iter().map(line).collect(),
        methods,
        detail: Detail::Fast,
    }
}

/// How much the result depends on what we don't know well.
fn sensitivity(data: &GameData, methods: Methods) -> Result<(), String> {
    let divine = data.prices.get("Divine Orb")?;
    let run = |name: &str, data: &GameData, problem: Problem, factor: f64| {
        let tuning = Tuning {
            catalyst_factor: factor,
            ..problem.tuning(data.class(&problem.class)?)
        };
        let cost = solve_with(data, &problem, &tuning, Arc::default())?.cost();
        println!("{name}: {:.1} Div", (cost + problem.base_price) / divine);
        Ok::<(), String>(())
    };
    let normal = target(methods);
    for factor in [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.5] {
        run(&format!("factor {factor}"), data, normal.clone(), factor)?;
    }
    for base_price in [1.0, 5.0, 20.0, 50.0] {
        let p = Problem {
            base_price,
            ..normal.clone()
        };
        run(&format!("base {base_price} Ex"), data, p, CATALYST_FACTOR)?;
    }
    for times in [0.5, 2.0, 4.0] {
        let mut prices = data.prices.clone();
        prices.set("Flesh Catalyst", times * prices.get("Flesh Catalyst")?);
        let d = data.with_prices(prices, String::new());
        run(
            &format!("Flesh Catalysts x{times}"),
            &d,
            normal.clone(),
            CATALYST_FACTOR,
        )?;
    }
    let fine = Problem {
        detail: Detail::Fine,
        ..normal
    };
    run("detailed model", data, fine, CATALYST_FACTOR)
}

fn main() -> Result<(), String> {
    let data = GameData::load(&repo_db(), &PriceSet::built_in())?;
    let divine = data.prices.get("Divine Orb")?;
    let orbs = Methods {
        essences: false,
        desecration: false,
        forgemarks: false,
        fracturing: false,
        rune: false,
        catalysts: false,
    };
    let bones = Methods {
        essences: true,
        desecration: true,
        ..orbs
    };
    let fracture = Methods {
        fracturing: true,
        ..bones
    };
    let marks = Methods {
        forgemarks: true,
        ..bones
    };
    let all = Methods {
        fracturing: true,
        ..marks
    };
    if std::env::args().nth(1).as_deref() == Some("sensitivity") {
        let catalysts = true;
        return sensitivity(&data, Methods { catalysts, ..marks });
    }
    let chosen: Vec<usize> = std::env::args()
        .skip(1)
        .map(|a| a.parse().map_err(|e| format!("{a}: {e}")))
        .collect::<Result<_, _>>()?;
    let scenarios = [
        ("orbs and side omens", orbs),
        ("+ desecration", bones),
        ("+ desecration, Fracturing Orb", fracture),
        ("+ desecration, Forgemarks", marks),
        ("+ all of them", all),
    ];
    let scenarios = scenarios
        .iter()
        .flat_map(|&(name, m)| [false, true].map(|catalysts| (name, Methods { catalysts, ..m })));
    for (i, (name, methods)) in scenarios.enumerate() {
        if !chosen.is_empty() && !chosen.contains(&i) {
            continue;
        }
        let problem = target(methods);
        let start = Instant::now();
        let solved = solve(&data, &problem, Arc::default())?;
        let solution = Solution::new(&solved, &data, start.elapsed().as_secs_f64())?;
        let o = &solution.header.overview;
        println!(
            "\n#{i} {name}{}: {:.1} Div ({:.0} Ex), {} states, {:.0?}",
            if methods.catalysts {
                ", with catalysts"
            } else {
                ""
            },
            o.expected / divine,
            o.expected,
            solved.mdp.states.len(),
            start.elapsed()
        );
        println!(
            "median {:.1}, p90 {:.1}, p99 {:.1} Div; {:.0} bases discarded",
            o.median / divine,
            o.p90 / divine,
            o.p99 / divine,
            o.total_discards
        );
        println!("Shopping list");
        for p in o
            .shopping
            .iter()
            .filter(|p| p.count * p.price > 0.005 * o.expected)
        {
            let spent = p.count * p.price / divine;
            println!("  {:8.1} x {} ({spent:.1} Div)", p.count, p.item);
        }
        for s in &o.stages {
            println!("{} wanted mods: {:.1} Div", s.done, s.spend / divine);
            for x in s.situations.iter().take(6) {
                println!(
                    "  {:7.1} x [{}] {} ({:.1} Div; {:.1} left)",
                    x.uses,
                    x.item,
                    x.action,
                    x.spend / divine,
                    x.remaining / divine
                );
            }
        }
        println!("Example");
        for s in &o.example {
            println!(
                "  [{}] {} ({:.2}%; {:.1} Div left)",
                s.item,
                s.action,
                100.0 * s.chance,
                s.remaining / divine
            );
        }
    }
    Ok(())
}
