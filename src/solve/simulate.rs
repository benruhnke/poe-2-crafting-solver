//! Random crafts that follow a plan.

use super::{Mdp, Policy};
use rayon::prelude::*;
use rustc_hash::FxHashMap;

/// For every (group, state): visits, and the sums of the group's two numbers over them.
pub type Visits = FxHashMap<(usize, usize), [f64; 3]>;

fn add(to: &mut [f64; 3], what: [f64; 3]) {
    to.iter_mut().zip(what).for_each(|(t, w)| *t += w);
}

pub struct SimStats {
    pub runs: usize,
    /// Of every run, sorted.
    pub costs: Vec<f64>,
    pub mean: f64,
    pub median: f64,
    pub p10: f64,
    pub p90: f64,
    pub p99: f64,
    /// Average number of uses of each action per finished item.
    pub action_uses: Vec<f64>,
    /// Average number of visits of each state per finished item.
    pub visits: Vec<f64>,
}

impl Mdp {
    /// One simulated craft from the start state, with a policy for each number of earlier returns
    /// there. Calls `visit` with that number and every state before its action.
    fn simulate_one<'a>(
        &self,
        policy: impl Fn(usize) -> &'a Policy,
        rng: &mut XorShift,
        mut visit: impl FnMut(usize, usize),
    ) -> (f64, u64) {
        let (mut s, mut cost, mut steps) = (self.start, 0.0, 0u64);
        let (mut returns, mut pol) = (0, policy(0));
        while !self.terminal[s] && steps < 100_000_000 {
            let c = &self.choices[s][pol[s]];
            visit(returns, s);
            cost += match self.lock_used(pol, s) {
                Some(l) if l.repeat > 0.0 => {
                    // Number of Locks before the one whose result is accepted.
                    let repeats = ((1.0 - rng.next_f64()).ln() / l.repeat.ln()).floor();
                    l.cost_final + repeats * l.cost_repeat
                }
                _ => c.cost,
            };
            let u = rng.next_f64();
            let mut acc = 0.0;
            let mut next = self.next_state[c.end - 1] as usize;
            for k in c.start..c.end {
                acc += self.next_prob[k] as f64;
                if u < acc {
                    next = self.next_state[k] as usize;
                    break;
                }
            }
            s = next;
            steps += 1;
            if s == self.start {
                returns += 1;
                pol = policy(returns);
            }
        }
        (cost, steps)
    }

    /// Monte Carlo simulation of a policy from the start state: `max_runs` finished items, but
    /// stop early once `max_steps` actions have been simulated in total (at least one run per
    /// worker). Always split into the same number of workers, so results are reproducible.
    pub fn simulate(&self, pol: &Policy, max_runs: usize, max_steps: u64, seed: u64) -> SimStats {
        const WORKERS: usize = 16;
        let parts: Vec<(Vec<f64>, Vec<f64>)> = (0..WORKERS)
            .into_par_iter()
            .map(|w| {
                let mut rng =
                    XorShift((seed.max(1) + w as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
                let mut costs = Vec::new();
                let mut visits = vec![0.0; self.states.len()];
                let mut total = 0;
                let runs = max_runs / WORKERS + usize::from(w < max_runs % WORKERS);
                while costs.len() < runs && (total < max_steps / WORKERS as u64 || costs.is_empty())
                {
                    let (cost, steps) =
                        self.simulate_one(|_| pol, &mut rng, |_, s| visits[s] += 1.0);
                    total += steps;
                    costs.push(cost);
                }
                (costs, visits)
            })
            .collect();
        let mut costs: Vec<f64> = parts.iter().flat_map(|p| p.0.iter().copied()).collect();
        let runs = costs.len();
        let visits: Vec<f64> = (0..self.states.len())
            .map(|s| parts.iter().map(|p| p.1[s]).sum::<f64>() / runs as f64)
            .collect();
        let mut action_uses = vec![0.0; self.action_names.len()];
        for s in (0..visits.len()).filter(|&s| visits[s] > 0.0) {
            match self.lock_used(pol, s) {
                Some(l) => l
                    .uses
                    .iter()
                    .for_each(|(a, n)| action_uses[*a] += visits[s] * n),
                None => action_uses[self.choices[s][pol[s]].action] += visits[s],
            }
        }
        costs.sort_by(f64::total_cmp);
        let q = |f: f64| costs[((costs.len() as f64 - 1.0) * f).round() as usize];
        SimStats {
            runs,
            mean: costs.iter().sum::<f64>() / runs as f64,
            median: q(0.5),
            p10: q(0.1),
            p90: q(0.9),
            p99: q(0.99),
            costs,
            action_uses,
            visits,
        }
    }

    /// Like `simulate`, with a policy for each number of earlier returns to the start state. Gives
    /// (cost of the actions, number of returns) of every run, and the visits per run of every
    /// (group, state). `group` maps the number of returns to a group and two numbers, which are
    /// added up over the visits.
    pub fn simulate_returns<'a>(
        &self,
        policy: impl Fn(usize) -> &'a Policy + Sync,
        group: impl Fn(usize) -> (usize, [f64; 2]) + Sync,
        max_runs: usize,
        max_steps: u64,
        seed: u64,
    ) -> (Vec<(f64, usize)>, Visits) {
        const WORKERS: usize = 16;
        let parts: Vec<(Vec<(f64, usize)>, Visits)> = (0..WORKERS)
            .into_par_iter()
            .map(|w| {
                let mut rng =
                    XorShift((seed.max(1) + w as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
                let mut runs = Vec::new();
                let mut visits = Visits::default();
                let mut total = 0;
                let wanted = max_runs / WORKERS + usize::from(w < max_runs % WORKERS);
                while runs.len() < wanted && (total < max_steps / WORKERS as u64 || runs.is_empty())
                {
                    let mut last = 0;
                    let (cost, steps) = self.simulate_one(&policy, &mut rng, |n, s| {
                        last = n;
                        let (g, [a, b]) = group(n);
                        add(visits.entry((g, s)).or_default(), [1.0, a, b]);
                    });
                    total += steps;
                    runs.push((cost, last));
                }
                (runs, visits)
            })
            .collect();
        let (mut runs, mut visits) = (Vec::new(), Visits::default());
        for (r, v) in parts {
            runs.extend(r);
            v.into_iter()
                .for_each(|(at, n)| add(visits.entry(at).or_default(), n));
        }
        let runs_done = runs.len() as f64;
        visits.values_mut().flatten().for_each(|n| *n /= runs_done);
        (runs, visits)
    }

    /// The states of the last item (the one that gets finished) in each of up to `runs` simulated
    /// runs. Stops early after `max_steps` actions in total.
    pub fn finishes(
        &self,
        pol: &Policy,
        runs: usize,
        max_steps: u64,
        seed: u64,
    ) -> Vec<Vec<usize>> {
        let mut rng = XorShift(seed.max(1));
        let mut out = Vec::new();
        let mut total = 0;
        while out.len() < runs && total < max_steps {
            let mut path = Vec::new();
            total += self
                .simulate_one(
                    |_| pol,
                    &mut rng,
                    |_, s| {
                        if s == self.start {
                            path.clear();
                        }
                        path.push(s);
                    },
                )
                .1;
            out.push(path);
        }
        out
    }
}

/// Small dependency-free PRNG (xorshift64*).
struct XorShift(u64);

impl XorShift {
    fn next_f64(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let x = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D);
        (x >> 11) as f64 / (1u64 << 53) as f64
    }
}
