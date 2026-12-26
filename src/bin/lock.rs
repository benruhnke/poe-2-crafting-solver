//! Sample: what Hinekora's Lock is worth on the targets from the research notes.
//!
//! cargo run --release --bin lock -- [name filter] [price of a Lock in Div, ...]

use poe_calc::lock::{Foresight, LockUse};
use poe_calc::moddata::repo_db;
use poe_calc::prices::PriceSet;
use poe_calc::problem::*;
use poe_calc::solution::describe;
use poe_calc::solve::Control;
use std::sync::Arc;
use std::time::Instant;

fn target(class: &str, lines: &[(usize, &[(&str, u32)])], methods: Methods) -> Problem {
    let wanted = |m: &(&str, u32)| Wanted {
        family: m.0.into(),
        min_level: m.1,
    };
    Problem {
        class: class.into(),
        ilvl: 82,
        base: None,
        base_price: 1.0,
        lines: lines
            .iter()
            .map(|(count, mods)| Line {
                count: *count,
                mods: mods.iter().map(wanted).collect(),
            })
            .collect(),
        methods,
        detail: Detail::Fast,
    }
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let filter = args.first().cloned().unwrap_or_default();
    let divs: Vec<f64> = args.iter().skip(1).filter_map(|x| x.parse().ok()).collect();
    let bones = Methods {
        essences: true,
        desecration: true,
        forgemarks: false,
        fracturing: true,
        rune: false,
        catalysts: false,
        lock: LockUse::Never,
    };
    let crossbow = |levels: [u32; 4], more: &[(&str, u32)]| {
        let families = [
            "PhysicalDamage",
            "LocalPhysicalDamagePercent",
            "LocalIncreasedPhysicalDamagePercentAndAccuracyRating",
            "IncreasedAttackSpeed",
        ];
        let mods: Vec<[(&str, u32); 1]> = families
            .iter()
            .zip(levels)
            .map(|(f, l)| [(*f, l)])
            .collect();
        let mods = mods.iter().map(|m| &m[..]).chain(more.chunks(1));
        let lines: Vec<(usize, &[(&str, u32)])> = mods.map(|m| (1, m)).collect();
        target("crossbow", &lines, bones)
    };
    let targets = [
        ("crossbow T3+", crossbow([54, 60, 54, 30], &[])),
        ("crossbow T2+", crossbow([65, 75, 65, 30], &[])),
        ("crossbow T1", crossbow([75, 82, 81, 30], &[])),
        (
            "crossbow, five mods",
            crossbow([65, 75, 65, 30], &[("CriticalStrikeMultiplier", 59)]),
        ),
        (
            "crossbow, six mods",
            crossbow(
                [65, 75, 65, 30],
                &[
                    ("CriticalStrikeMultiplier", 59),
                    ("CriticalStrikeChanceIncrease", 59),
                ],
            ),
        ),
    ];
    let data = GameData::load(&repo_db(), &PriceSet::built_in())?;
    let div = data.prices.get("Divine Orb")?;
    for (name, p) in targets.iter().filter(|t| t.0.contains(&filter)) {
        let t = Instant::now();
        let s = solve(&data, p, Arc::<Control>::default())?;
        println!(
            "\n## {name}\n\nWithout a Lock: {:.1} Div ({} states, {:.0?})",
            s.cost() / div,
            s.mdp.states.len(),
            t.elapsed()
        );
        let actions: Vec<_> = s.recipes.iter().map(|r| r.action.clone()).collect();
        for mode in [LockUse::OneCurrency, LockUse::AllCurrencies] {
            let f = Foresight::new(&actions, mode, div);
            let limit = s
                .mdp
                .lock_limit(&s.policy, &s.values, &f, |x| s.model.can_lock(x));
            if let Some((x, state, setup)) = limit {
                println!(
                    "- {mode:?}: worth up to {:.1} Div, on \"{}\" (cost to finish {:.1} Div){}",
                    x / div,
                    describe(&s.model, &s.mdp.states[state]),
                    s.values[state] / div,
                    if f.setups[setup].len() == 1 {
                        format!(", for {}", actions[f.setups[setup][0]].name)
                    } else {
                        String::new()
                    }
                );
            }
        }
        for &price in &divs {
            let mut prices = data.prices.clone();
            prices.set(LOCK, price * div);
            let data = data.with_prices(prices, "changed price of the Lock".into());
            for mode in [LockUse::OneCurrency, LockUse::AllCurrencies] {
                let mut p = p.clone();
                p.methods.lock = mode;
                let t = Instant::now();
                let s = solve(&data, &p, Arc::<Control>::default())?;
                let sim = s.mdp.simulate(&s.policy, 20_000, 20_000_000, 7);
                let locks = s.recipes.iter().position(|r| r.action.name == LOCK);
                println!(
                    "- Lock at {price} Div, {mode:?}: {:.1} Div, {:.2} Locks per item ({:.0?})",
                    s.cost() / div,
                    locks.map_or(0.0, |a| sim.action_uses[a]),
                    t.elapsed()
                );
            }
        }
    }
    Ok(())
}
