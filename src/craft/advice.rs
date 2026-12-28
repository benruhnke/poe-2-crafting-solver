//! What to do next, and what that costs.

use super::{Bench, Item, ItemMod, ItemRarity, Kind};
use crate::model::{Abyss, BAD, Markable, Op, Rarity, State};
use crate::problem::start_rarity;

/// Advice for an item state.
#[derive(Clone, Debug)]
pub struct Advice {
    /// Expected cost to finish.
    pub cost: f64,
    /// Index into the recipes; `None` if the item is finished.
    pub action: Option<usize>,
    /// False if the state is not part of the solution and was estimated by looking one step ahead.
    pub exact: bool,
}

/// One possible change, for the odds of an action.
#[derive(Clone, Debug)]
pub struct Outcome {
    pub text: String,
    pub chance: f64,
    /// Average expected cost to finish afterwards.
    pub cost: f64,
    /// Share of these results that are best discarded.
    pub discard: f64,
    /// Average chance to finish this item instead of giving it up, if the solution knows it.
    pub finish: Option<f64>,
}

/// See `Bench::worth`.
#[derive(Clone, Copy, Debug)]
pub struct Worth {
    /// Expected cost to finish the item.
    pub cost: f64,
    /// The price below which buying it beats starting from a base of your own.
    pub price: f64,
    /// Does the solution know exactly this item?
    pub exact: bool,
}

impl Bench {
    /// The best next action for an item.
    pub fn advise(&self, it: &Item) -> Advice {
        let s = self.state(it);
        let mut advice = self.advice(&s);
        advice.action = advice.action.map(|a| match self.recipes[a].action.op {
            Op::Forgemark { .. } => self.mark_action(it, &s, a, false).unwrap_or(a),
            _ => self.rename(a, |g| !self.has_group(it, g)),
        });
        advice
    }

    /// Interchangeable targets (fire, cold and lightning resistance) share their states: an item with
    /// fire resistance may be stored as one with cold resistance. So an essence or a flux that adds one of them
    /// has to be swapped for the cheapest one whose group is `free`.
    pub(super) fn rename(&self, action: usize, free: impl Fn(usize) -> bool) -> usize {
        let Some(group) = given_group(&self.recipes[action].action.op) else {
            return action;
        };
        let twins = self
            .model
            .target_of_group(group)
            .and_then(|i| self.model.twins(i));
        let Some(twins) = twins else { return action };
        let same_use = |a: &Op, b: &Op| match (a, b) {
            (Op::Essence { .. }, Op::Essence { .. }) => true,
            (Op::PerfectEssence { side: x, .. }, Op::PerfectEssence { side: y, .. }) => x == y,
            (Op::Flux { .. }, Op::Flux { .. }) => true,
            _ => false,
        };
        (0..self.recipes.len())
            .filter(|&a| same_use(&self.recipes[a].action.op, &self.recipes[action].action.op))
            .filter(|&a| {
                given_group(&self.recipes[a].action.op).is_some_and(|g| {
                    free(g) && twins.iter().any(|&t| self.model.targets[t].group == g)
                })
            })
            .min_by(|&a, &b| {
                self.recipes[a]
                    .action
                    .cost
                    .total_cmp(&self.recipes[b].action.cost)
            })
            .unwrap_or(action)
    }

    /// The solver's name for an action on this item; `None` if the item already has the essence's mod.
    pub(super) fn solver_action(&self, it: &Item, s: &State, action: usize) -> Option<usize> {
        let op = &self.recipes[action].action.op;
        if let Op::Forgemark { .. } = op {
            return self.mark_action(it, s, action, true);
        }
        match given_group(op) {
            Some(g) if self.has_group(it, g) => None,
            Some(_) if other_group(op).is_some_and(|g| self.has_group(it, g)) => None,
            Some(_) => Some(self.rename(action, |g| {
                self.model.target_of_group(g).is_some_and(|i| s.tgt[i] == 0)
            })),
            None => Some(action),
        }
    }

    /// The wanted mod that this one is a low tier of, or that it blocks.
    fn low_tier_of(&self, k: Kind) -> Option<usize> {
        match self.wanted(k) {
            Some(false) => self.model.target_of_group(self.group(k)?),
            Some(true) => None,
            None => self.blocked_targets(k).next(),
        }
    }

    /// The mod that gets the Forgemark of `Op::Forgemark`.
    pub(super) fn marked_mod(&self, it: &Item, on: Markable) -> Option<usize> {
        let desecrated = |m: &ItemMod| m.desecrated || matches!(m.kind, Kind::Special(_));
        it.mods.iter().position(|m| {
            let mark = matches!(m.kind, Kind::Mark(_));
            let low = self.low_tier_of(m.kind);
            let unwanted = low.is_none() && self.wanted(m.kind) != Some(true);
            match on {
                Markable::LowTier(g) => low.is_some() && low == self.model.target_of_group(g),
                Markable::Desecrated => mark || unwanted && desecrated(m),
                Markable::Crafted => !mark && unwanted && m.crafted && !it.rune,
            }
        })
    }

