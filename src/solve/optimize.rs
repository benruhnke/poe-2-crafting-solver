//! The best plan, by policy iteration.

use super::linear::TIGHT;
use super::{Back, Best, Choice, Cycle, Mdp, Policy};
use rayon::prelude::*;

const LOOSE: f64 = 1e-7;

/// Errors of y(s) enter V(s) multiplied by V(start), which grows like 1 / P(success). So the
/// tolerance has to stay this much below P(success).
const LOOSE_VS_SUCCESS: f64 = 1e-3;

impl Mdp {
    /// Optimal policy by policy iteration, starting from a proper policy.
    ///
    /// Intermediate policies are evaluated roughly. Once they stop improving, the last steps use
    /// the tight tolerance, so the result does not depend on the rough phase.
    pub fn optimize(&self, init: Policy) -> Result<(Policy, Vec<f64>, usize), String> {
        let b = self.optimize_from(init, None, Back::Same(0.0))?;
        Ok((b.policy, b.values, b.iterations))
    }

    /// Like `optimize`, for a cost of returning to the start state. `guess` is the cycle of a policy
    /// like `init`, which saves time.
    pub fn optimize_from(
        &self,
        init: Policy,
        guess: Option<Cycle>,
        back: Back,
    ) -> Result<Best, String> {
        let all = vec![true; self.states.len()];
        let own_cost = |_: usize, c: &Choice| c.cost;
        let mut pol = init;
        let mut warm = guess;
        let mut tol = TIGHT;
        let mut finishing = false;
        let mut last = f64::INFINITY;
        for it in 1..=200 {
            let mut v = self.evaluate_from(&pol, &all, &own_cost, tol, &mut warm, back)?;
            let enough = |w: &Option<Cycle>| {
                w.as_ref().map_or(TIGHT, |w| {
                    (LOOSE_VS_SUCCESS * w.p_success).clamp(TIGHT, LOOSE)
                })
            };
            if tol > enough(&warm) {
                tol = enough(&warm);
                v = self.evaluate_from(&pol, &all, &own_cost, tol, &mut warm, back)?;
            }
            let (mut v, u) = v;
            self.control.update(|p| {
                p.iteration = it;
                if matches!(back, Back::Same(0.0)) {
                    p.costs.push(v[self.start]);
                }
            });
            // What an action that leads back there has to count with.
            let v_start = std::mem::replace(&mut v[self.start], u);
            let gain = if finishing { 1e-9 } else { 1e-6 };
            let next: Policy = (0..self.states.len())
                .into_par_iter()
                .with_min_len(256)
                .map(|s| {
                    if self.terminal[s] {
                        return pol[s];
                    }
                    let cur = self.q_value(&self.choices[s][pol[s]], &v);
                    let mut best = (pol[s], cur);
                    for (ci, c) in self.choices[s].iter().enumerate() {
                        let q = self.q_value(c, &v);
                        if q < best.1 - gain * cur.abs().max(1.0) {
                            best = (ci, q);
                        }
                    }
                    best.0
                })
                .collect();
            v[self.start] = v_start;
            let changed = next != pol;
            if finishing && !changed {
                return Ok(Best {
                    policy: pol,
                    values: v,
                    iterations: it,
                    back: u,
                    cycle: warm.expect("it was just evaluated"),
                });
            }
            finishing |= !changed || v[self.start] > last * (1.0 - 1e-5);
            tol = if finishing { TIGHT } else { enough(&warm) };
            last = v[self.start];
            pol = next;
        }
        Err("policy iteration did not converge in 200 iterations".into())
    }
}
