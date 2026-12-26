//! Hinekora's Lock: see what the next currency would do before using it.
//!
//! With foresight on the item, the player compares the results of several currencies and uses the
//! one that leaves the lowest expected remaining cost. If none is good enough, a harmless change
//! clears the foresight, and the next Lock shows new results.
//!
//! So a Lock is not one more kernel: which result gets accepted depends on the remaining costs V.
//! For a state s, with price L, the cost D of the harmless change, and results s'_a of currency a:
//!
//! V(s) = L + E[ min( min_a (c_a + V(s'_a)), D + V(s) ) ]
//!
//! `Mdp::optimize_with_lock` turns the best choice under the current V into an ordinary
//! transition, solves again, and repeats until nothing improves.

use crate::model::{Action, Op};
use serde::{Deserialize, Serialize};

/// Whether the solver uses Locks, and what it assumes about the results of different currencies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LockUse {
    #[default]
    Never,
    /// Only one currency (with fixed omens) counts per Lock. However the results of different
    /// currencies depend on each other, a player who looks at all of them does at least as well.
    OneCurrency,
    /// Every currency and every set of omens shows an independent result. Optimistic if, for example, the
    /// same orb with another omen shows a related result.
    AllCurrencies,
}

impl LockUse {
    pub fn is_never(&self) -> bool {
        *self == LockUse::Never
    }
}

/// What a player can compare with one Lock.
#[derive(Clone, Debug)]
pub struct Foresight {
    /// Sets of actions whose results are compared. The player picks one set per Lock.
    pub setups: Vec<Vec<usize>>,
    /// Cost of clearing the foresight without changing the modifiers.
    pub clear_cost: f64,
}

/// A Lock as an action of the solver.
#[derive(Clone, Debug)]
pub struct LockRule {
    pub foresight: Foresight,
    /// Index of `Op::Lock` and `Op::ClearForesight`.
    pub action: usize,
    pub clear: usize,
    pub price: f64,
}

/// Can a Lock show the result of this action? Only that of a single currency item: bones are
/// revealed later at the Well of Souls, and a reforge happens at a bench.
pub fn can_foresee(op: &Op) -> bool {
    match op {
        Op::Transmute(_)
        | Op::Augment(_)
        | Op::Regal(_)
        | Op::Alchemy
        | Op::Essence { .. }
        | Op::Exalt { .. }
        | Op::Annul { .. }
        | Op::Chaos { .. }
        | Op::Fracture
        | Op::EssenceOfAbyss { .. }
        | Op::PerfectEssence { .. } => true,
        Op::Desecrate { .. }
        | Op::Reforge { .. }
        | Op::CraftedRune
        | Op::Restart
        | Op::Lock
        | Op::ClearForesight => false,
    }
}

impl Foresight {
    pub fn new(actions: &[Action], mode: LockUse, clear_cost: f64) -> Foresight {
        let seen: Vec<usize> = (0..actions.len())
            .filter(|&a| can_foresee(&actions[a].op))
            .collect();
        let catalyst = |a: usize| match &actions[a].op {
            Op::Exalt { filter, .. } => filter.catalyst,
            _ => None,
        };
        let setups = match mode {
            LockUse::Never => vec![],
            LockUse::OneCurrency => seen.iter().map(|&a| vec![a]).collect(),
            LockUse::AllCurrencies => {
                // Catalysts change the item, so they have to be on it before the Lock: only one
                // kind at a time.
                let mut kinds: Vec<Option<usize>> = seen.iter().map(|&a| catalyst(a)).collect();
                kinds.push(None);
                kinds.sort_unstable();
                kinds.dedup();
                kinds
                    .into_iter()
                    .map(|k| {
                        let fits = |a: &usize| catalyst(*a).is_none() || catalyst(*a) == k;
                        seen.iter().copied().filter(fits).collect()
                    })
                    .collect()
            }
        };
        Foresight { setups, clear_cost }
    }
}

