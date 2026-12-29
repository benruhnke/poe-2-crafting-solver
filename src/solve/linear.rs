//! Expected cost of a plan: a sparse linear system.

use super::{Back, Choice, Control, Cycle, Mdp, Policy};
use rayon::prelude::*;

/// Rows per parallel work item of the linear solver.
const ROWS: usize = 4096;

/// Relative residual at which the linear solver stops: for the final cost, and for the
/// intermediate policies of `optimize`, which only have to point to a better policy.
pub(super) const TIGHT: f64 = 1e-12;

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

    /// One Gauss-Seidel sweep. Returns the largest change, relative to the new value or to `floor`.
    fn sweep(&self, b_raw: &[f64], x: &mut [f64], floor: f64) -> f64 {
        let mut largest = 0.0f64;
        for s in 0..x.len() {
            let r = self.row[s]..self.row[s + 1];
            let new = b_raw[s] / self.diag[s]
                + self.col[r.clone()]
                    .iter()
                    .zip(&self.val[r])
                    .map(|(&t, &p)| p * x[t as usize])
                    .sum::<f64>();
            largest = largest.max((new - x[s]).abs() / new.abs().max(floor));
            x[s] = new;
        }
        largest
    }

    /// Solve x(s) = b(s) + sum_{t active, t != start} P(s,t) x(t) for active s
    /// (transitions into the start state and inactive states count as absorbing).
    /// Jacobi-preconditioned BiCGSTAB from `guess`. With `polish` the caller polishes the result, so a
    /// result that is not quite converged is fine.
    fn solve(
        &self,
        control: &Control,
        b_raw: &[f64],
        guess: Option<Vec<f64>>,
        tol: f64,
        polish: bool,
    ) -> Result<Vec<f64>, String> {
        let n = b_raw.len();
        let b: Vec<f64> = b_raw.iter().zip(&self.diag).map(|(b, d)| b / d).collect();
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
            self.apply(&x, &mut ax);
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
                control.check()?;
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
                self.apply(&p, &mut v);
                alpha = rho_new / dot(&r_hat, &v);
                sv.par_chunks_mut(ROWS)
                    .zip(r.par_chunks(ROWS))
                    .zip(v.par_chunks(ROWS))
                    .for_each(|((sv, r), v)| {
                        for ((sv, r), v) in sv.iter_mut().zip(r).zip(v) {
                            *sv = r - alpha * v;
                        }
                    });
                self.apply(&sv, &mut t);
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
    /// smaller values). Checks a solution of `solve`, which only bounds the residual as a whole.
    ///
    /// On a plan with long loops an error only shrinks a little with each sweep. So if some sweeps are
    /// not enough, the linear solver looks for what is still missing.
    fn polish(
        &self,
        control: &Control,
        b_raw: &[f64],
        mut x: Vec<f64>,
        floor: f64,
    ) -> Result<Vec<f64>, String> {
        let mut missing = vec![0.0; x.len()];
        for _ in 0..20 {
            for _ in 0..200 {
                control.check()?;
                if self.sweep(b_raw, &mut x, floor) < 1e-9 {
                    return Ok(x);
                }
            }
            self.apply(&x, &mut missing);
            for (s, r) in missing.iter_mut().enumerate() {
                *r = b_raw[s] - *r * self.diag[s];
            }
            let more = self.solve(control, &missing, None, 1e-6, true)?;
            x.iter_mut().zip(more).for_each(|(x, more)| *x += more);
        }
        Err("policy evaluation did not converge (is the policy proper?)".into())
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

impl Mdp {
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
    pub(super) fn evaluate_from(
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
        let control = &*self.control;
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
        let mut x = m.solve(control, &c_vec, x0, tol, polish)?;
        if polish {
            x = m.polish(control, &c_vec, x, 1e-6)?;
        }
        let restarts = enter(&|t| t == start);
        let mut y = m.solve(control, &restarts, y0, tol, polish)?;
        if polish {
            // Errors of y only matter relative to P(success). Smaller ones would take many sweeps
            // on policies with long loops.
            let floor = (100.0 * (1.0 - y[start])).clamp(1e-6, 1e-2);
            y = m.polish(control, &restarts, y, floor)?;
        }
        // P(success before restart) = 1 - y. When it is tiny, 1 - y loses all precision (f32
        // transition probabilities, solver tolerance), so solve for it directly.
        let mut p_success = 1.0 - y[start];
        if p_success < 1e-6f64.max(1e4 * tol) {
            let done = enter(&|t| self.terminal[t]);
            let mut q = m.solve(control, &done, None, TIGHT, polish)?;
            if polish {
                q = m.polish(control, &done, q, 1e-6)?;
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
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two states that lead to each other for 50,000 steps, on average. The sweeps alone would take
    /// about a million rounds to remove an error of their values.
    #[test]
    fn long_loops_are_polished() {
        let stay = 1.0 - 2e-5;
        let m = CycleMatrix {
            row: vec![0, 1, 2],
            col: vec![1, 0],
            val: vec![stay, stay],
            diag: vec![1.0; 2],
        };
        let x = m.polish(&Control::default(), &[1.0, 1.0], vec![49_000.0; 2], 1e-6);
        for x in x.unwrap() {
            assert!((x / 50_000.0 - 1.0).abs() < 1e-6, "{x}");
        }
    }
}
