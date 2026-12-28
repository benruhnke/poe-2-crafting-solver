//! Markov decision process over projected item states: build, evaluate a policy, optimize, simulate.
//!
//! See `02_framework.md` §5. For a fixed policy the expected remaining cost V solves the linear
//! system (I - Q) V = c (first-step analysis). The optimal policy is found by policy iteration.

mod build;
mod control;
mod linear;
mod locks;
mod optimize;
mod simulate;

pub use control::{CANCELLED, Control, Progress};
pub use locks::LockChoice;
pub use simulate::{SimStats, Visits};

use crate::model::State;
use rustc_hash::FxHashMap;
use std::sync::Arc;

/// x and y of `evaluate_with`, and P(success before restart) from the start state.
#[derive(Clone)]
pub struct Cycle {
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub p_success: f64,
}

/// What a return to the start state costs from there on.
#[derive(Clone, Copy)]
pub enum Back {
    /// This much more than the first time, every time. 0 = the craft just begins again.
    Same(f64),
    /// This much in total, whatever the plan is.
    Cost(f64),
}

impl Back {
    fn cost(self, x: f64, y: f64, p_success: f64) -> f64 {
        match self {
            Back::Same(more) => (x + y * more) / p_success + more,
            Back::Cost(u) => u,
        }
    }
}

/// The best plan for one cost of returning to the start state.
pub struct Best {
    pub policy: Policy,
    /// Expected remaining cost per state.
    pub values: Vec<f64>,
    pub iterations: usize,
    /// The cost of a return it is for.
    pub back: f64,
    pub cycle: Cycle,
}

/// One available action in one state.
#[derive(Clone, Debug)]
pub struct Choice {
    pub action: usize,
    pub cost: f64,
    /// Range into `Mdp::next_state` / `Mdp::next_prob`.
    pub start: usize,
    pub end: usize,
}

pub struct Mdp {
    pub states: Vec<State>,
    pub index: FxHashMap<State, usize>,
    pub start: usize,
    pub terminal: Vec<bool>,
    pub choices: Vec<Vec<Choice>>,
    pub next_state: Vec<u32>,
    pub next_prob: Vec<f32>,
    pub action_names: Vec<String>,
    /// What is behind the choices that use Hinekora's Lock, by (state, position in `choices`).
    pub locks: FxHashMap<(usize, usize), LockChoice>,
    /// The Lock choice of each state that a better one may replace.
    open_locks: FxHashMap<usize, usize>,
    control: Arc<Control>,
}

/// Policy: for every state, an index into `choices[state]` (ignored for terminal states).
pub type Policy = Vec<usize>;

impl Mdp {
    pub fn n_transitions(&self) -> usize {
        self.next_state.len()
    }

    pub fn q_value(&self, c: &Choice, v: &[f64]) -> f64 {
        let mut q = c.cost;
        for k in c.start..c.end {
            q += self.next_prob[k] as f64 * v[self.next_state[k] as usize];
        }
        q
    }

    /// Build a policy from a rule that names an action per state.
    pub fn policy_from_rule(
        &self,
        rule: impl Fn(&State) -> &'static str,
    ) -> Result<Policy, String> {
        let mut pol = vec![0; self.states.len()];
        for (si, s) in self.states.iter().enumerate() {
            if self.terminal[si] {
                continue;
            }
            let name = rule(s);
            pol[si] = self.choices[si]
                .iter()
                .position(|c| self.action_names[c.action] == name)
                .ok_or_else(|| format!("rule picks unavailable action '{name}' in state {s:?}"))?;
        }
        Ok(pol)
    }

    /// States reachable from the start under a policy.
    pub fn reachable(&self, pol: &Policy) -> Vec<bool> {
        let mut seen = vec![false; self.states.len()];
        let mut stack = vec![self.start];
        seen[self.start] = true;
        while let Some(s) = stack.pop() {
            if self.terminal[s] {
                continue;
            }
            let c = &self.choices[s][pol[s]];
            for k in c.start..c.end {
                let n = self.next_state[k] as usize;
                if !seen[n] {
                    seen[n] = true;
                    stack.push(n);
                }
            }
        }
        seen
    }

    /// Name of the action a policy uses in a state.
    pub fn action_name(&self, pol: &Policy, s: usize) -> &str {
        if self.terminal[s] {
            "(done)"
        } else {
            &self.action_names[self.choices[s][pol[s]].action]
        }
    }
}
