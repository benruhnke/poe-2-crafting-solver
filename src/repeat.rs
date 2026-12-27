//! Craft along: one currency again and again until something relevant happens.
//!
//! Between two relevant results only unwanted mods change, and nobody wants to enter each of them.
//! So the uses of a Chaos Orb are followed until the best plan does something else, and the player
//! only says how many it took and what came out.

use crate::craft::{Bench, Item, ItemMod, Kind};
use crate::data::Side;
use crate::model::{ABSENT, Abyss, BAD, GOOD, Op, State};
use rustc_hash::FxHashMap;

/// Fewer uses than this on average are entered one by one.
const MIN_USES: f64 = 2.0;
/// Relative cost up to which another action is nearly as good as the best one.
const CLOSE: f64 = 1.02;
/// Relative cost up to which results count as the same.
const SAME: f64 = 0.01;
const MAX_STATES: usize = 20_000;

#[derive(Clone, Debug)]
pub struct Repeat {
    pub action: usize,
    /// Average number of uses until one of `ends`.
    pub average: f64,
    /// Results after which something else is better, most likely first.
    pub ends: Vec<End>,
    /// What the item can look like before that, for a player who stops early.
    pub going: Vec<End>,
}

#[derive(Clone, Debug)]
pub struct End {
    /// What has changed about the wanted mods.
    pub text: String,
    /// The text is only an example of several changes after which the item is discarded.
    pub mixed: bool,
    /// Number of prefixes and suffixes.
    pub affixes: [usize; 2],
    /// The best action then: index into the recipes. `None` if the item is finished.
    pub next: Option<usize>,
    pub chance: f64,
    /// Average expected cost to finish afterwards.
    pub cost: f64,
    /// Average chance to finish this item instead of giving it up, if the solution knows it.
    pub finish: Option<f64>,
    /// The item, with unnamed mods for the unwanted ones. `None` if it can't be told.
    pub item: Option<Item>,
    /// The new wanted mods.
    pub new: Vec<NewMod>,
}

/// Position in the item, and everything the mod can be.
pub type NewMod = (usize, Vec<ItemMod>);

/// What a player can tell about an item state.
#[derive(Clone, Debug, PartialEq)]
struct Look {
    /// Good and too low tiers for each set of interchangeable targets.
    wanted: Vec<[usize; 2]>,
    /// Unwanted normal mods per side.
    others: [usize; 2],
    /// 0 = none, then a wanted one, unwanted ones per side, desecration-only ones, and the Mark.
    abyss: usize,
    crafted: bool,
    pending: [u8; 2],
}

/// A state on the way, with where the next use leads.
struct Node {
    state: State,
    /// Empty where the repetition ends.
    next: Vec<(usize, f64)>,
}

impl Bench {
    /// `None` if this is not a currency to use repeatedly on this item.
    pub fn repeat(&self, it: &Item, action: usize) -> Option<Repeat> {
        if it.foresight || !matches!(self.recipes[action].action.op, Op::Chaos { .. }) {
            return None;
        }
        let nodes = self.follow(it, action)?;
        let visits = visits(&nodes)?;
        let average = visits.iter().sum();
        if average < MIN_USES {
            return None;
        }
        let mut reached = vec![0.0; nodes.len()];
        for (node, n) in nodes.iter().zip(&visits) {
            node.next.iter().for_each(|(t, p)| reached[*t] += n * p);
        }
        let ended = |i: usize| nodes[i].next.is_empty();
        let list = |ends: bool| {
            let all = (0..nodes.len()).filter(|&i| ended(i) == ends);
            let chance = |i: usize| {
                if ends {
                    reached[i]
                } else {
                    visits[i] / average
                }
            };
            self.ends(it, action, all.map(|i| (&nodes[i].state, chance(i))))
        };
        Some(Repeat {
            action,
            average,
            ends: list(true),
            going: list(false),
        })
    }

