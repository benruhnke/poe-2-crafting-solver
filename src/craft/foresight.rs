//! What a Hinekora's Lock can show.

use super::{Bench, Item};
use crate::lock;
use crate::lock::{LockRule, can_foresee};
use crate::model::{Action, State};

/// A result that is worth taking if an item with foresight shows it.
#[derive(Clone, Debug)]
pub struct Foreseen {
    pub action: usize,
    pub text: String,
    /// Chance that this action shows it.
    pub chance: f64,
    /// Average expected cost to finish, with the price of the action.
    pub cost: f64,
    /// Some results that look like this are not worth taking.
    pub mixed: bool,
}

impl Bench {
    fn lock_rule(&self) -> Option<LockRule> {
        let actions: Vec<Action> = self.recipes.iter().map(|r| r.action.clone()).collect();
        LockRule::new(&actions)
    }

    /// Expected cost to finish with a Lock now.
    pub(super) fn lock_cost(&self, s: &State) -> Option<f64> {
        let rule = self.lock_rule().filter(|_| self.model.can_lock(s))?;
        let limit = rule.foresight.clear_cost + self.known_cost(s)?;
        let mut states: Vec<State> = Vec::new();
        let mut known: Vec<Option<Vec<lock::Outcome>>> = vec![None; self.recipes.len()];
        for a in rule.foresight.actions() {
            let Some(d) = self.model.apply(s, &self.recipes[a].action.op) else {
                continue;
            };
            let first = states.len();
            known[a] = d
                .iter()
                .enumerate()
                .map(|(i, (n, p))| Some((self.known_cost(n)?, *p, first + i)))
                .collect();
            states.extend(d.into_iter().map(|x| x.0));
        }
        let used = rule.foresight.best_use(
            &self.model,
            s,
            |a| known[a].clone(),
            |i| &states[i],
            limit,
            f64::INFINITY,
        )?;
        Some(rule.price + used.cost)
    }

    /// With foresight on the item: every result that beats clearing the foresight, best first.
    pub fn foreseen(&self, it: &Item) -> Vec<Foreseen> {
        let s = self.state(it);
        let clear = self.lock_rule().map_or(0.0, |r| r.foresight.clear_cost);
        let limit = clear + self.advice(&s).cost;
        let mut out: Vec<Foreseen> = Vec::new();
        for a in (0..self.recipes.len()).filter(|&a| can_foresee(&self.recipes[a].action.op)) {
            let first = out.len();
            let mut refused = Vec::new();
            for (n, p) in self.kernel(it, a).unwrap_or_default() {
                let text = self.difference(&s, &n);
                let cost = self.recipes[a].action.cost + self.advice(&n).cost;
                if cost >= limit {
                    refused.push(text);
                    continue;
                }
                match out[first..].iter_mut().find(|o| o.text == text) {
                    Some(o) => {
                        o.cost += p * cost;
                        o.chance += p;
                    }
                    None => out.push(Foreseen {
                        action: a,
                        text,
                        chance: p,
                        cost: p * cost,
                        mixed: false,
                    }),
                }
            }
            for o in &mut out[first..] {
                o.cost /= o.chance;
                o.mixed = refused.contains(&o.text);
            }
        }
        out.sort_by(|a, b| a.cost.total_cmp(&b.cost));
        out
    }

    /// The action that takes the foresight away.
    pub fn clear_action(&self) -> Option<usize> {
        self.lock_rule().map(|r| r.clear)
    }
}