    /// `Op::Forgemark` names one of several interchangeable wanted mods. Find the action for the same mod
    /// under its name in the solver's state (`to_solver`) or on the item. `None` if the item has no
    /// such mod.
    fn mark_action(&self, it: &Item, s: &State, action: usize, to_solver: bool) -> Option<usize> {
        let m = &self.model;
        let Op::Forgemark { on, min_level } = self.recipes[action].action.op else {
            return None;
        };
        let Markable::LowTier(group) = on else {
            return self.marked_mod(it, on).map(|_| action);
        };
        let target = m.target_of_group(group)?;
        let own = [target];
        let twins = m.twins(target).unwrap_or(&own);
        let recipe = |i: usize| {
            let on = Markable::LowTier(m.targets[i].group);
            let same = |op: &Op| matches!(op, Op::Forgemark { on: x, min_level: l } if *x == on && *l == min_level);
            self.recipes.iter().position(|r| same(&r.action.op))
        };
        let on_item = |i: usize| {
            let k = self.marked_mod(it, Markable::LowTier(m.targets[i].group))?;
            let x = &it.mods[k];
            let desecrated = x.desecrated || matches!(x.kind, Kind::Special(_));
            Some((desecrated, x.crafted && !it.rune))
        };
        let in_state = |i: usize| {
            let crafted = s.crafted as usize == i + 1;
            (s.tgt[i] == BAD).then(|| (m.abyss(s) == Abyss::Target(i), crafted))
        };
        // Of interchangeable mods, the desecrated or crafted one is not the same as the others.
        let same = if to_solver {
            let flags = on_item(target)?;
            twins.iter().find(|&&i| in_state(i) == Some(flags))
        } else {
            let flags = in_state(target)?;
            twins.iter().find(|&&i| on_item(i) == Some(flags))
        };
        recipe(*same?)
    }

    pub(crate) fn advice(&self, s: &State) -> Advice {
        if self.model.is_success(s) {
            return Advice {
                cost: 0.0,
                action: None,
                exact: true,
            };
        }
        if let Some((cost, action, exact)) = self.find(s) {
            return Advice {
                cost,
                action,
                exact,
            };
        }
        // Not in the solution (the player left the paths the solver knows): try every action whose
        // results are known. Restart always is.
        let best = (0..self.recipes.len())
            .filter_map(|a| Some((self.cost_with(s, a)?, a)))
            .min_by(|x, y| x.0.total_cmp(&y.0));
        let restart = || {
            let a = self
                .recipes
                .iter()
                .position(|r| matches!(r.action.op, Op::Restart))
                .expect("Restart is always offered");
            (self.solution.from_new_base(), a)
        };
        let best = best.unwrap_or_else(restart);
        Advice {
            cost: best.0,
            action: Some(best.1),
            exact: false,
        }
    }

    /// Cost and best action from the solution, and whether it is for exactly this state.
    ///
    /// The solver assumes that a player who gets nothing useful at the Well of Souls takes a
    /// desecration-only mod. An unwanted normal mod in its place is nearly the same.
    pub(super) fn find(&self, s: &State) -> Option<(f64, Option<usize>, bool)> {
        let m = &self.model;
        if let Some((cost, action)) = self.solution.lookup(m, s) {
            return Some((cost, action, true));
        }
        let n = self.exclusive_instead(s)?;
        self.solution
            .lookup(m, &n)
            .map(|(cost, action)| (cost, action, false))
    }

    fn exclusive_instead(&self, s: &State) -> Option<State> {
        let m = &self.model;
        let Abyss::Class(c) = m.abyss(s) else {
            return None;
        };
        let mut n = s.clone();
        n.junk[c] -= 1;
        n.abyss = m.encode_abyss(Abyss::Exclusive(m.classes[c].side));
        Some(m.project(n))
    }

    /// What it costs to go on with this item, and what that makes it worth.
    pub fn worth(&self, it: &Item) -> Worth {
        let a = self.advise(it);
        let price = self.solution.from_new_base() - a.cost;
        Worth {
            cost: a.cost,
            price: price.max(0.0),
            exact: a.exact,
        }
    }

    /// How the base is found. If it is never Normal, a Normal item stands for the next one to buy.
    pub fn start_rarity(&self) -> ItemRarity {
        match start_rarity(self.recipes.iter().map(|r| r.action.name.as_str())) {
            Rarity::Normal => ItemRarity::Normal,
            Rarity::Magic => ItemRarity::Magic,
            Rarity::Rare => ItemRarity::Rare,
        }
    }

    pub fn is_restart(&self, action: usize) -> bool {
        matches!(self.recipes[action].action.op, Op::Restart)
    }