    /// Every state that repeated uses can lead to. The first one is that of the item.
    fn follow(&self, it: &Item, action: usize) -> Option<Vec<Node>> {
        let op = &self.recipes[action].action.op;
        let start = self.state(it);
        let advised = self.advice(&start).action == Some(action);
        let go_on = |s: &State| {
            let best = self.advice(s);
            // A player who doesn't follow the plan goes on while that costs hardly more.
            best.action == Some(action)
                || !advised
                    && best.action.is_some()
                    && (self.cost_with(s, action)).is_some_and(|c| c < CLOSE * best.cost)
        };
        let mut index = FxHashMap::from_iter([(start.clone(), 0)]);
        let mut nodes = vec![Node {
            state: start,
            next: vec![],
        }];
        let mut at = 0;
        while at < nodes.len() {
            let state = nodes[at].state.clone();
            // The first use is the player's choice, whatever the plan says.
            if at == 0 || go_on(&state) {
                for (n, p) in self.model.apply(&state, op)? {
                    let i = *index.entry(n.clone()).or_insert_with(|| {
                        nodes.push(Node {
                            state: n,
                            next: vec![],
                        });
                        nodes.len() - 1
                    });
                    nodes[at].next.push((i, p));
                }
            }
            if nodes.len() > MAX_STATES {
                return None;
            }
            at += 1;
        }
        Some(nodes)
    }

    fn ends<'a>(
        &self,
        it: &Item,
        action: usize,
        states: impl Iterator<Item = (&'a State, f64)>,
    ) -> Vec<End> {
        let m = &self.model;
        let start = self.state(it);
        // The most likely states first, so that they give the names.
        let mut states: Vec<(&State, f64)> = states.filter(|x| x.1 > 1e-7).collect();
        states.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut out: Vec<(End, &State)> = Vec::new();
        for (s, p) in states {
            let advice = self.advice(s);
            let finish = self.finish_chance(s);
            let [short, full] = [false, true].map(|low| self.difference_of(&start, s, low));
            let affixes = [Side::Prefix, Side::Suffix].map(|side| m.count(s, side));
            // It doesn't matter why an item is discarded, and a mod at a too low tier often
            // changes nothing.
            let discard = advice.action.is_some_and(|a| self.is_restart(a));
            let same = |e: &End| {
                let cost = e.cost / e.chance;
                let close = (advice.cost - cost).abs() < SAME * cost;
                e.next == advice.action
                    && (discard
                        || e.affixes == affixes && (e.text == full || close && e.text == short))
            };
            match out.iter_mut().find(|x| same(&x.0)) {
                Some((e, _)) => {
                    e.mixed |= discard && e.text != full;
                    e.chance += p;
                    e.cost += p * advice.cost;
                    e.finish = e.finish.zip(finish).map(|(a, b)| a + p * b);
                }
                None => {
                    let end = End {
                        text: full,
                        mixed: false,
                        affixes,
                        next: advice.action,
                        chance: p,
                        cost: p * advice.cost,
                        finish: finish.map(|f| p * f),
                        item: None,
                        new: vec![],
                    };
                    out.push((end, s));
                }
            }
        }
        let mut out: Vec<End> = (out.into_iter())
            .map(|(mut e, s)| {
                e.cost /= e.chance;
                e.finish = e.finish.map(|f| f / e.chance);
                if let Some((item, new)) = self.item_like(it, action, s) {
                    (e.item, e.new) = (Some(item), new);
                }
                e
            })
            .collect();
        out.sort_by(|a, b| b.chance.total_cmp(&a.chance));
        out
    }

    // ----- from a state back to an item -----

    /// Interchangeable targets together, the others alone.
    fn target_sets(&self) -> Vec<Vec<usize>> {
        let all = 0..self.model.targets.len();
        all.filter_map(|i| match self.model.twins(i) {
            Some(set) if set.iter().min() != Some(&i) => None,
            Some(set) => Some(set.to_vec()),
            None => Some(vec![i]),
        })
        .collect()
    }

    fn look(&self, s: &State) -> Look {
        let m = &self.model;
        let wanted = (self.target_sets().iter())
            .map(|set| [GOOD, BAD].map(|x| set.iter().filter(|&&i| s.tgt[i] == x).count()))
            .collect();
        let others = [Side::Prefix, Side::Suffix].map(|side| {
            let classes = (0..m.classes.len()).filter(|&c| m.classes[c].side == side);
            classes.map(|c| s.junk[c] as usize).sum()
        });
        Look {
            wanted,
            others,
            abyss: match m.abyss(s) {
                Abyss::None => 0,
                Abyss::Target(_) => 1,
                Abyss::Class(c) => 2 + m.classes[c].side as usize,
                Abyss::Exclusive(side) | Abyss::ExclusiveFamily(side, _) => 4 + side as usize,
                Abyss::Mark(side) => 6 + side as usize,
            },
            crafted: s.crafted != 0,
            pending: s.pending,
        }
    }

