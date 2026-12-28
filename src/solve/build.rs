//! Finding all item states and the odds of each action.

use super::{Choice, Control, Mdp};
use crate::model::{Action, Dist, Model, State};
use crate::tr;
use rayon::prelude::*;
use rustc_hash::FxHashMap;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::Ordering;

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
}