    /// Chance to finish this item instead of giving it up, with the best plan. `None` if the
    /// solution doesn't say, which is so for old files.
    pub fn chance(&self, it: &Item) -> Option<f64> {
        self.finish_chance(&self.state(it))
    }

    pub(crate) fn finish_chance(&self, s: &State) -> Option<f64> {
        let known = |s: &State| {
            if self.model.is_success(s) {
                return Some(1.0);
            }
            let finish = |s: &State| self.solution.finish(&self.model, s);
            finish(s).or_else(|| finish(&self.exclusive_instead(s)?))
        };
        known(s).or_else(|| {
            // As in `advice`: one step ahead.
            let action = self.advice(s).action?;
            if self.is_restart(action) {
                return Some(0.0);
            }
            let next = self.model.apply(s, &self.recipes[action].action.op)?;
            next.iter().map(|(n, p)| Some(p * known(n)?)).sum()
        })
    }

    pub(super) fn known_cost(&self, s: &State) -> Option<f64> {
        if self.model.is_success(s) {
            Some(0.0)
        } else {
            self.find(s).map(|x| x.0)
        }
    }

    /// Expected cost to finish if this action is used now and the best plan is followed afterwards.
    /// `None` if the action can't be used, or leads to unknown states.
    pub(crate) fn cost_with(&self, s: &State, action: usize) -> Option<f64> {
        let a = &self.recipes[action].action;
        if matches!(a.op, Op::Lock) {
            return self.lock_cost(s);
        }
        if self.is_restart(action) {
            self.model.apply(s, &a.op)?;
            return Some(self.solution.from_new_base());
        }
        let mut cost = a.cost;
        for (n, p) in self.model.apply(s, &a.op)? {
            cost += p * self.known_cost(&n)?;
        }
        Some(cost)
    }

    /// Every action that can be used now with its expected cost to finish, cheapest first.
    pub fn alternatives(&self, it: &Item) -> Vec<(usize, f64)> {
        let s = self.state(it);
        let cost = |a: usize| {
            match self.recipes[a].action.op {
                // A second Lock does not change the result.
                Op::Lock if it.foresight => return None,
                Op::ClearForesight if it.foresight => {
                    return Some(self.recipes[a].action.cost + self.known_cost(&s)?);
                }
                _ => {}
            }
            let known_as = self.solver_action(it, &s, a)?;
            Some(
                self.cost_with(&s, known_as)? - self.recipes[known_as].action.cost
                    + self.recipes[a].action.cost,
            )
        };
        let mut v: Vec<(usize, f64)> = (0..self.recipes.len())
            .filter_map(|a| Some((a, cost(a)?)))
            .collect();
        v.sort_by(|a, b| a.1.total_cmp(&b.1));
        v
    }

    /// Odds of an action, grouped by what happens to the wanted mods. Most likely first.
    pub fn outcomes(&self, it: &Item, action: usize) -> Vec<Outcome> {
        let s = &self.state(it);
        let dist = self.kernel(it, action).unwrap_or_default();
        let mut out: Vec<Outcome> = Vec::new();
        for (n, p) in dist.into_iter().filter(|x| x.1 > 1e-7) {
            let text = self.difference(s, &n);
            let mut next = self.advice(&n);
            if self.is_restart(action) {
                next.cost = self.solution.from_new_base() - self.solution.next_base();
            }
            let finish = self.finish_chance(&n);
            let discard = if next.action.is_some_and(|a| self.is_restart(a)) {
                p
            } else {
                0.0
            };
            match out.iter_mut().find(|o| o.text == text) {
                Some(o) => {
                    o.cost += p * next.cost;
                    o.chance += p;
                    o.discard += discard;
                    o.finish = o.finish.zip(finish).map(|(a, b)| a + p * b);
                }
                None => out.push(Outcome {
                    text,
                    chance: p,
                    cost: p * next.cost,
                    discard,
                    finish: finish.map(|f| p * f),
                }),
            }
        }
        for o in &mut out {
            o.cost /= o.chance;
            o.discard /= o.chance;
            o.finish = o.finish.map(|f| f / o.chance);
        }
        out.sort_by(|a, b| b.chance.total_cmp(&a.chance));
        out
    }

    pub(super) fn advice_cost(&self, s: &State) -> Option<f64> {
        self.known_cost(s).or_else(|| Some(self.advice(s).cost))
    }
}

/// The group of the mod that an essence or a flux gives.
fn given_group(op: &Op) -> Option<usize> {
    match op {
        Op::Essence { group, .. } | Op::PerfectEssence { group, .. } => Some(*group),
        Op::Flux { conversions, .. } => conversions.first().map(|c| c.to),
        _ => None,
    }
}

/// The other mod that a liquid emotion may give instead.
pub(super) fn other_group(op: &Op) -> Option<usize> {
    match op {
        Op::PerfectEssence { or, .. } => *or,
        _ => None,
    }
}
