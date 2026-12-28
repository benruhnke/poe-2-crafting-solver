//! Hinekora's Lock as a choice.

use super::{Back, Best, Choice, Cycle, Mdp, Policy};
use crate::lock::{Foresight, LockRule, Use};
use crate::model::Model;
use rayon::prelude::*;

/// Using Hinekora's Lock in a state until a result gets accepted. Its `Choice` has the average cost
/// and the state after the accepted result, so the repeats are not transitions.
#[derive(Clone, Debug)]
pub struct LockChoice {
    /// Average number of uses of each action until a result is accepted, with the Lock itself.
    pub uses: Vec<(usize, f64)>,
    /// Chance that one Lock leads back to the same state.
    pub repeat: f64,
    /// Average cost of a Lock that does, and of one that doesn't.
    pub(super) cost_repeat: f64,
    pub(super) cost_final: f64,
}

impl Mdp {
    /// Like `optimize`, with Hinekora's Lock.
    ///
    /// Policy iteration around `optimize`: the best use of a Lock under the current costs becomes an
    /// ordinary choice, which can only lower them. Done when no Lock helps any further.
    pub fn optimize_with_lock(
        &mut self,
        init: Policy,
        guess: Option<Cycle>,
        rule: &LockRule,
        model: &Model,
        back: Back,
    ) -> Result<Best, String> {
        // Choices from an earlier call stay: they belong to its policy, and are still possible.
        self.open_locks.clear();
        let mut best = self.optimize_from(init, guess, back)?;
        for _ in 0..200 {
            self.control.check()?;
            let better: Vec<(usize, Use)> = (0..self.states.len())
                .into_par_iter()
                .with_min_len(256)
                .filter(|&s| !self.terminal[s] && model.can_lock(&self.states[s]))
                .filter_map(|s| {
                    let goal = best.values[s] * (1.0 - 1e-6) - rule.price;
                    let p = self.preview(model, s, &best.values, &rule.foresight, goal)?;
                    Some((s, p))
                })
                .collect();
            if better.is_empty() {
                return Ok(best);
            }
            for (s, p) in better {
                if let Some(choice) = self.install_lock(s, p, rule) {
                    best.policy[s] = choice;
                }
            }
            let iterations = best.iterations;
            best = self.optimize_from(best.policy, Some(best.cycle), back)?;
            best.iterations += iterations;
        }
        Err("the use of Hinekora's Lock did not settle".into())
    }

    /// The best use of the foresight in a state, or `None` if it costs `goal` or more.
    fn preview(&self, model: &Model, s: usize, v: &[f64], f: &Foresight, goal: f64) -> Option<Use> {
        let mut used: Vec<Option<&Choice>> = vec![None; self.action_names.len()];
        self.choices[s]
            .iter()
            .for_each(|c| used[c.action] = Some(c));
        let after = |k: usize| v[self.next_state[k] as usize];
        // Quick test: is even the best result of any currency too expensive?
        if !f
            .actions()
            .filter_map(|a| used[a])
            .any(|c| (c.start..c.end).any(|k| c.cost + after(k) < goal))
        {
            return None;
        }
        let outcomes = |a: usize| {
            let r = used[a]?.start..used[a]?.end;
            // Stored as f32, so the sum is not exactly 1.
            let total: f64 = self.next_prob[r.clone()].iter().map(|&p| p as f64).sum();
            Some(
                r.map(|k| (after(k), self.next_prob[k] as f64 / total, k))
                    .collect(),
            )
        };
        let state = |k: usize| &self.states[self.next_state[k] as usize];
        f.best_use(
            model,
            &self.states[s],
            outcomes,
            state,
            f.clear_cost + v[s],
            goal,
        )
    }

    /// Store the use of a Lock as a choice of the state. Returns its position.
    fn install_lock(&mut self, s: usize, p: Use, rule: &LockRule) -> Option<usize> {
        let price = |a: usize| {
            let c = self.choices[s].iter().find(|c| c.action == a);
            c.expect("the action was possible").cost
        };
        let mut uses: Vec<(usize, f64)> = Vec::new();
        let mut next: Vec<(u32, f64)> = Vec::new();
        // Results that don't change the state are repeats, like clearing the foresight.
        let (mut repeat, mut spent_repeat, mut spent) =
            (p.clear, p.clear * rule.foresight.clear_cost, 0.0);
        let mut accepted = p.accepted;
        accepted.sort_unstable_by_key(|x| (x.action, x.id));
        for group in accepted.chunk_by(|a, b| a.action == b.action) {
            let a = group[0].action;
            let cost = price(a);
            uses.push((a, group.iter().map(|x| x.chance).sum()));
            for x in group {
                let n = self.next_state[x.id];
                if n as usize == s {
                    repeat += x.chance;
                    spent_repeat += x.chance * cost;
                } else {
                    spent += x.chance * cost;
                    next.push((n, x.chance));
                }
            }
        }
        let done: f64 = next.iter().map(|x| x.1).sum();
        if done < 1e-12 {
            return None;
        }
        uses.push((rule.action, 1.0));
        if p.clear > 0.0 {
            uses.push((rule.clear, p.clear));
        }
        uses.iter_mut().for_each(|u| u.1 /= done);
        let cost_final = rule.price + spent / done;
        let cost_repeat = rule.price
            + if repeat > 0.0 {
                spent_repeat / repeat
            } else {
                0.0
            };
        next.sort_unstable_by_key(|x| x.0);
        next.dedup_by(|b, a| {
            let same = a.0 == b.0;
            if same {
                a.1 += b.1;
            }
            same
        });
        let old = self.open_locks.get(&s).copied();
        let choice = old.unwrap_or(self.choices[s].len());
        let start = match old.map(|c| &self.choices[s][c]) {
            Some(c) if c.end - c.start >= next.len() => c.start,
            _ => {
                let end = self.next_state.len();
                self.next_state.resize(end + next.len(), 0);
                self.next_prob.resize(end + next.len(), 0.0);
                end
            }
        };
        for (k, (n, x)) in next.iter().enumerate() {
            self.next_state[start + k] = *n;
            self.next_prob[start + k] = (x / done) as f32;
        }
        let new = Choice {
            action: rule.action,
            cost: cost_final + cost_repeat * repeat / done,
            start,
            end: start + next.len(),
        };
        if old.is_some() {
            self.choices[s][choice] = new;
        } else {
            self.choices[s].push(new);
        }
        self.open_locks.insert(s, choice);
        self.locks.insert(
            (s, choice),
            LockChoice {
                uses,
                repeat,
                cost_repeat,
                cost_final,
            },
        );
        Some(choice)
    }

    /// The Lock a policy uses in a state, if it does.
    pub fn lock_used(&self, pol: &Policy, s: usize) -> Option<&LockChoice> {
        self.locks.get(&(s, pol[s]))
    }

    /// The highest price at which a Lock helps in any state that an optimal policy without Locks
    /// visits, and that state. Exact: at a higher price the policy stays optimal there, at a lower
    /// one the Lock improves it.
    /// Also returns the action that saves the most there.
    pub fn lock_limit(
        &self,
        pol: &Policy,
        v: &[f64],
        f: &Foresight,
        model: &Model,
    ) -> Option<(f64, usize, usize)> {
        let seen = self.reachable(pol);
        (0..self.states.len())
            .into_par_iter()
            .filter(|&s| seen[s] && !self.terminal[s] && model.can_lock(&self.states[s]))
            .filter_map(|s| {
                let p = self.preview(model, s, v, f, v[s])?;
                Some((v[s] - p.cost, s, p.main))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))
    }
}
