//! Markov decision process over projected item states: build, evaluate a policy, optimize, simulate.
//!
//! See `02_framework.md` §5. For a fixed policy the expected remaining cost V solves the linear
//! system (I - Q) V = c (first-step analysis). The optimal policy is found by policy iteration.

use crate::lock::{Foresight, LockRule, Use};
use crate::model::{Action, Dist, Model, State};
use crate::tr;
use rayon::prelude::*;
use rustc_hash::FxHashMap;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Error text of a solve that was stopped through `Control::cancel`.
pub const CANCELLED: &str = "cancelled";

/// Lets another thread watch and stop a running solve.
#[derive(Default)]
pub struct Control {
    cancel: AtomicBool,
    pub progress: Mutex<Progress>,
    /// Refuse models that need more memory than this (bytes, estimated). 0 = no limit.
    pub max_bytes: AtomicUsize,
}

#[derive(Clone, Debug, Default)]
pub struct Progress {
    /// What is running, e.g. "Finding item states".
    pub phase: String,
    pub states: usize,
    /// States found but not expanded yet.
    pub queued: usize,
    pub transitions: usize,
    /// Solve of the reveal-pick rounds (1 = first) and policy iteration within it.
    pub round: usize,
    pub iteration: usize,
    /// Best expected cost so far, one per policy iteration.
    pub costs: Vec<f64>,
}

impl Control {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn check(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::Relaxed) {
            Err(CANCELLED.into())
        } else {
            Ok(())
        }
    }
    pub fn update(&self, f: impl FnOnce(&mut Progress)) {
        f(&mut self.progress.lock().unwrap());
    }
}

/// Rows per parallel work item of the linear solver.
const ROWS: usize = 4096;
/// Relative residual at which the linear solver stops: for the final cost, and for the
/// intermediate policies of `optimize`, which only have to point to a better policy.
const TIGHT: f64 = 1e-12;
const LOOSE: f64 = 1e-7;
/// Errors of y(s) enter V(s) multiplied by V(start), which grows like 1 / P(success). So the
/// tolerance has to stay this much below P(success).
const LOOSE_VS_SUCCESS: f64 = 1e-3;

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

/// Using Hinekora's Lock in a state until a result gets accepted. Its `Choice` has the average cost
/// and the state after the accepted result, so the repeats are not transitions.
#[derive(Clone, Debug)]
pub struct LockChoice {
    /// Average number of uses of each action until a result is accepted, with the Lock itself.
    pub uses: Vec<(usize, f64)>,
    /// Chance that one Lock leads back to the same state.
    pub repeat: f64,
    /// Average cost of a Lock that does, and of one that doesn't.
    cost_repeat: f64,
    cost_final: f64,
}

/// Transition matrix of one policy without the start state, inactive states and self-loops,
/// divided by the diagonal: the linear systems of `evaluate` are x = b + M x.
struct CycleMatrix {
    row: Vec<usize>,
    col: Vec<u32>,
    val: Vec<f64>,
    diag: Vec<f64>,
}

impl CycleMatrix {
    /// out = x - M x
    fn apply(&self, x: &[f64], out: &mut [f64]) {
        out.par_chunks_mut(ROWS).enumerate().for_each(|(c, part)| {
            for (i, o) in part.iter_mut().enumerate() {
                let s = c * ROWS + i;
                let r = self.row[s]..self.row[s + 1];
                let acc: f64 = self.col[r.clone()]
                    .iter()
                    .zip(&self.val[r])
                    .map(|(&t, &p)| p * x[t as usize])
                    .sum();
                *o = x[s] - acc;
            }
        });
    }
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    // Chunk sums are added in order, so the result does not depend on the number of threads.
    let parts: Vec<f64> = a
        .par_chunks(ROWS)
        .zip(b.par_chunks(ROWS))
        .map(|(x, y)| x.iter().zip(y).map(|(p, q)| p * q).sum())
        .collect();
    parts.iter().sum()
}