impl LockRule {
    /// The rule for a list of actions; `None` if it has no Lock.
    pub fn new(actions: &[Action], mode: LockUse) -> Option<LockRule> {
        let action = actions.iter().position(|a| matches!(a.op, Op::Lock))?;
        let clear = actions
            .iter()
            .position(|a| matches!(a.op, Op::ClearForesight))?;
        Some(LockRule {
            foresight: Foresight::new(actions, mode, actions[clear].cost),
            action,
            clear,
            price: actions[action].cost,
        })
    }
}

/// One possible result of a currency.
#[derive(Clone, Copy, Debug)]
pub struct Seen {
    /// Price of the currency plus the remaining cost afterwards.
    pub cost: f64,
    pub chance: f64,
    /// Position of the currency among those that are compared.
    pub slot: usize,
    /// For the caller: which result this is.
    pub id: usize,
}

/// What a player does who compares independent results of `slots` currencies and accepts the
/// cheapest one if it costs less than `limit`. `list` has the results (any order); chances of one
/// slot add up to 1. Leaves the acceptable results in `list` with the chance that they are taken, and
/// returns the chance that none is.
pub fn cheapest(list: &mut Vec<Seen>, slots: usize, limit: f64) -> f64 {
    list.retain(|x| x.cost < limit);
    list.sort_unstable_by(|a, b| a.cost.total_cmp(&b.cost));
    // Chance per slot that its result is not among the cheaper ones so far, and their product.
    let mut left = vec![1.0f64; slots];
    let mut all = 1.0;
    for x in list.iter_mut() {
        if all <= 0.0 {
            x.chance = 0.0;
            continue;
        }
        let others = all / left[x.slot];
        let rest = left[x.slot] - x.chance;
        left[x.slot] = if rest < 1e-9 { 0.0 } else { rest };
        x.chance *= others;
        all = others * left[x.slot];
    }
    list.retain(|x| x.chance > 0.0);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(cost: f64, chance: f64, slot: usize) -> Seen {
        Seen {
            cost,
            chance,
            slot,
            id: 0,
        }
    }

    #[test]
    fn cheapest_of_two_by_hand() {
        // A: 1 or 9 (50/50). B: 2 (20%), 5 (30%) or 20 (50%). Limit 8.
        let mut l = vec![
            seen(9.0, 0.5, 0),
            seen(5.0, 0.3, 1),
            seen(1.0, 0.5, 0),
            seen(20.0, 0.5, 1),
            seen(2.0, 0.2, 1),
        ];
        let none = cheapest(&mut l, 2, 8.0);
        let got: Vec<(f64, f64)> = l.iter().map(|x| (x.cost, x.chance)).collect();
        assert_eq!(got.len(), 3);
        for ((c, p), (c0, p0)) in got.into_iter().zip([(1.0, 0.5), (2.0, 0.1), (5.0, 0.15)]) {
            assert!(c == c0 && (p - p0).abs() < 1e-12);
        }
        assert!((none - 0.25).abs() < 1e-12);
    }

    #[test]
    fn a_certain_result_ends_the_search() {
        let mut l = vec![seen(3.0, 1.0, 0), seen(4.0, 0.5, 1), seen(1.0, 0.5, 1)];
        assert_eq!(cheapest(&mut l, 2, 10.0), 0.0);
        assert_eq!(l.len(), 2);
        assert!((l.iter().map(|x| x.chance).sum::<f64>() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn one_kind_of_catalyst_per_lock() {
        use crate::model::LevelFilter;
        let exalt = |catalyst| Action {
            name: String::new(),
            op: Op::Exalt {
                filter: LevelFilter::NONE.with_catalyst(catalyst),
                side: None,
                count: 1,
            },
            cost: 1.0,
        };
        let actions = [exalt(None), exalt(Some(0)), exalt(Some(1))];
        let setups = |mode| Foresight::new(&actions, mode, 1.0).setups;
        assert_eq!(
            setups(LockUse::AllCurrencies),
            [vec![0], vec![0, 1], vec![0, 2]]
        );
        assert_eq!(setups(LockUse::OneCurrency).len(), 3);
        assert!(setups(LockUse::Never).is_empty());
    }
}
