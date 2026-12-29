//! Sample: how the model grows with "k of n" targets, and what counting similar mods costs.
//!
//! cargo run --release --bin scaling -- <methods> <kinds> <suffixes> <prefixes> ...
//!
//! `methods`: letters of e(ssences), d(esecration), f(orgemarks), fracturing o(rb), or "-".
//! `kinds`: `Tuning::max_kinds`, "all" to tell all mods apart, or "400,all" to compare both. That also
//! follows the plan of the small model in the exact one.
//! `suffixes` and `prefixes`: k/n of the lists below, on an amulet; "boots -" is the boots sample.
//!
//! Example: cargo run --release --bin scaling -- ed 400,all 3/5 1/2 boots -

use poe_calc::moddata::repo_db;
use poe_calc::prices::PriceSet;
use poe_calc::problem::*;
use poe_calc::solve::Control;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

const SUFFIXES: [(&str, u32); 9] = [
    ("CriticalStrikeMultiplier", 59),
    ("IncreasedCastSpeed", 60),
    ("ChaosResistance", 68),
    ("CriticalStrikeChanceIncrease", 58),
    ("AllResistances", 68),
    ("PercentDamageGoesToMana", 68),
    ("ManaRegeneration", 55),
    ("Intelligence", 66),
    ("LifeRegeneration", 68),
];
const PREFIXES: [(&str, u32); 8] = [
    ("BaseSpirit", 54),
    ("IncreasedEnergyShield", 70),
    ("SpellDamage", 60),
    ("IncreasedMana", 70),
    ("EnergyShieldPercent", 65),
    ("MaximumManaIncreasePercent", 60),
    ("IncreasedLife", 54),
    ("MaximumLifeIncreasePercent", 60),
];

fn line(count: usize, mods: &[(&str, u32)]) -> Line {
    let wanted = |m: &(&str, u32)| Wanted {
        group: m.0.into(),
        min_level: m.1,
    };
    Line {
        count,
        mods: mods.iter().map(wanted).collect(),
    }
}

/// The first n of `all`, for a text like "3/5".
fn some_of(all: &[(&str, u32)], text: &str) -> Result<Line, String> {
    let numbers = text
        .split_once('/')
        .and_then(|(k, n)| Some((k.parse().ok()?, n.parse().ok()?)));
    let (k, n): (usize, usize) = numbers.ok_or("write k/n, like 3/5")?;
    let mods = all.get(..n).ok_or("the list has fewer mods")?;
    Ok(line(k, mods))
}

fn lines(suffixes: &str, prefixes: &str) -> Result<(&'static str, Vec<Line>), String> {
    if suffixes != "boots" {
        let lines = vec![some_of(&SUFFIXES, suffixes)?, some_of(&PREFIXES, prefixes)?];
        return Ok(("amulet", lines));
    }
    let defences = [
        ("DefencesPercent", 65),
        ("BaseLocalDefences", 54),
        ("IncreasedLife", 60),
    ];
    let resistances = [
        ("ChaosResistance", 81),
        ("FireResistance", 82),
        ("ColdResistance", 82),
        ("LightningResistance", 82),
    ];
    let lines = vec![
        line(1, &[("MovementVelocity", 65)]),
        line(2, &defences),
        line(1, &[("ArmourAppliesToElementalDamage", 48)]),
        line(2, &resistances),
    ];
    Ok(("boots_str", lines))
}

/// Cost of the plan of a small model, followed in the exact one.
fn follow(small: &Solved, exact: &Solved) -> Result<f64, String> {
    let mdp = &exact.mdp;
    let action = |s: usize| {
        let same = small.mdp.index[&small.model.project(mdp.states[s].clone())];
        small.mdp.choices[same][small.policy[same]].action
    };
    let choice = |s: usize| {
        let action = action(s);
        let c = mdp.choices[s].iter().position(|c| c.action == action);
        c.ok_or_else(|| format!("no such action in {:?}", mdp.states[s]))
    };
    let policy: Result<Vec<usize>, String> = (0..mdp.states.len())
        .map(|s| if mdp.terminal[s] { Ok(0) } else { choice(s) })
        .collect();
    let policy = policy?;
    Ok(mdp.evaluate(&policy, &mdp.reachable(&policy))?[mdp.start])
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 4 || args.len() % 2 > 0 {
        return Err("arguments: <methods> <kinds> <suffixes> <prefixes> ...".into());
    }
    let data = GameData::load(&repo_db(), &PriceSet::built_in())?;
    let on = |c: char| args[0].contains(c);
    let methods = Methods {
        essences: on('e'),
        desecration: on('d'),
        forgemarks: on('f'),
        fracturing: on('o'),
        ..Methods::default()
    };
    println!("target           kinds    states  transitions  seconds         cost");
    for target in args[2..].chunks(2) {
        let (class, lines) = lines(&target[0], &target[1])?;
        let p = Problem {
            class: class.into(),
            ilvl: 82,
            base: None,
            base_price: 1.0,
            rising: None,
            open: [0; 2],
            lines,
            methods,
            detail: Detail::Fast,
        };
        let mut last: Option<Solved> = None;
        for kinds in args[1].split(',') {
            let tuning = Tuning {
                max_kinds: kinds.parse().ok(),
                ..p.tuning(data.class(class)?)
            };
            let control = Arc::new(Control::default());
            control.max_bytes.store(9_000_000_000, Ordering::Relaxed);
            let t = Instant::now();
            let solved = match solve_with(&data, &p, &tuning, control) {
                Ok(s) => s,
                Err(e) => {
                    println!("{:16} {kinds:>5}  {e}", target.join(" "));
                    continue;
                }
            };
            println!(
                "{:16} {kinds:>5} {:>9} {:>12} {:>8.1} {:>12.2}",
                target.join(" "),
                solved.mdp.states.len(),
                solved.mdp.n_transitions(),
                t.elapsed().as_secs_f64(),
                solved.cost(),
            );
            if let Some(small) = last.filter(|_| kinds == "all") {
                let cost = follow(&small, &solved)?;
                println!("{:60}{cost:>12.2}  following the small plan", "");
            }
            last = Some(solved);
        }
    }
    Ok(())
}