/// Policy: for every state, an index into `choices[state]` (ignored for terminal states).
pub type Policy = Vec<usize>;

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
    /// Enumerate every state reachable from the start state with the given actions.
    /// Runs the action kernels on all CPU cores, in batches of the BFS queue.
    pub fn build(model: &Model, actions: &[Action]) -> Mdp {
        Self::build_with(model, actions, Arc::default()).expect("no limit was set")
    }

    /// Like `build`, watched and limited by `control`, which later solves of this model use too.
    pub fn build_with(
        model: &Model,
        actions: &[Action],
        control: Arc<Control>,
    ) -> Result<Mdp, String> {
        Self::build_from(model, actions, f64::INFINITY, &[], control)
    }

    /// Like `build_with`, with every state that can be reached from `more`, too. Those don't change
    /// what the best plan from the start state costs. Leaves out actions that cost more than `most`.
    pub fn build_from(
        model: &Model,
        actions: &[Action],
        most: f64,
        more: &[State],
        control: Arc<Control>,
    ) -> Result<Mdp, String> {
        type Expanded = Option<Vec<(usize, Dist)>>; // None = terminal
        let threads = rayon::current_num_threads();
        let start_state = model.start();
        let mut states = vec![start_state.clone()];
        let mut index = FxHashMap::default();
        index.insert(start_state, 0usize);
        let mut terminal = Vec::new();
        let mut choices: Vec<Vec<Choice>> = Vec::new();
        let mut next_state = Vec::new();
        let mut next_prob = Vec::new();
        for s in more {
            if !index.contains_key(s) {
                index.insert(s.clone(), states.len());
                states.push(s.clone());
            }
        }
        let mut queue: VecDeque<usize> = (0..states.len()).collect();
        let expand = |s: &State| -> Expanded {
            if model.is_success(s) {
                return None;
            }
            Some(
                actions
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| a.cost <= most)
                    .filter_map(|(ai, a)| model.apply(s, &a.op).map(|d| (ai, d)))
                    .collect(),
            )
        };
        // Rough size of a state (stored twice, with its vectors) and of a transition.
        let state_bytes = 2 * std::mem::size_of::<State>() + 64;
        while !queue.is_empty() {
            control.check()?;
            control.update(|p| {
                (p.states, p.queued, p.transitions) = (states.len(), queue.len(), next_state.len())
            });
            let limit = control.max_bytes.load(Ordering::Relaxed);
            let bytes = states.len() * state_bytes + next_state.len() * 8;
            if limit > 0 && bytes > limit {
                return Err(tr!(
                    "error.memory",
                    limit = format!("{:.1}", limit as f64 / 1e9),
                    states = states.len()
                ));
            }
            let batch: Vec<usize> = queue.drain(..queue.len().min(1024 * threads)).collect();
            let results: Vec<Expanded> = batch.par_iter().map(|&si| expand(&states[si])).collect();
            for (si, res) in batch.into_iter().zip(results) {
                if choices.len() <= si {
                    choices.resize_with(si + 1, Vec::new);
                    terminal.resize(si + 1, false);
                }
                let Some(list) = res else {
                    terminal[si] = true;
                    continue;
                };
                for (ai, dist) in list {
                    let begin = next_state.len();
                    for (n, p) in dist {
                        let ni = match index.get(&n) {
                            Some(&i) => i,
                            None => {
                                states.push(n.clone());
                                index.insert(n, states.len() - 1);
                                queue.push_back(states.len() - 1);
                                states.len() - 1
                            }
                        };
                        next_state.push(ni as u32);
                        next_prob.push(p as f32);
                    }
                    choices[si].push(Choice {
                        action: ai,
                        cost: actions[ai].cost,
                        start: begin,
                        end: next_state.len(),
                    });
                }
            }
        }
        choices.resize_with(states.len(), Vec::new);
        terminal.resize(states.len(), false);
        Ok(Mdp {
            states,
            index,
            start: 0,
            terminal,
            choices,
            next_state,
            next_prob,
            action_names: actions.iter().map(|a| a.name.clone()).collect(),
            locks: FxHashMap::default(),
            open_locks: FxHashMap::default(),
            control,
        })
    }

    /// Recompute the kernels of some actions after the model's reveal choices changed
    /// (`Model::set_pick_values`). Such a change never leads to new states.
    pub fn refresh(
        &mut self,
        model: &Model,
        actions: &[Action],
        affected: impl Fn(&Action) -> bool + Sync,
    ) -> Result<(), String> {
        let threads = rayon::current_num_threads();
        let all: Vec<usize> = (0..self.states.len()).collect();
        for batch in all.chunks(1024 * threads) {
            self.control.check()?;
            let new: Vec<Vec<(usize, Vec<(u32, f32)>)>> = batch
                .par_iter()
                .map(|&s| {
                    let list = self.choices[s]
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| affected(&actions[c.action]));
                    list.map(|(ci, c)| {
                        let d = model
                            .apply(&self.states[s], &actions[c.action].op)
                            .expect("the action was possible before");
                        (
                            ci,
                            d.into_iter()
                                .map(|(n, p)| (self.index[&n] as u32, p as f32))
                                .collect(),
                        )
                    })
                    .collect()
                })
                .collect();
            for (&s, list) in batch.iter().zip(new) {
                for (ci, d) in list {
                    let c = &mut self.choices[s][ci];
                    if d.len() > c.end - c.start {
                        c.start = self.next_state.len();
                        self.next_state.resize(c.start + d.len(), 0);
                        self.next_prob.resize(c.start + d.len(), 0.0);
                    }
                    c.end = c.start + d.len();
                    for (k, (n, p)) in d.into_iter().enumerate() {
                        self.next_state[c.start + k] = n;
                        self.next_prob[c.start + k] = p;
                    }
                }
            }
        }
        Ok(())
    }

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

    /// Expected remaining cost of a policy, for the states in `mask` (others are NaN).
    pub fn evaluate(&self, pol: &Policy, mask: &[bool]) -> Result<Vec<f64>, String> {
        self.evaluate_with(pol, mask, &|_, c: &Choice| c.cost)
    }

    /// Like `evaluate`, but with a custom per-step cost `cost(state, choice)`. With an indicator
    /// cost this gives expected counts, e.g. how many items of a kind get discarded.
    ///
    /// Renewal decomposition: every return to the start state (a restart) splits the process
    /// into independent cycles. With x(s) = expected cost until the next return to start (or
    /// success) and y(s) = probability of returning to start before success,
    /// V(start) = x(start) / (1 - y(start)) and V(s) = x(s) + y(s) V(start).
    /// x and y solve linear systems without the long restart loop, which converge quickly.
    pub fn evaluate_with(
        &self,
        pol: &Policy,
        mask: &[bool],
        cost: &dyn Fn(usize, &Choice) -> f64,
    ) -> Result<Vec<f64>, String> {
        self.evaluate_from(pol, mask, cost, TIGHT, &mut None, Back::Same(0.0))
            .map(|x| x.0)
    }

    /// `warm` holds x and y of an earlier policy as a starting point, and gets the new ones.
    /// Also returns the cost of a return to the start state.
    fn evaluate_from(
        &self,
        pol: &Policy,
        mask: &[bool],
        cost: &dyn Fn(usize, &Choice) -> f64,
        tol: f64,
        warm: &mut Option<Cycle>,
        back: Back,
    ) -> Result<(Vec<f64>, f64), String> {
        let n = self.states.len();
        let start = self.start;
        let active: Vec<bool> = (0..n).map(|s| mask[s] && !self.terminal[s]).collect();
        if !active[start] {
            return Err("start state is not active".into());
        }
        let m = self.cycle_matrix(pol, &active)?;
        // Probability of entering a set of states from s in one step.
        let enter = |hit: &dyn Fn(usize) -> bool| -> Vec<f64> {
            (0..n)
                .map(|s| {
                    if !active[s] {
                        return 0.0;
                    }
                    let c = &self.choices[s][pol[s]];
                    (c.start..c.end)
                        .filter(|&k| hit(self.next_state[k] as usize))
                        .map(|k| self.next_prob[k] as f64)
                        .sum()
                })
                .collect()
        };
        let c_vec: Vec<f64> = (0..n)
            .map(|s| {
                if active[s] {
                    cost(s, &self.choices[s][pol[s]])
                } else {
                    0.0
                }
            })
            .collect();
        let (x0, y0) = warm.take().map(|w| (w.x, w.y)).unzip();
        let polish = tol == TIGHT;
        let mut x = self.solve_cycle(&m, &c_vec, x0, tol, polish)?;
        if polish {
            x = self.polish(&m, &c_vec, x, 1e-6)?;
        }
        let restarts = enter(&|t| t == start);
        let mut y = self.solve_cycle(&m, &restarts, y0, tol, polish)?;
        if polish {
            // Errors of y only matter relative to P(success). Smaller ones would take many sweeps
            // on policies with long loops.
            let floor = (100.0 * (1.0 - y[start])).clamp(1e-6, 1e-2);
            y = self.polish(&m, &restarts, y, floor)?;
        }
        // P(success before restart) = 1 - y. When it is tiny, 1 - y loses all precision (f32
        // transition probabilities, solver tolerance), so solve for it directly.
        let mut p_success = 1.0 - y[start];
        if p_success < 1e-6f64.max(1e4 * tol) {
            let done = enter(&|t| self.terminal[t]);
            let mut q = self.solve_cycle(&m, &done, None, TIGHT, polish)?;
            if polish {
                q = self.polish(&m, &done, q, 1e-6)?;
            }
            p_success = q[start];
        }
        // With a given cost of returning, giving up every time is a possible plan.
        if p_success <= 0.0 && matches!(back, Back::Same(_)) {
            return Err("policy never succeeds from the start state".into());
        }
        let back = back.cost(x[start], y[start], p_success);
        let v = (0..n)
            .map(|s| {
                if self.terminal[s] {
                    0.0
                } else if active[s] {
                    x[s] + y[s] * back
                } else {
                    f64::NAN
                }
            })
            .collect();
        *warm = Some(Cycle { x, y, p_success });
        Ok((v, back))
    }

    fn cycle_matrix(&self, pol: &Policy, active: &[bool]) -> Result<CycleMatrix, String> {
        let n = self.states.len();
        let mut m = CycleMatrix {
            row: Vec::with_capacity(n + 1),
            col: Vec::new(),
            val: Vec::new(),
            diag: vec![1.0; n],
        };
        m.row.push(0);
        for s in 0..n {
            if active[s] {
                let c = &self.choices[s][pol[s]];
                let begin = m.val.len();
                for k in c.start..c.end {
                    let t = self.next_state[k] as usize;
                    if !active[t] || t == self.start {
                        continue;
                    }
                    if t == s {
                        m.diag[s] -= self.next_prob[k] as f64;
                    } else {
                        m.col.push(t as u32);
                        m.val.push(self.next_prob[k] as f64);
                    }
                }
                // 1 - P(s -> s), for self-loops that are not restarts.
                if m.diag[s] <= 1e-12 {
                    return Err(format!(
                        "policy loops forever in state {:?}",
                        self.states[s]
                    ));
                }
                m.val[begin..].iter_mut().for_each(|p| *p /= m.diag[s]);
            }
            m.row.push(m.val.len());
        }
        Ok(m)
    }

    /// Solve x(s) = b(s) + sum_{t active, t != start} P(s,t) x(t) for active s
    /// (transitions into the start state and inactive states count as absorbing).
    /// Jacobi-preconditioned BiCGSTAB from `guess`. With `polish` the caller polishes the result, so a
    /// result that is not quite converged is fine.
    fn solve_cycle(
        &self,
        m: &CycleMatrix,
        b_raw: &[f64],
        guess: Option<Vec<f64>>,
        tol: f64,
        polish: bool,
    ) -> Result<Vec<f64>, String> {
        let n = b_raw.len();
        let b: Vec<f64> = b_raw.iter().zip(&m.diag).map(|(b, d)| b / d).collect();
        if b.iter().all(|&x| x == 0.0) {
            return Ok(vec![0.0; n]);
        }
        let mut x: Vec<f64> = guess.unwrap_or_else(|| b.clone());
        let mut ax = vec![0.0; n];
        let b_norm = dot(&b, &b).sqrt().max(1e-300);
        let mut v = vec![0.0; n];
        let mut p = vec![0.0; n];
        let mut sv = vec![0.0; n];
        let mut t = vec![0.0; n];
        let mut converged = false;
        // BiCGSTAB can break down or stagnate on policies with long internal loops (e.g. Chaos
        // spam on a locked item). Restarting from the best iterate with a fresh shadow residual
        // recovers from that.
        for _restart in 0..20 {
            m.apply(&x, &mut ax);
            let mut r: Vec<f64> = (0..n).map(|s| b[s] - ax[s]).collect();
            let mut best = (dot(&r, &r).sqrt(), x.clone());
            converged = best.0 / b_norm < tol;
            if converged {
                break;
            }
            let r_hat = r.clone();
            let (mut rho, mut alpha, mut omega) = (1.0, 1.0, 1.0);
            v.fill(0.0);
            p.fill(0.0);
            let mut since_best = 0;
            for _ in 0..5_000 {
                self.control.check()?;
                let rho_new = dot(&r_hat, &r);
                let beta = (rho_new / rho) * (alpha / omega);
                p.par_chunks_mut(ROWS)
                    .zip(r.par_chunks(ROWS))
                    .zip(v.par_chunks(ROWS))
                    .for_each(|((p, r), v)| {
                        for ((p, r), v) in p.iter_mut().zip(r).zip(v) {
                            *p = r + beta * (*p - omega * v);
                        }
                    });
                m.apply(&p, &mut v);
                alpha = rho_new / dot(&r_hat, &v);
                sv.par_chunks_mut(ROWS)
                    .zip(r.par_chunks(ROWS))
                    .zip(v.par_chunks(ROWS))
                    .for_each(|((sv, r), v)| {
                        for ((sv, r), v) in sv.iter_mut().zip(r).zip(v) {
                            *sv = r - alpha * v;
                        }
                    });
                m.apply(&sv, &mut t);
                let tt = dot(&t, &t);
                omega = if tt > 0.0 { dot(&t, &sv) / tt } else { 0.0 };
                x.par_chunks_mut(ROWS)
                    .zip(p.par_chunks(ROWS))
                    .zip(sv.par_chunks(ROWS))
                    .for_each(|((x, p), sv)| {
                        for ((x, p), sv) in x.iter_mut().zip(p).zip(sv) {
                            *x += alpha * p + omega * sv;
                        }
                    });
                r.par_chunks_mut(ROWS)
                    .zip(sv.par_chunks(ROWS))
                    .zip(t.par_chunks(ROWS))
                    .for_each(|((r, sv), t)| {
                        for ((r, sv), t) in r.iter_mut().zip(sv).zip(t) {
                            *r = sv - omega * t;
                        }
                    });
                rho = rho_new;
                let res = dot(&r, &r).sqrt();
                if !res.is_finite() {
                    break;
                }
                if res < best.0 {
                    best.0 = res;
                    best.1.copy_from_slice(&x);
                    since_best = 0;
                } else {
                    since_best += 1;
                }
                if res / b_norm < tol || omega == 0.0 || since_best > 300 {
                    break;
                }
            }
            x.copy_from_slice(&best.1);
        }
        if converged || polish {
            return Ok(x);
        }
        Err("policy evaluation did not converge (is the policy proper?)".into())
    }

    /// Gauss-Seidel sweeps until no value changes by more than 1e-9 of itself (or of `floor`, for
    /// smaller values). Checks a solution of `solve_cycle`, which only bounds the residual as a whole.
    fn polish(
        &self,
        m: &CycleMatrix,
        b_raw: &[f64],
        mut x: Vec<f64>,
        floor: f64,
    ) -> Result<Vec<f64>, String> {
        for _ in 0..2_000 {
            self.control.check()?;
            let mut max_rel = 0.0f64;
            for s in 0..x.len() {
                let r = m.row[s]..m.row[s + 1];
                let new = b_raw[s] / m.diag[s]
                    + m.col[r.clone()]
                        .iter()
                        .zip(&m.val[r])
                        .map(|(&t, &p)| p * x[t as usize])
                        .sum::<f64>();
                max_rel = max_rel.max((new - x[s]).abs() / new.abs().max(floor));
                x[s] = new;
            }
            if max_rel < 1e-9 {
                return Ok(x);
            }
        }
        Err("policy evaluation did not converge (is the policy proper?)".into())
    }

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

    /// Name of the action a policy uses in a state.
    pub fn action_name(&self, pol: &Policy, s: usize) -> &str {
        if self.terminal[s] {
            "(done)"
        } else {
            &self.action_names[self.choices[s][pol[s]].action]
        }
    }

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