    /// An item in this state that keeps as much of `it` as possible, and its new wanted mods with
    /// everything they can be.
    fn item_like(&self, it: &Item, action: usize, s: &State) -> Option<(Item, Vec<NewMod>)> {
        let goal = self.look(s);
        // Nobody can tell which of the ordinary unwanted mods are still there.
        let special = |m: &ItemMod| {
            let target = self
                .group(m.kind)
                .and_then(|g| self.model.target_of_group(g));
            m.desecrated
                || m.crafted
                || target.is_some()
                || !matches!(m.kind, Kind::Regular { .. } | Kind::Other(_))
        };
        let fixed: Vec<ItemMod> = it.mods.iter().filter(|m| m.fractured).copied().collect();
        let free: Vec<ItemMod> = (it.mods.iter())
            .filter(|m| !m.fractured && special(m))
            .copied()
            .collect();
        let mut subsets: Vec<u32> = (0..1 << free.len()).collect();
        subsets.sort_by_key(|x| std::cmp::Reverse(x.count_ones()));
        subsets.into_iter().find_map(|subset| {
            let mut item = it.clone();
            item.mods = fixed.clone();
            let kept = free.iter().enumerate().filter(|x| subset >> x.0 & 1 == 1);
            item.mods.extend(kept.map(|x| x.1));
            let now = self.look(&self.state(&item));
            let mut new = Vec::new();
            for (k, set) in self.target_sets().iter().enumerate() {
                for (tier, good) in [true, false].into_iter().enumerate() {
                    for _ in now.wanted[k][tier]..goal.wanted[k][tier] {
                        let options = self.can_be(&item, action, set, good, s);
                        item.mods.push(*options.first()?);
                        new.push((item.mods.len() - 1, options));
                    }
                }
            }
            for side in [Side::Prefix, Side::Suffix] {
                for _ in now.others[side as usize]..goal.others[side as usize] {
                    item.mods.push(ItemMod::new(Kind::Other(side.into())));
                }
            }
            (self.look(&self.state(&item)) == goal).then_some((item, new))
        })
    }

    /// The mods of these targets that the action can add, the most likely one in state `s` first.
    fn can_be(
        &self,
        it: &Item,
        action: usize,
        set: &[usize],
        good: bool,
        s: &State,
    ) -> Vec<ItemMod> {
        let m = &self.model;
        let Op::Chaos { filter, .. } = &self.recipes[action].action.op else {
            return vec![];
        };
        let mut out = Vec::new();
        for &i in set {
            let (target, group) = (&m.targets[i], m.targets[i].group);
            if it.mods.iter().any(|x| self.group(x.kind) == Some(group)) {
                continue;
            }
            for (tier, t) in m.pool.groups[group].tiers.iter().enumerate() {
                if (t.level >= target.min_level) == good && m.tier_allowed(group, tier, *filter) {
                    let wanted = if good { GOOD } else { BAD };
                    let bucket = m.target_bucket(i, t.level) as u8;
                    let fits = s.tgt[i] == ABSENT || (s.tgt[i], s.tgt_lvl[i]) == (wanted, bucket);
                    let weight = m.tier_weight(t, *filter);
                    out.push((fits, weight, ItemMod::new(Kind::Regular { group, tier })));
                }
            }
        }
        out.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.total_cmp(&a.1)));
        out.into_iter().map(|x| x.2).collect()
    }
}

/// Average number of uses in every state before the repetition ends.
fn visits(nodes: &[Node]) -> Option<Vec<f64>> {
    let mut visits = vec![0.0; nodes.len()];
    let mut now = vec![0.0; nodes.len()];
    now[0] = 1.0;
    for _ in 0..100_000 {
        let mass: f64 = now.iter().sum();
        let mut next = vec![0.0; nodes.len()];
        for ((node, n), v) in nodes.iter().zip(&now).zip(&mut visits) {
            *v += n;
            let on = node.next.iter().filter(|x| !nodes[x.0].next.is_empty());
            on.for_each(|(t, p)| next[*t] += n * p);
        }
        let left = next.iter().sum::<f64>() / mass;
        // After some uses the mix of states stays the same, and only its size shrinks.
        let change: f64 = (next.iter().zip(&now))
            .map(|(a, b)| (a - left * b).abs())
            .sum();
        if next.iter().sum::<f64>() < 1e-9 {
            return Some(visits);
        }
        if change < 1e-10 * mass {
            if left > 1.0 - 1e-9 {
                return None; // it never ends
            }
            for (v, n) in visits.iter_mut().zip(&next) {
                *v += n / (1.0 - left);
            }
            return Some(visits);
        }
        now = next;
    }
    None
}
