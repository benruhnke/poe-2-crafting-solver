//! Craft along: a concrete item that follows a solution step by step.
//!
//! The solver works with item states that merge mods into classes ("junk prefix", "bad tier"). Here
//! the item keeps its real mods. `Bench::state` maps it to the solver's state, and `Bench::step`
//! asks for what the game did (which mod left, which one came), one mod at a time.

use crate::data::{Group, Side, Source};
use crate::lock::{self, LockRule, can_foresee};
use crate::model::{
    ABSENT, ALDUR_RUNE, Abyss, Action, BAD, Dist, Fractured, GOOD, LevelFilter, MARK_GRADES,
    Markable, Model, Op, POOL_RUNE, Rarity, SUFFIX_RUNE, State, TWO_CRAFTED,
};
use crate::problem::{ItemClass, Line, Recipe, group_label, start_rarity};
use crate::solution::Solution;
use crate::tr;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// Normal mod: group and tier index of the class's pool.
    Regular { group: usize, tier: usize },
    /// Some unwanted normal mod; the player did not say which.
    Other(SideRef),
    /// Desecration-only mod: index into `ItemClass::exclusives`.
    Special(usize),
    /// Mark of the Abyssal Lord.
    Mark(SideRef),
    /// A Forgemark that waits for the reforge, and its grade: index into `MARK_GRADES`.
    Forgemark(SideRef, usize),
}

/// `Side` for saved items.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SideRef {
    Prefix,
    Suffix,
}

