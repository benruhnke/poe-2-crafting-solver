//! From a concrete item to the state that the solver knows.

use super::{Bench, Item, ItemMod, ItemRarity, Kind};
use crate::data::{Group, Side, Source};
use crate::model::{ABSENT, ALDUR_RUNE, Abyss, BAD, Fractured, GOOD, State, TWO_CRAFTED};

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

    pub(super) fn room(&self, it: &Item, side: Side) -> usize {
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
    pub(super) fn blocked_targets(&self, k: Kind) -> impl Iterator<Item = usize> {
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
    pub(super) fn good_tier(&self, k: Kind, target: usize) -> (bool, u8) {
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

    pub(super) fn has_group(&self, it: &Item, g: usize) -> bool {
        it.mods
            .iter()
            .any(|m| matches!(m.kind, Kind::Regular { group, .. } if group == g))
    }
}