impl From<Side> for SideRef {
    fn from(s: Side) -> Self {
        if s == Side::Prefix {
            SideRef::Prefix
        } else {
            SideRef::Suffix
        }
    }
}
impl From<SideRef> for Side {
    fn from(s: SideRef) -> Self {
        if s == SideRef::Prefix {
            Side::Prefix
        } else {
            Side::Suffix
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemMod {
    pub kind: Kind,
    pub fractured: bool,
    pub desecrated: bool,
    pub crafted: bool,
}

impl ItemMod {
    pub fn new(kind: Kind) -> Self {
        ItemMod {
            kind,
            fractured: false,
            desecrated: false,
            crafted: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemRarity {
    Normal,
    Magic,
    Rare,
}

impl From<ItemRarity> for Rarity {
    fn from(r: ItemRarity) -> Rarity {
        match r {
            ItemRarity::Normal => Rarity::Normal,
            ItemRarity::Magic => Rarity::Magic,
            ItemRarity::Rare => Rarity::Rare,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub rarity: ItemRarity,
    pub mods: Vec<ItemMod>,
    /// Astrid's Creativity is socketed.
    pub rune: bool,
    /// It foresees the result of the next currency (Hinekora's Lock).
    #[serde(default)]
    pub foresight: bool,
    /// Other runes, as in `State::runes`.
    #[serde(default)]
    pub runes: u8,
}

impl Item {
    pub fn base() -> Self {
        Item {
            rarity: ItemRarity::Normal,
            mods: Vec::new(),
            rune: false,
            foresight: false,
            runes: 0,
        }
    }
}

/// What the player has said so far about the result of the current action.
#[derive(Clone, Debug, Default)]
pub struct Answers {
    /// Indices into `Item::mods`: removed, marked or fractured, depending on the action.
    pub picked: Vec<usize>,
    pub added: Vec<ItemMod>,
}

/// The next thing to ask the player.
#[derive(Clone, Debug)]
pub enum Step {
    /// Click one of these mods (indices into `Item::mods`).
    Pick {
        question: String,
        from: Vec<usize>,
    },
    /// Choose the mod that appeared.
    Add {
        question: String,
        options: Vec<Candidate>,
        reveal: Option<Reveal>,
    },
    Done(Item),
}

/// Advice for the Well of Souls.
#[derive(Clone, Debug)]
pub struct Reveal {
    /// With Abyssal Echoes: use the reroll if the best option costs more than this to finish from,
    /// for a prefix and a suffix.
    pub reroll_above: [Option<f64>; 2],
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub new: ItemMod,
    /// Chance of exactly this mod. `None` at the Well of Souls, where the player chooses.
    pub chance: Option<f64>,
}

/// A mod that will be added.
struct Slot {
    side: Option<Side>,
    filter: LevelFilter,
    /// Reveal at the Well of Souls, with the Lich of the omen.
    reveal: Option<Option<usize>>,
    fractured: bool,
    /// For a Bloodmark: the groups it can become.
    bloodmark: Vec<usize>,
}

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

/// A Magic item to buy instead of starting from a Normal base. See `Bench::magic_starts`.
#[derive(Clone, Debug)]
pub struct MagicStart {
    /// The wanted mods it has. "or" joins equally good ones.
    pub mods: Vec<String>,
    /// Highest price at which it is worth buying, without any other mod.
    pub price: f64,
    /// The same with one unwanted mod, for items with one wanted mod.
    pub price_with_unwanted: Option<f64>,
    /// The item without any other mod, at the lowest good tiers.
    pub item: Item,
    /// For each of its mods, the equally good ones.
    pub alternatives: Vec<Vec<Kind>>,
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

/// What a Rare item with one fractured, wanted mod is worth. See `Bench::fractured_starts`.
#[derive(Clone, Debug)]
pub struct FracturedStart {
    /// The fractured mod. "or" joins equally good ones.
    pub fractured: String,
    /// Without other mods, then with 3 unwanted ones, then with all affix slots taken.
    pub offers: Vec<Offer>,
    /// The item without other mods, at the lowest good tier.
    pub item: Item,
    /// The equally good mods.
    pub alternatives: Vec<Kind>,
}

#[derive(Clone, Debug)]
pub struct Offer {
    /// Number of unwanted mods.
    pub unwanted: usize,
    /// Highest price at which it is worth buying. For unwanted mods, with the worst split into
    /// prefixes and suffixes.
    pub price: f64,
    /// What the best plan does first with that item: index into the recipes.
    pub action: usize,
}

/// A wanted mod of an item to buy: names, target, the lowest good tier, its line, and the kinds of
/// mod that belong to the names.
type Startable<'a> = (Vec<String>, usize, ItemMod, &'a Line, Vec<Kind>);

/// An item class, a solution, and its model: everything needed to craft along.
#[derive(Clone)]
pub struct Bench {
    pub class: Arc<ItemClass>,
    pub model: Arc<Model>,
    pub recipes: Arc<Vec<Recipe>>,
    pub solution: Arc<Solution>,
}

impl Bench {
    pub fn side(&self, k: Kind) -> Side {
        match k {
            Kind::Regular { group, .. } => self.model.pool.groups[group].side,
            Kind::Other(s) | Kind::Mark(s) | Kind::Forgemark(s, _) => s.into(),
            Kind::Special(i) => self.class.exclusives[i].side,
        }
    }

    pub fn count(&self, it: &Item, side: Side) -> usize {
        it.mods.iter().filter(|m| self.side(m.kind) == side).count()
    }

    /// Affix slots on a side of an item with these runes (see `Item::runes`) and mods.
    pub fn capacity(&self, rarity: ItemRarity, side: Side, runes: u8, mods: &[ItemMod]) -> usize {
        let groups = mods.iter().filter_map(|m| self.group_data(m.kind));
        let more: usize = groups.map(|g| g.more_affixes[side as usize]).sum();
        self.model.capacity_with(rarity.into(), side, runes) + more
    }

    fn room(&self, it: &Item, side: Side) -> usize {
        self.capacity(it.rarity, side, it.runes, &it.mods)
            .saturating_sub(self.count(it, side))
    }

    /// Add unwanted mods, each on the side with more room.
    pub fn add_unwanted(&self, it: &mut Item, count: usize) {
        for _ in 0..count {
            let [p, s] = [Side::Prefix, Side::Suffix].map(|side| self.room(it, side));
            let side = if p > s { Side::Prefix } else { Side::Suffix };
            if p.max(s) > 0 {
                it.mods.push(ItemMod::new(Kind::Other(side.into())));
            }
        }
    }

    /// Group of a mod in the pool, if it is known.
    pub fn group(&self, k: Kind) -> Option<usize> {
        match k {
            Kind::Regular { group, .. } => Some(group),
            Kind::Special(i) => Some(self.class.exclusive_groups[i]),
            Kind::Other(_) | Kind::Mark(_) | Kind::Forgemark(..) => None,
        }
    }

    pub fn group_data(&self, k: Kind) -> Option<&Group> {
        self.group(k).map(|g| &self.class.pool.groups[g])
    }

    /// Is this mod a wanted one? `Some(true)` at a good tier, `Some(false)` at a lower one.
    pub fn wanted(&self, k: Kind) -> Option<bool> {
        let target = self.model.target_of_group(self.group(k)?)?;
        // A resistance that only a flux can use is not wanted as it is.
        (!self.model.is_helper(target)).then(|| self.good_tier(k, target).0)
    }

    /// Wanted regular mods that can't join this unwanted one, because they share a family.
    fn blocked_targets(&self, k: Kind) -> impl Iterator<Item = usize> {
        let (m, side) = (&self.model, self.side(k));
        let families = match self.group_data(k) {
            Some(g) if self.wanted(k).is_none() => &g.families[..],
            _ => &[],
        };
        (0..m.targets.len()).filter(move |&i| {
            let g = &m.pool.groups[m.targets[i].group];
            g.source == Source::Normal
                && g.side == side
                && !m.is_helper(i)
                && g.shares_family(families)
        })
    }

    /// Is this an unwanted mod that has to go before a wanted one can be added?
    pub fn blocks(&self, k: Kind) -> bool {
        self.blocked_targets(k).next().is_some()
    }

    /// Is this mod of a target at a good tier, and in which level bucket is it?
    fn good_tier(&self, k: Kind, target: usize) -> (bool, u8) {
        let t = &self.model.targets[target];
        let tier = match k {
            Kind::Regular { tier, .. } => tier,
            _ => 0,
        };
        let level = self.model.pool.groups[t.group].tiers[tier].level;
        (
            level >= t.min_level,
            self.model.target_bucket(target, level) as u8,
        )
    }

    /// The solver's state for a concrete item.
    pub fn state(&self, it: &Item) -> State {
        let m = &self.model;
        let mut s = m.start();
        s.rarity = it.rarity.into();
        s.runes = it.runes;
        if it.runes & ALDUR_RUNE != 0 {
            s.runes = ALDUR_RUNE;
            return s; // finished, as in `Op::AldurRune`
        }
        let nt = m.targets.len();
        // Code of each fractured mod: target index, or number of targets + class.
        let mut fractured = Vec::new();
        let mut place = |s: &mut State,
                         x: &ItemMod,
                         target: Option<(usize, (bool, u8))>,
                         class: Option<usize>| {
            let code = match (target, class) {
                (Some((i, (good, bucket))), _) => {
                    s.tgt[i] = if good { GOOD } else { BAD };
                    s.tgt_lvl[i] = bucket;
                    i
                }
                (None, Some(c)) => {
                    s.junk[c] += 1;
                    if !x.fractured && !x.desecrated {
                        s.hist[m.classes[c].side as usize] += 1;
                    }
                    nt + c
                }
                (None, None) => return,
            };
            if x.fractured {
                fractured.push(code);
            }
            if x.desecrated || matches!(x.kind, Kind::Special(_)) {
                s.abyss = m.encode_abyss(if code < nt {
                    Abyss::Target(code)
                } else {
                    Abyss::Class(code - nt)
                });
            }
            if x.crafted {
                s.crafted = code as u8 + 1;
            }
        };
        for x in &it.mods {
            if let Some(group) = self.group(x.kind) {
                let target = m
                    .target_of_group(group)
                    .map(|i| (i, self.good_tier(x.kind, i)));
                place(&mut s, x, target, m.class_of_group(group));
            }
        }
        for x in &it.mods {
            // An unnamed mod, or an unwanted one from outside the normal pool, counts as one of the most common kind that still fits.
            let unwanted =
                |g: usize| m.target_of_group(g).is_none() && m.class_of_group(g).is_none();
            if matches!(x.kind, Kind::Other(_))
                || matches!(x.kind, Kind::Regular { group, .. } if unwanted(group))
            {
                // If it blocks a wanted mod, it is the same as that one at a too low tier.
                if let Some(i) = self.blocked_targets(x.kind).find(|&i| s.tgt[i] == ABSENT) {
                    let lowest = m.pool.groups[m.targets[i].group].tiers[0].level;
                    let tier = (false, m.target_bucket(i, lowest) as u8);
                    place(&mut s, x, Some((i, tier)), None);
                    continue;
                }
                let side = self.side(x.kind);
                let fits = |c: &usize| {
                    m.classes[*c].side == side && (s.junk[*c] as usize) < m.classes[*c].groups.len()
                };
                let weight = |c: usize| m.class_mark_weight(c) * m.classes[c].groups.len() as f64;
                let class = (0..m.classes.len())
                    .filter(fits)
                    .max_by(|&a, &b| weight(a).total_cmp(&weight(b)));
                place(&mut s, x, None, class);
            }
        }
        match fractured[..] {
            [] => {}
            [one] => {
                s.frac = m.encode_fractured(if one < nt {
                    Fractured::Target(one)
                } else {
                    Fractured::Class(one - nt)
                })
            }
            _ => {
                s.locked = std::iter::repeat_n(0, nt + m.classes.len()).collect();
                fractured.iter().for_each(|&c| s.locked[c] += 1);
            }
        }
        for x in &it.mods {
            match x.kind {
                Kind::Forgemark(side, grade) => {
                    s.add_mark(side.into(), grade);
                }
                Kind::Mark(side) => s.abyss = m.encode_abyss(Abyss::Mark(side.into())),
                Kind::Special(i)
                    if self
                        .group(x.kind)
                        .and_then(|g| m.target_of_group(g))
                        .is_none() =>
                {
                    let e = &self.class.exclusives[i];
                    let shared = |g: &usize| m.pool.groups[*g].shares_family(&e.families);
                    // The largest one: "Strength and Dexterity" is not the same as "Strength".
                    let clash = (0..m.clashes.len())
                        .filter(|&k| {
                            let c = &m.clashes[k];
                            c.side == e.side && c.groups.iter().all(shared)
                        })
                        .max_by_key(|&k| m.clashes[k].groups.len());
                    s.abyss = m.encode_abyss(clash.map_or(Abyss::Exclusive(e.side), |k| {
                        Abyss::ExclusiveFamily(e.side, k)
                    }));
                }
                _ => {}
            }
        }
        if it.rune {
            s.crafted = TWO_CRAFTED;
        }
        m.project(s)
    }

    // ----- advice -----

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

    fn has_group(&self, it: &Item, g: usize) -> bool {
        it.mods
            .iter()
            .any(|m| matches!(m.kind, Kind::Regular { group, .. } if group == g))
    }

    /// Interchangeable targets (fire, cold and lightning resistance) share their states: an item with
    /// fire resistance may be stored as one with cold resistance. So an essence or a flux that adds one of them
    /// has to be swapped for the cheapest one whose group is `free`.
    fn rename(&self, action: usize, free: impl Fn(usize) -> bool) -> usize {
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
    fn solver_action(&self, it: &Item, s: &State, action: usize) -> Option<usize> {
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
    fn marked_mod(&self, it: &Item, on: Markable) -> Option<usize> {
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
    fn find(&self, s: &State) -> Option<(f64, Option<usize>, bool)> {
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

    /// Every Magic item with only wanted mods, as many as it has room for, and the price below which buying it
    /// beats starting from the usual base. Most valuable first.
    ///
    /// That price is the cost of starting over minus the cost to finish the Magic item. It is
    /// exact: at this price both starts cost the same, so having the offer changes no other choice.
    pub fn magic_starts(&self) -> Vec<MagicStart> {
        if self.start_rarity() == ItemRarity::Rare {
            return Vec::new();
        }
        let m = &self.model;
        let fresh = self.solution.from_new_base();
        let wanted = self.startable(|s| s == Source::Normal);
        // Every combination that fits on a Magic item, built up one mod at a time.
        let mut combinations: Vec<Vec<usize>> = vec![vec![]];
        for (i, new) in wanted.iter().enumerate() {
            let mut more = Vec::new();
            for c in &combinations {
                let clash = c.iter().any(|&k| {
                    let groups = self.group_data(wanted[k].2.kind);
                    let group = groups.zip(self.group_data(new.2.kind));
                    group.is_some_and(|(x, y)| x.shares_family(&y.families))
                });
                // Of alternatives for the same place only `count` are of use.
                let same_line = c.iter().filter(|&&k| std::ptr::eq(wanted[k].3, new.3));
                let side = self.side(new.2.kind);
                let same_side = c.iter().filter(|&&k| self.side(wanted[k].2.kind) == side);
                if !clash
                    && same_line.count() < new.3.count
                    && same_side.count() < self.capacity(ItemRarity::Magic, side, 0, &[])
                {
                    more.push([&c[..], &[i]].concat());
                }
            }
            combinations.extend(more);
        }
        let mut out = Vec::new();
        for c in combinations.iter().filter(|c| !c.is_empty()) {
            let item = Item {
                rarity: ItemRarity::Magic,
                mods: c.iter().map(|&k| wanted[k].2).collect(),
                ..Item::base()
            };
            let Some(cost) = self.known_cost(&self.state(&item)) else {
                continue;
            };
            let spoiled = match c[..] {
                [k] => m.magic_with_unwanted(wanted[k].1),
                _ => None,
            };
            let spoiled = spoiled.and_then(|dist| {
                let costs = dist.iter().map(|(s, p)| Some(p * self.known_cost(s)?));
                costs.sum::<Option<f64>>()
            });
            out.push(MagicStart {
                mods: c
                    .iter()
                    .map(|&k| wanted[k].0.join(tr!("common.or")))
                    .collect(),
                price: fresh - cost,
                price_with_unwanted: spoiled.map(|cost| fresh - cost),
                item,
                alternatives: c.iter().map(|&k| wanted[k].4.clone()).collect(),
            });
        }
        out.sort_by(|a, b| b.price.total_cmp(&a.price));
        out
    }

    /// The wanted mods from these sources, prefixes first. Interchangeable ones share a row.
    fn startable(&self, sources: impl Fn(Source) -> bool) -> Vec<Startable<'_>> {
        let m = &self.model;
        let mut wanted: Vec<Startable> = Vec::new();
        let lines = self.solution.header.problem.lines.iter();
        for (line, w) in lines.flat_map(|l| l.mods.iter().map(move |w| (l, w))) {
            let Ok(group) = self.class.pool.group_index(&w.group) else {
                continue;
            };
            let g = &self.class.pool.groups[group];
            let tier = g.tiers.iter().position(|t| t.level >= w.min_level);
            let (true, Some(tier), Some(target)) =
                (sources(g.source), tier, m.target_of_group(group))
            else {
                continue;
            };
            let n = g.tiers.len() - tier;
            let mut name = group_label(g);
            if !self.class.is_jewel() {
                name += &format!(" T{n}{}", if n > 1 { "+" } else { "" });
            }
            let twins = m.twins(target).unwrap_or_default();
            let kind = Kind::Regular { group, tier };
            match wanted.iter_mut().find(|x| twins.contains(&x.1)) {
                Some(x) => {
                    x.0.push(name);
                    x.4.push(kind);
                }
                None => {
                    let names = vec![name];
                    wanted.push((names, target, ItemMod::new(kind), line, vec![kind]));
                }
            }
        }
        wanted.sort_by_key(|x| self.side(x.2.kind) == Side::Suffix);
        wanted
    }

    /// For every wanted mod, what a Rare item is worth on which it is fractured: the price below
    /// which buying it beats starting from a base of your own. Most valuable first.
    ///
    /// The price is computed as in `magic_starts`. The cost to finish the item contains whatever the
    /// best plan does about its unwanted mods, so nothing has to be assumed about cleaning it.
    pub fn fractured_starts(&self) -> Vec<FracturedStart> {
        let m = &self.model;
        let fresh = self.solution.from_new_base();
        let room: usize = m.options.max_affixes.iter().sum();
        // A Fracturing Orb needs 4 mods, so an item has 3 others unless somebody removed them.
        let mut unwanted = vec![0, 3, room - 1];
        unwanted.dedup();
        let mut out = Vec::new();
        for x in self.startable(|s| matches!(s, Source::Normal | Source::Bloodforged)) {
            let offer = |&n: &usize| {
                // Whatever sides the unwanted mods are on, the item is worth at least this.
                let mut worst: Option<(f64, State)> = None;
                for prefixes in 0..=n {
                    let Some(d) = m.fractured_start(x.1, [prefixes, n - prefixes]) else {
                        continue;
                    };
                    let mut cost = 0.0;
                    for (s, p) in &d {
                        cost += p * self.known_cost(s)?;
                    }
                    if worst.as_ref().is_none_or(|w| cost > w.0) {
                        let likely = d.into_iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
                        worst = Some((cost, likely.0));
                    }
                }
                let (cost, state) = worst?;
                let action = self.find(&state)?.1?; // none if it is already finished
                let action = self.rename(action, |g| {
                    m.target_of_group(g).is_some_and(|i| state.tgt[i] == 0)
                });
                Some(Offer {
                    unwanted: n,
                    price: fresh - cost,
                    action,
                })
            };
            let offers: Option<Vec<Offer>> = unwanted.iter().map(offer).collect();
            if let Some(offers) = offers {
                out.push(FracturedStart {
                    fractured: x.0.join(tr!("common.or")),
                    offers,
                    item: Item {
                        rarity: ItemRarity::Rare,
                        mods: vec![ItemMod {
                            fractured: true,
                            ..x.2
                        }],
                        ..Item::base()
                    },
                    alternatives: x.4,
                });
            }
        }
        out.sort_by(|a, b| b.offers[0].price.total_cmp(&a.offers[0].price));
        out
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

    fn known_cost(&self, s: &State) -> Option<f64> {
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

    fn difference(&self, a: &State, b: &State) -> String {
        self.difference_of(a, b, true)
    }

    /// With or without wanted mods at too low tiers.
    pub(crate) fn difference_of(&self, a: &State, b: &State, low_tiers: bool) -> String {
        let m = &self.model;
        if m.is_success(b) {
            return tr!("change.finished").into();
        }
        if b.rarity == Rarity::Normal {
            return tr!("change.fresh_base").into();
        }
        if m.is_dead(b) {
            return tr!("change.spoiled").into();
        }
        // Interchangeable targets may swap places, so compare labels and tiers as a list.
        let list = |s: &State| -> Vec<String> {
            (0..m.targets.len())
                .filter(|&i| s.tgt[i] == GOOD || low_tiers && s.tgt[i] == BAD)
                .map(|i| {
                    format!(
                        "{}{}",
                        if s.tgt[i] == GOOD {
                            ""
                        } else {
                            tr!("change.low_tier")
                        },
                        self.target_name(i)
                    )
                })
                .collect()
        };
        let (before, after) = (list(a), list(b));
        let minus = |x: &[String], y: &[String]| -> Vec<String> {
            let mut rest = y.to_vec();
            x.iter()
                .filter(|t| {
                    rest.iter()
                        .position(|r| r == *t)
                        .map(|i| rest.remove(i))
                        .is_none()
                })
                .cloned()
                .collect()
        };
        let mut parts: Vec<String> = minus(&after, &before)
            .iter()
            .map(|t| tr!("change.added", mod = t))
            .collect();
        parts.extend(
            minus(&before, &after)
                .iter()
                .map(|t| tr!("change.removed", mod = t)),
        );
        for i in (0..m.targets.len())
            .filter(|&i| b.tgt[i] == GOOD && m.target_locked(b, i) && !m.target_locked(a, i))
        {
            parts.push(tr!("change.fractured", mod = self.target_name(i)));
        }
        if matches!(m.abyss(b), Abyss::Mark(_)) && m.abyss(a) != m.abyss(b) {
            let Abyss::Mark(side) = m.abyss(b) else {
                unreachable!()
            };
            parts.push(tr!("change.mark", side = side_name(side)));
        }
        if [Side::Prefix, Side::Suffix]
            .iter()
            .any(|&x| b.marks_on(x) > a.marks_on(x))
        {
            parts.push(tr!("change.forgemark").into());
        }
        if a.runes != b.runes || a.crafted != b.crafted && b.crafted == TWO_CRAFTED {
            parts.push(tr!("change.rune").into());
        }
        if parts.is_empty() {
            tr!("change.only_unwanted").into()
        } else {
            parts.join(", ")
        }
    }

    /// Label of a target; interchangeable ones share "A / B / C".
    fn target_name(&self, i: usize) -> String {
        match self.model.twins(i) {
            Some(set) => set
                .iter()
                .map(|&k| self.model.targets[k].label.as_str())
                .collect::<Vec<_>>()
                .join(" / "),
            None => self.model.targets[i].label.clone(),
        }
    }

    // ----- Hinekora's Lock -----

    fn lock_rule(&self) -> Option<LockRule> {
        let actions: Vec<Action> = self.recipes.iter().map(|r| r.action.clone()).collect();
        LockRule::new(&actions)
    }

    /// Expected cost to finish with a Lock now.
    fn lock_cost(&self, s: &State) -> Option<f64> {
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

    // ----- recording what happened -----

    /// Can the action be used on this item?
    pub fn usable(&self, it: &Item, action: usize) -> bool {
        self.kernel(it, action).is_some()
    }

    /// Possible states after an action, or `None` if it can't be used on this item.
    pub fn kernel(&self, it: &Item, action: usize) -> Option<Dist> {
        let s = self.state(it);
        self.model.apply(
            &s,
            &self.recipes[self.solver_action(it, &s, action)?].action.op,
        )
    }

    /// The next question about the result of `action`, or the new item.
    pub fn step(&self, it: &Item, action: usize, ans: &Answers) -> Step {
        let op = &self.recipes[action].action.op;
        // 1. Mods that leave (or get fractured).
        if let Some((question, from)) = self.pick_step(it, op, &ans.picked) {
            return Step::Pick { question, from };
        }
        let mut cur = it.clone();
        cur.foresight = matches!(op, Op::Lock);
        match op {
            Op::Lock | Op::ClearForesight => return Step::Done(cur),
            Op::Restart => return Step::Done(Item::base()),
            Op::CraftedRune => {
                cur.rune = true;
                return Step::Done(cur);
            }
            Op::PoolRune | Op::SuffixRune | Op::AldurRune => {
                cur.runes |= match op {
                    Op::PoolRune => POOL_RUNE,
                    Op::SuffixRune => SUFFIX_RUNE,
                    _ => ALDUR_RUNE,
                };
                return Step::Done(cur);
            }
            Op::Flux { conversions, .. } => {
                let changed = &mut cur.mods[ans.picked[0]];
                let from = match changed.kind {
                    Kind::Regular { group, tier } => Some((group, tier)),
                    kind => self.group(kind).map(|group| (group, 0)),
                };
                let (group, tier) = from.expect("only these can be picked");
                let c = conversions.iter().find(|c| c.from == group);
                let c = c.expect("only these can be picked");
                changed.kind = Kind::Regular {
                    group: c.to,
                    tier: c.tiers[tier],
                };
                return Step::Done(cur);
            }
            Op::Fracture => {
                cur.mods[ans.picked[0]].fractured = true;
                return Step::Done(cur);
            }
            Op::Forgemark { on, min_level } => {
                let grade = MARK_GRADES.iter().position(|x| x == min_level);
                if let Some((i, grade)) = self.marked_mod(it, *on).zip(grade) {
                    let side = self.side(it.mods[i].kind).into();
                    cur.mods[i] = ItemMod::new(Kind::Forgemark(side, grade));
                }
                return Step::Done(cur);
            }
            Op::Transmute(_) => cur.rarity = ItemRarity::Magic,
            Op::Regal(_) | Op::Essence { .. } => cur.rarity = ItemRarity::Rare,
            Op::Alchemy => {
                cur.rarity = ItemRarity::Rare;
                cur.mods.retain(|m| m.fractured);
            }
            _ => {}
        }
        let marked: [usize; 2] = [Side::Prefix, Side::Suffix].map(|s| {
            ans.picked
                .iter()
                .filter(|&&i| self.side(it.mods[i].kind) == s)
                .count()
        });
        let full = self.room(it, Side::Prefix) + self.room(it, Side::Suffix) == 0;
        let mark = it
            .mods
            .iter()
            .find(|m| matches!(m.kind, Kind::Mark(_)))
            .map(|m| self.side(m.kind));
        let mut gone = ans.picked.clone();
        // The reforge also reveals the Forgemarks that are on the item already.
        let mut waiting: Vec<(Side, usize)> = Vec::new();
        if let Op::Reforge { .. } = op {
            for (i, m) in it.mods.iter().enumerate() {
                if let Kind::Forgemark(side, grade) = m.kind {
                    waiting.push((side.into(), grade));
                    gone.push(i);
                }
            }
            waiting.sort_by_key(|x| x.1);
        }
        gone.sort_unstable();
        for &i in gone.iter().rev() {
            cur.mods.remove(i);
        }
        let desecrate = matches!(op, Op::Desecrate { .. });
        if desecrate {
            cur.mods.retain(|m| !matches!(m.kind, Kind::Mark(_)));
        }
        // 2. Mods that are certain, or one of two.
        if let Op::Essence { group, level } | Op::PerfectEssence { group, level, .. } = op {
            let crafted = |group: usize| {
                let g = &self.class.pool.groups[group];
                let tier = g.tiers.iter().position(|t| t.level == *level);
                let tier = tier.expect("essences are matched to a tier");
                ItemMod {
                    crafted: true,
                    fractured: g.always_fractured(),
                    ..ItemMod::new(Kind::Regular { group, tier })
                }
            };
            let mut options = vec![crafted(*group)];
            if let Some(other) = other_group(op) {
                options.push(crafted(other));
                options.retain(|m| self.room(&cur, self.side(m.kind)) > 0);
            }
            let chosen = ans.added.first().copied();
            let Some(new) = chosen.or_else(|| (options.len() == 1).then(|| options[0])) else {
                let chance = Some(1.0 / options.len() as f64);
                let options = options.into_iter();
                return Step::Add {
                    question: tr!("question.which_added").into(),
                    options: options.map(|new| Candidate { new, chance }).collect(),
                    reveal: None,
                };
            };
            cur.mods.push(new);
            return Step::Done(cur);
        }
        // 3. Mods that the player has to name, one after another.
        let open = |cur: &Item| {
            if self.room(cur, Side::Prefix) > 0 {
                Side::Prefix
            } else {
                Side::Suffix
            }
        };
        let one = |side, filter: &LevelFilter| Slot {
            side,
            filter: *filter,
            reveal: None,
            fractured: false,
            bloodmark: vec![],
        };
        let slots: Vec<Slot> = match op {
            Op::Transmute(f) | Op::Augment(f) | Op::Regal(f) => vec![one(None, f)],
            Op::Alchemy => (cur.mods.len()..4)
                .map(|_| one(None, &LevelFilter::NONE))
                .collect(),
            Op::Exalt {
                filter,
                side,
                count,
            } => (0..*count).map(|_| one(*side, filter)).collect(),
            Op::Chaos { filter, .. } => vec![one(None, filter)],
            Op::Desecrate {
                min_level,
                side,
                lich,
                ..
            } => {
                let (side, min) = match mark {
                    Some(s) => (Some(s), (*min_level).max(self.model.mark_min_level())),
                    None if full => (Some(open(&cur)), *min_level),
                    None => (*side, *min_level),
                };
                vec![Slot {
                    side,
                    filter: LevelFilter::min(min, true),
                    reveal: Some(*lich),
                    fractured: false,
                    bloodmark: vec![],
                }]
            }
            Op::Reforge {
                prefix,
                suffix,
                bloodmark,
            } => {
                let slot = |side, min_level, bloodmark| Slot {
                    side: Some(side),
                    filter: LevelFilter::min(min_level, false),
                    reveal: None,
                    fractured: true,
                    bloodmark,
                };
                let blood = usize::from(!bloodmark.is_empty());
                let marks = |side, new: usize, min_level| {
                    let old = waiting.iter().filter(move |x| x.0 == side);
                    let levels = old.map(|x| MARK_GRADES[x.1]);
                    let levels = levels.chain(std::iter::repeat_n(min_level, new));
                    levels.map(move |level| slot(side, level, vec![]))
                };
                let mut slots = Vec::new();
                slots.extend((0..blood).map(|_| slot(Side::Suffix, 0, bloodmark.clone())));
                slots.extend(marks(Side::Prefix, marked[0], prefix.min_level));
                let suffixes = marked[1].saturating_sub(blood);
                slots.extend(marks(Side::Suffix, suffixes, suffix.min_level));
                slots
            }
            _ => Vec::new(),
        };
        if let Op::EssenceOfAbyss { .. } = op {
            let sides: Vec<Side> = [Side::Prefix, Side::Suffix]
                .into_iter()
                .filter(|&s| self.room(&cur, s) > 0)
                .collect();
            let chosen = ans.added.first().copied().or_else(|| {
                (sides.len() == 1).then(|| ItemMod {
                    crafted: true,
                    ..ItemMod::new(Kind::Mark(sides[0].into()))
                })
            });
            let Some(new) = chosen else {
                let chance = Some(1.0 / sides.len() as f64);
                let options = sides
                    .iter()
                    .map(|&s| Candidate {
                        new: ItemMod {
                            crafted: true,
                            ..ItemMod::new(Kind::Mark(s.into()))
                        },
                        chance,
                    })
                    .collect();
                return Step::Add {
                    question: tr!("question.mark_side").into(),
                    options,
                    reveal: None,
                };
            };
            cur.mods.push(new);
            return Step::Done(cur);
        }
        for (k, slot) in slots.iter().enumerate() {
            if let Some(new) = ans.added.get(k) {
                cur.mods.push(*new);
                continue;
            }
            let options = self.candidates(&cur, slot);
            if options.is_empty() {
                break; // nothing can be added, e.g. no room
            }
            let nth = if slots.len() > 1 {
                tr!("question.nth", number = k + 1, count = slots.len())
            } else {
                String::new()
            };
            let what = slot.side.map_or(tr!("question.any_mod"), side_name);
            let question = match (&slot.reveal, slot.fractured) {
                (Some(_), _) => tr!("question.revealed").to_string(),
                _ if !slot.bloodmark.is_empty() => {
                    tr!("question.bloodmark", nth = nth)
                }
                (_, true) => tr!("question.fractured", what = what, nth = nth),
                _ => tr!("question.new", what = what, nth = nth),
            };
            let reveal = slot.reveal.map(|lich| Reveal {
                reroll_above: self.reroll_above(it, &cur, op, slot, lich),
            });
            return Step::Add {
                question,
                options,
                reveal,
            };
        }
        Step::Done(cur)
    }

    /// Expected cost after one more reveal, per side: that is what the reroll of Abyssal Echoes gives.
    fn reroll_above(
        &self,
        it: &Item,
        cur: &Item,
        op: &Op,
        slot: &Slot,
        lich: Option<usize>,
    ) -> [Option<f64>; 2] {
        let Op::Desecrate {
            min_level,
            echoes: true,
            ..
        } = *op
        else {
            return [None; 2];
        };
        // A Mark fixes side and level, so look at the item that still has it.
        let has_mark = it.mods.iter().any(|m| matches!(m.kind, Kind::Mark(_)));
        let s = self.state(if has_mark { it } else { cur });
        [Side::Prefix, Side::Suffix].map(|side| {
            if self.room(cur, side) == 0 || slot.side.is_some_and(|x| x != side) {
                return None;
            }
            let once = Op::Desecrate {
                min_level,
                side: Some(side),
                echoes: false,
                lich,
            };
            self.model
                .apply(&s, &once)?
                .into_iter()
                .map(|(n, p)| Some(p * self.advice_cost(&n)?))
                .sum()
        })
    }

    fn advice_cost(&self, s: &State) -> Option<f64> {
        self.known_cost(s).or_else(|| Some(self.advice(s).cost))
    }

    /// Question about the mods an action takes away, or `None` if that is settled.
    fn pick_step(&self, it: &Item, op: &Op, picked: &[usize]) -> Option<(String, Vec<usize>)> {
        let on = |side: Option<Side>| -> Vec<usize> {
            (0..it.mods.len())
                .filter(|&i| {
                    !it.mods[i].fractured && side.is_none_or(|s| self.side(it.mods[i].kind) == s)
                })
                .collect()
        };
        if let Op::Reforge {
            prefix,
            suffix,
            bloodmark,
        } = op
        {
            // It does not matter which of the marked suffixes gets the Bloodmark.
            let suffixes = suffix.count + u8::from(!bloodmark.is_empty());
            for (side, count) in [(Side::Prefix, prefix.count), (Side::Suffix, suffixes)] {
                let done = picked
                    .iter()
                    .filter(|&&i| self.side(it.mods[i].kind) == side)
                    .count();
                if done < count as usize {
                    // Best mods to mark first, never a good target.
                    let mut from = on(Some(side));
                    from.retain(|i| {
                        !picked.contains(i)
                            && !matches!(it.mods[*i].kind, Kind::Forgemark(..))
                            && self.wanted(it.mods[*i].kind) != Some(true)
                    });
                    from.sort_by(|&a, &b| {
                        self.mark_rank(&it.mods[a])
                            .partial_cmp(&self.mark_rank(&it.mods[b]))
                            .unwrap()
                    });
                    return Some((
                        tr!(
                            "question.forgemark",
                            side = side_name(side),
                            number = done + 1,
                            count = count
                        ),
                        from,
                    ));
                }
            }
            return None;
        }
        if !picked.is_empty() {
            return None;
        }
        let full = self.room(it, Side::Prefix) + self.room(it, Side::Suffix) == 0;
        let from = match op {
            Op::Annul {
                desecrated_only: true,
                ..
            } => on(None)
                .into_iter()
                .filter(|&i| it.mods[i].desecrated || matches!(it.mods[i].kind, Kind::Special(_)))
                .collect(),
            Op::Annul { side, .. } | Op::Chaos { side, .. } | Op::EssenceOfAbyss { side } => {
                on(*side)
            }
            Op::PerfectEssence {
                group, or, side, ..
            } => {
                let own = self.model.pool.groups[*group].side;
                on(if or.is_none() && self.room(it, own) == 0 {
                    Some(own)
                } else {
                    *side
                })
            }
            Op::Desecrate { side, .. }
                if full && !it.mods.iter().any(|m| matches!(m.kind, Kind::Mark(_))) =>
            {
                on(*side)
            }
            Op::Flux { conversions, .. } => {
                let source = |i: &usize| {
                    let group = self.group(it.mods[*i].kind);
                    conversions.iter().any(|c| Some(c.from) == group)
                };
                on(None).into_iter().filter(source).collect()
            }
            Op::Fracture => on(None)
                .into_iter()
                .filter(|&i| {
                    !it.mods[i].desecrated
                        && !matches!(it.mods[i].kind, Kind::Mark(_) | Kind::Special(_))
                })
                .collect(),
            _ => return None,
        };
        let question = match op {
            Op::Fracture => tr!("question.which_fractured"),
            Op::Flux { .. } => tr!("question.which_transformed"),
            _ => tr!("question.which_removed"),
        };
        Some((question.into(), from))
    }

    /// Order in which mods should be marked with Forgemarks, as in `Op::Reforge`: low tiers of
    /// wanted mods, then desecration-only mods and the Mark, then the rarest unwanted mods.
    /// Ties are broken as in the modeler, because the solution only knows its choice.
    fn mark_rank(&self, m: &ItemMod) -> (u8, f64, usize, bool) {
        match m.kind {
            Kind::Regular { group, .. } => match (
                self.model.target_of_group(group),
                self.model.class_of_group(group),
            ) {
                // Last: a flux could still turn it into a wanted one.
                (Some(i), _) if self.model.is_helper(i) && self.good_tier(m.kind, i).0 => {
                    (4, 0.0, i, false)
                }
                (Some(i), _) => (0, 0.0, i, false),
                (None, Some(c)) => (2, self.model.class_mark_weight(c), c, !m.desecrated),
                (None, None) => (2, 0.0, 0, false),
            },
            Kind::Special(_) | Kind::Mark(_) => (1, 0.0, 0, false),
            Kind::Other(_) | Kind::Forgemark(..) => (3, 0.0, 0, false),
        }
    }

    /// Every mod that can appear in a slot.
    fn candidates(&self, it: &Item, slot: &Slot) -> Vec<Candidate> {
        let m = &self.model;
        // Is a mod of one of these families on the item?
        let present = |g: &Group| {
            it.mods.iter().any(|x| {
                self.group_data(x.kind)
                    .is_some_and(|y| y.shares_family(&g.families))
            })
        };
        let fits = |s: Side| slot.side.is_none_or(|x| x == s) && self.room(it, s) > 0;
        let mut out: Vec<(Kind, f64)> = Vec::new();
        for &group in &slot.bloodmark {
            let g = &m.pool.groups[group];
            if fits(g.side) && !present(g) && g.tiers[0].level <= m.ilvl {
                out.push((Kind::Regular { group, tier: 0 }, 1.0));
            }
        }
        for (group, g) in m.pool.groups.iter().enumerate() {
            if !slot.bloodmark.is_empty() {
                break;
            }
            let rolls = match g.source {
                Source::Normal => true,
                // Of two runes with mods, only the wanted one is ever socketed.
                Source::Rune(_) => it.runes & POOL_RUNE != 0 && m.pool_rune() == Some(g.source),
                _ => false,
            };
            if rolls && fits(g.side) && !present(g) {
                out.extend(
                    (0..g.tiers.len())
                        .filter(|&t| m.tier_allowed(group, t, slot.filter))
                        .map(|tier| {
                            (
                                Kind::Regular { group, tier },
                                m.tier_weight(&g.tiers[tier], slot.filter),
                            )
                        }),
                );
            }
        }
        if let Some(lich) = slot.reveal {
            for (i, e) in self.class.exclusives.iter().enumerate() {
                if fits(e.side)
                    && (lich.is_none() || lich == e.lich)
                    && !present(&self.class.pool.groups[self.class.exclusive_groups[i]])
                {
                    out.push((Kind::Special(i), 0.0));
                }
            }
        }
        let total: f64 = out.iter().map(|x| x.1).sum();
        out.into_iter()
            .map(|(kind, w)| Candidate {
                new: ItemMod {
                    fractured: slot.fractured,
                    desecrated: slot.reveal.is_some(),
                    ..ItemMod::new(kind)
                },
                chance: slot.reveal.is_none().then_some(w / total),
            })
            .collect()
    }

    // ----- texts -----

    pub fn mod_text(&self, k: Kind) -> String {
        match k {
            Kind::Regular { group, tier } => self.class.pool.groups[group].tiers[tier].stat.clone(),
            Kind::Other(s) => tr!("common.some_other", side = side_name(s.into())),
            Kind::Special(i) => self.class.exclusives[i].stat.clone(),
            Kind::Mark(_) => tr!("common.mark").into(),
            Kind::Forgemark(_, grade) => match self.class.forgemarks.get(grade) {
                Some(item) => tr!("common.forgemark_with", item = item),
                None => tr!("common.forgemark").into(),
            },
        }
    }

    /// "T1" for the best tier of a group. Empty if the mod has no tiers.
    pub fn tier_text(&self, k: Kind) -> String {
        match k {
            _ if self.class.is_jewel() => String::new(),
            Kind::Regular { group, tier }
                if self.class.pool.groups[group].source == Source::Normal
                    || self.class.pool.groups[group].tiers.len() > 1 =>
            {
                format!("T{}", self.class.pool.groups[group].tiers.len() - tier)
            }
            _ => String::new(),
        }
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
fn other_group(op: &Op) -> Option<usize> {
    match op {
        Op::PerfectEssence { or, .. } => *or,
        _ => None,
    }
}

pub fn side_name(s: Side) -> &'static str {
    if s == Side::Prefix {
        tr!("common.prefix")
    } else {
        tr!("common.suffix")
    }
}
